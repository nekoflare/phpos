<?php
// POSIX signals with Linux semantics: rt_sigaction/rt_sigprocmask, kill,
// delivery through a real rt_sigframe (so glibc's __restore_rt and
// rt_sigreturn work unmodified), default actions (terminate, ignore, stop,
// continue), syscall restart (SA_RESTART), alternate stacks and
// sigsuspend.
//
// Signal sets are 64 bits, which doesn't fit an aphp int, so they live in
// memory (task record) and are only ever touched bytewise / as 32-bit
// halves.

const SIGHUP = 1;
const SIGINT = 2;
const SIGQUIT = 3;
const SIGILL = 4;
const SIGTRAP = 5;
const SIGABRT = 6;
const SIGBUS = 7;
const SIGFPE = 8;
const SIGKILL = 9;
const SIGUSR1 = 10;
const SIGSEGV = 11;
const SIGUSR2 = 12;
const SIGPIPE = 13;
const SIGALRM = 14;
const SIGTERM = 15;
const SIGCHLD = 17;
const SIGCONT = 18;
const SIGSTOP = 19;
const SIGTSTP = 20;
const SIGTTIN = 21;
const SIGTTOU = 22;
const SIGURG = 23;
const SIGWINCH = 28;

const SIG_DFL = 0;
const SIG_IGN = 1;

const SA_NOCLDSTOP = 1;
const SA_NOCLDWAIT = 2;
const SA_SIGINFO = 4;
const SA_RESTORER = 0x04000000;
const SA_ONSTACK = 0x08000000;
const SA_RESTART = 0x10000000;
const SA_NODEFER = 0x40000000;
const SA_RESETHAND = 0x80000000;

const SS_ONSTACK = 1;
const SS_DISABLE = 2;

const SIG_BLOCK = 0;
const SIG_UNBLOCK = 1;
const SIG_SETMASK = 2;

const SIGFRAME_SIZE = 440;   // struct rt_sigframe: pretcode + ucontext + siginfo

final class Sig
{
    public static int $tmp = 0;       // scratch sigset
    public static int $fpsize = 512;
    public static int $none = 0;      // zeroed sigaction for exited tasks
}

function signal_init(): void
{
    Sig::$tmp = kpage_alloc(1);
    Sig::$none = kpage_alloc(1);
    Sig::$fpsize = fpu_area_size();
}

// ---- sigset helpers (8 bytes in memory) ----------------------------------

function sigbit(int $set, int $sig): bool
{
    $b = $sig - 1;
    return ((rd8($set + ($b >> 3)) >> ($b & 7)) & 1) != 0;
}

function sigbit_set(int $set, int $sig): void
{
    $b = $sig - 1;
    wr8($set + ($b >> 3), rd8($set + ($b >> 3)) | (1 << ($b & 7)));
}

function sigbit_clear(int $set, int $sig): void
{
    $b = $sig - 1;
    wr8($set + ($b >> 3), rd8($set + ($b >> 3)) & ~(1 << ($b & 7)));
}

// SIGKILL and SIGSTOP can never be blocked.
function sigset_fix(int $set): void
{
    sigbit_clear($set, SIGKILL);
    sigbit_clear($set, SIGSTOP);
}

function sigset_or(int $dst, int $src): void
{
    wr32($dst, rd32($dst) | rd32($src));
    wr32($dst + 4, rd32($dst + 4) | rd32($src + 4));
}

function sigset_andnot(int $dst, int $src): void
{
    wr32($dst, rd32($dst) & ~rd32($src));
    wr32($dst + 4, rd32($dst + 4) & ~rd32($src + 4));
}

function sigact(int $t, int $sig): int
{
    $h = rd64($t + T_SIGHAND);
    if ($h == 0) {
        return Sig::$none;      // exited: reads as SIG_DFL
    }
    return $h + ($sig - 1) * 32;
}

// 0 terminate, 1 ignore, 2 stop, 3 continue.
function sig_default(int $sig): int
{
    if ($sig == SIGCHLD || $sig == SIGURG || $sig == SIGWINCH) {
        return 1;
    }
    if ($sig == SIGSTOP || $sig == SIGTSTP || $sig == SIGTTIN || $sig == SIGTTOU) {
        return 2;
    }
    if ($sig == SIGCONT) {
        return 3;
    }
    return 0;
}

function sig_is_stop(int $sig): bool
{
    return $sig == SIGSTOP || $sig == SIGTSTP || $sig == SIGTTIN || $sig == SIGTTOU;
}

// Would $sig be thrown away on arrival at $t (ignored, not blocked)?
function sig_ignored(int $t, int $sig): bool
{
    $h = rd64(sigact($t, $sig));
    if ($h == SIG_IGN) {
        return true;
    }
    if ($h == SIG_DFL) {
        $d = sig_default($sig);
        if ($d == 1 || $d == 3) {
            return true;
        }
        // init only receives signals it has handlers for.
        if (rd64($t + T_TGID) == 1) {
            return true;
        }
    }
    return false;
}

// ---- sending -------------------------------------------------------------

// Process-directed: any thread of $t's group that doesn't block $sig
// (preferring $t itself) gets it.
function send_signal(int $t, int $sig): void
{
    if ($sig > 0 && $sig <= 64 && sigbit($t + T_MASK, $sig)) {
        $g = rd64($t + T_TGID);
        $i = 0;
        while ($i < NR_TASKS) {
            $o = task_rec($i);
            $s = rd64($o + T_STATE);
            if ($o != $t && $s != TASK_FREE && $s != TASK_ZOMBIE && rd64($o + T_TGID) == $g && !sigbit($o + T_MASK, $sig)) {
                send_signal_thread($o, $sig);
                return;
            }
            $i++;
        }
    }
    if (rd64($t + T_STATE) == TASK_ZOMBIE && rd64($t + T_PID) == rd64($t + T_TGID)) {
        // A zombie leader whose threads live on: hand it to one of them.
        $g = rd64($t + T_TGID);
        $i = 0;
        while ($i < NR_TASKS) {
            $o = task_rec($i);
            $s = rd64($o + T_STATE);
            if ($s != TASK_FREE && $s != TASK_ZOMBIE && rd64($o + T_TGID) == $g) {
                send_signal_thread($o, $sig);
                return;
            }
            $i++;
        }
    }
    send_signal_thread($t, $sig);
}

function send_signal_thread(int $t, int $sig): void
{
    if ($sig <= 0 || $sig > 64) {
        return;
    }
    $s = rd64($t + T_STATE);
    if ($s == TASK_FREE || $s == TASK_ZOMBIE) {
        return;
    }
    $pend = $t + T_PEND;
    if ($sig == SIGCONT) {
        sigbit_clear($pend, SIGSTOP);
        sigbit_clear($pend, SIGTSTP);
        sigbit_clear($pend, SIGTTIN);
        sigbit_clear($pend, SIGTTOU);
        if ($s == TASK_STOPPED) {
            task_wakeup($t);
            wr64($t + T_STOPREP, 0);
            wr64($t + T_CONTREP, 1);
            $parent = task_by_pid(rd64($t + T_PPID));
            if ($parent != 0) {
                if ((rd64(sigact($parent, SIGCHLD) + 8) & SA_NOCLDSTOP) == 0) {
                    send_signal($parent, SIGCHLD);
                }
                wake($parent);
            }
        }
    } else if (sig_is_stop($sig)) {
        sigbit_clear($pend, SIGCONT);
    }
    if ($sig == SIGKILL && $s == TASK_STOPPED) {
        task_wakeup($t);
    }
    $blocked = sigbit($t + T_MASK, $sig);
    if (!$blocked && sig_ignored($t, $sig)) {
        return;
    }
    sigbit_set($pend, $sig);
    if ((!$blocked || sigbit($t + T_WAITSET, $sig)) && rd64($t + T_STATE) == TASK_SLEEPING) {
        task_wakeup($t);   // interrupt the sleep
    } else if ($blocked && rd64($t + T_STATE) == TASK_SLEEPING && rd64($t + T_CHAN) == CHAN_POLL) {
        task_wakeup($t);   // a signalfd may now be readable
    }
    if (!$blocked) {
        task_kick($t);     // running elsewhere: deliver it now, not next tick
    }
}

// Returns how many processes got it.
function kill_pgrp(int $pgid, int $sig): int
{
    $n = 0;
    $i = 0;
    while ($i < NR_TASKS) {
        $t = task_rec($i);
        $s = rd64($t + T_STATE);
        if ($s != TASK_FREE && $s != TASK_ZOMBIE && rd64($t + T_PGID) == $pgid) {
            send_signal($t, $sig);
            $n++;
        }
        $i++;
    }
    return $n;
}

function sys_kill(int $pid, int $sig): int
{
    if ($sig < 0 || $sig > 64) {
        return -EINVAL;
    }
    if ($pid > 0) {
        $t = task_by_pid($pid);
        if ($t == 0 || rd64($t + T_STATE) == TASK_ZOMBIE) {
            return -ESRCH;
        }
        send_signal($t, $sig);
        return 0;
    }
    if ($pid == -1) {
        $n = 0;
        $i = 0;
        while ($i < NR_TASKS) {
            $t = task_rec($i);
            $s = rd64($t + T_STATE);
            $p = rd64($t + T_PID);
            if ($s != TASK_FREE && $s != TASK_ZOMBIE && $p != 1 && $t != Sched::$cur) {
                send_signal($t, $sig);
                $n++;
            }
            $i++;
        }
        if ($n == 0) {
            return -ESRCH;
        }
        return 0;
    }
    $pg = -$pid;
    if ($pid == 0) {
        $pg = rd64(Sched::$cur + T_PGID);
    }
    if (kill_pgrp($pg, $sig) == 0) {
        return -ESRCH;
    }
    return 0;
}

function sys_tgkill(int $tgid, int $tid, int $sig): int
{
    if ($tid <= 0 || $sig < 0 || $sig > 64 || ($tgid != -1 && $tgid <= 0)) {
        return -EINVAL;
    }
    $t = task_by_pid($tid);
    if ($t == 0 || rd64($t + T_STATE) == TASK_ZOMBIE || ($tgid != -1 && rd64($t + T_TGID) != $tgid)) {
        return -ESRCH;
    }
    if ($sig != 0) {
        send_signal_thread($t, $sig);
    }
    return 0;
}

// A CPU exception in user mode: the signal can't be blocked or ignored.
function force_signal(int $sig, int $addr): void
{
    $t = Sched::$cur;
    $act = sigact($t, $sig);
    if (sigbit($t + T_MASK, $sig) || rd64($act) == SIG_IGN) {
        sigbit_clear($t + T_MASK, $sig);
        wr64($act, SIG_DFL);
    }
    wr64($t + T_FAULTSIG, $sig);
    wr64($t + T_FAULTADDR, $addr);
    sigbit_set($t + T_PEND, $sig);
}

// Is a signal waiting that would interrupt a sleep?
function signal_pending(): bool
{
    $t = Sched::$cur;
    $p = $t + T_PEND;
    $m = $t + T_MASK;
    return (rd32($p) & ~rd32($m)) != 0 || (rd32($p + 4) & ~rd32($m + 4)) != 0;
}

function next_signal(int $t): int
{
    $p = $t + T_PEND;
    $m = $t + T_MASK;
    if ((rd32($p) & ~rd32($m)) == 0 && (rd32($p + 4) & ~rd32($m + 4)) == 0) {
        return 0;
    }
    // Synchronous (fault) signals first, like Linux.
    $f = rd64($t + T_FAULTSIG);
    if ($f != 0 && sigbit($p, $f)) {
        return $f;
    }
    $sig = 1;
    while ($sig <= 64) {
        if (sigbit($p, $sig) && !sigbit($m, $sig)) {
            return $sig;
        }
        $sig++;
    }
    return 0;
}

// ---- delivery --------------------------------------------------------------

// Stop the current process until SIGCONT (or SIGKILL).
function do_stop(int $sig): void
{
    $t = Sched::$cur;
    wr64($t + T_STATE, TASK_STOPPED);
    wr64($t + T_STOPREP, $sig);
    wr64($t + T_CONTREP, 0);
    $parent = task_by_pid(rd64($t + T_PPID));
    if ($parent != 0) {
        if ((rd64(sigact($parent, SIGCHLD) + 8) & SA_NOCLDSTOP) == 0) {
            send_signal($parent, SIGCHLD);
        }
        wake($parent);
    }
    while (rd64($t + T_STATE) == TASK_STOPPED) {
        schedule();
    }
}

// Linux's show_unhandled_signals message, for fatal CPU exceptions.
function fault_report(int $f, int $sig): void
{
    $t = Sched::$cur;
    klog("");
    kputz(Proc::$exe);
    kputs("[");
    kput_dec(Proc::$pid);
    kputs("]: ");
    if ($sig == SIGSEGV) {
        kputs("segfault at ");
        kput_hex_w(rd64($t + T_FAULTADDR), 1);
    } else {
        kputs(signal_name($sig));
    }
    kputs(" ip ");
    kput_hex_w(rd64($f + F_RIP), 16);
    kputs(" sp ");
    kput_hex_w(rd64($f + F_RSP), 16);
    kputs(" error ");
    kput_hex_w(rd64($f + F_ERR), 1);
    kputs("\n");
}

function signal_name(int $sig): string
{
    switch ($sig) {
        case SIGILL: return "illegal instruction";
        case SIGTRAP: return "trap";
        case SIGBUS: return "bus error";
        case SIGFPE: return "trap divide error";
    }
    return "signal";
}

function is_restart(int $r): bool
{
    return $r == -ERESTARTSYS || $r == -ERESTARTNOINTR || $r == -ERESTARTNOHAND;
}

// Called on every return to user mode. $nr/$r: the syscall that is
// returning and its result ($nr = -1 for anything else).
function do_signal(int $f, int $nr, int $r): void
{
    $t = Sched::$cur;
    while (true) {
        $sig = next_signal($t);
        if ($sig == 0) {
            break;
        }
        sigbit_clear($t + T_PEND, $sig);
        $fault = rd64($t + T_FAULTSIG) == $sig;
        if ($fault) {
            wr64($t + T_FAULTSIG, 0);
        }
        $act = sigact($t, $sig);
        $h = rd64($act);
        if ($h == SIG_IGN) {
            continue;
        }
        if ($h == SIG_DFL) {
            $d = sig_default($sig);
            if ($d == 1 || $d == 3) {
                continue;
            }
            if (rd64($t + T_TGID) == 1 && !$fault && rd64($t + T_GEXIT) == 0) {
                continue;
            }
            if ($d == 2) {
                do_stop($sig);
                continue;
            }
            if ($fault) {
                fault_report($f, $sig);
            }
            if (rd64($t + T_GEXIT) != 0) {
                proc_exit($sig);      // the group is already going
            }
            group_exit($sig);
            return;
        }
        // A handler runs. Interrupted syscalls either restart after it or
        // fail with EINTR.
        if ($nr >= 0 && is_restart($r)) {
            if ($r == -ERESTARTNOINTR || ($r == -ERESTARTSYS && (rd64($act + 8) & SA_RESTART) != 0)) {
                wr64($f + F_RAX, $nr);
                wr64($f + F_RIP, rd64($f + F_RIP) - 2);
            } else {
                wr64($f + F_RAX, -EINTR);
            }
        }
        if (!setup_frame($f, $sig, $act, $fault)) {
            // Can't write the frame (bad stack): Linux kills with SIGSEGV.
            group_exit(SIGSEGV);
        }
        return;
    }
    // No handler ran: interrupted syscalls restart transparently.
    if ($nr >= 0 && is_restart($r)) {
        wr64($f + F_RAX, $nr);
        wr64($f + F_RIP, rd64($f + F_RIP) - 2);
    }
    if (rd64($t + T_HAVESAVED) != 0) {
        kmemcpy($t + T_MASK, $t + T_SAVEDMASK, 8);
        wr64($t + T_HAVESAVED, 0);
    }
}

// Build struct rt_sigframe on the user stack and enter the handler.
//   +0 pretcode (sa_restorer)  +8 struct ucontext  +312 struct siginfo
//   ucontext: +0 flags +8 link +16 stack_t +40 sigcontext +296 sigmask
function setup_frame(int $f, int $sig, int $act, bool $fault): bool
{
    $t = Sched::$cur;
    $flags = rd64($act + 8);
    $sp = rd64($f + F_RSP);
    $alt = rd64($t + T_ALTSP);
    $altsz = rd64($t + T_ALTSIZE);
    if (($flags & SA_ONSTACK) != 0 && $altsz > 0 && (rd64($t + T_ALTFLAGS) & SS_DISABLE) == 0
        && !($sp > $alt && $sp <= $alt + $altsz)) {
        $sp = $alt + $altsz;
    }
    $sp -= 128;                                   // red zone
    $fp = ($sp - Sig::$fpsize) & ~63;
    $sp = (($fp - SIGFRAME_SIZE) & ~15) - 8;      // as if just called
    if (!user_ok($sp, $fp + Sig::$fpsize - $sp)) {
        return false;
    }
    kmemset($sp, 0, SIGFRAME_SIZE);
    kmemset($fp, 0, Sig::$fpsize);
    fpu_save($fp);
    wr64($sp, rd64($act + 16));
    $uc = $sp + 8;
    wr64($uc + 16, $alt);
    $ss_flags = rd64($t + T_ALTFLAGS);
    if ($altsz > 0 && rd64($f + F_RSP) > $alt && rd64($f + F_RSP) <= $alt + $altsz) {
        $ss_flags = SS_ONSTACK;
    }
    wr32($uc + 24, $ss_flags);
    wr64($uc + 32, $altsz);
    $sc = $uc + 40;
    sig_save_regs($f, $sc);
    wr64($sc + 192, $fp);                         // fpstate
    if ($fault) {
        wr64($sc + 184, rd64($t + T_FAULTADDR));  // cr2
    }
    // The mask to restore at sigreturn.
    if (rd64($t + T_HAVESAVED) != 0) {
        kmemcpy($uc + 296, $t + T_SAVEDMASK, 8);
        wr64($t + T_HAVESAVED, 0);
    } else {
        kmemcpy($uc + 296, $t + T_MASK, 8);
    }
    wr32($sc + 176, rd32($uc + 296));             // oldmask
    $info = $sp + 312;
    wr32($info, $sig);
    if ($fault) {
        wr32($info + 8, 1);                       // SEGV_MAPERR / *_code 1
        wr64($info + 16, rd64($t + T_FAULTADDR)); // si_addr
    } else {
        wr32($info + 8, 0);                       // SI_USER
    }

    // Block sa_mask (+ the signal itself) while the handler runs.
    sigset_or($t + T_MASK, $act + 24);
    if (($flags & SA_NODEFER) == 0) {
        sigbit_set($t + T_MASK, $sig);
    }
    sigset_fix($t + T_MASK);
    if (($flags & SA_RESETHAND) != 0) {
        wr64($act, SIG_DFL);
        wr64($act + 8, $flags & ~SA_SIGINFO);
    }

    wr64($f + F_RIP, rd64($act));
    wr64($f + F_RSP, $sp);
    wr64($f + F_RDI, $sig);
    wr64($f + F_RSI, $info);
    wr64($f + F_RDX, $uc);
    wr64($f + F_RAX, 0);
    wr64($f + F_RFLAGS, rd64($f + F_RFLAGS) & ~0x500);  // TF, DF
    fpu_reset();
    return true;
}

function sys_rt_sigreturn(int $f): int
{
    $t = Sched::$cur;
    $sp = rd64($f + F_RSP) - 8;
    if (!user_ok($sp, SIGFRAME_SIZE)) {
        group_exit(SIGSEGV);
    }
    $uc = $sp + 8;
    sig_restore_regs($f, $uc + 40);
    kmemcpy($t + T_MASK, $uc + 296, 8);
    sigset_fix($t + T_MASK);
    $fp = rd64($uc + 40 + 192);
    if ($fp != 0 && ($fp & 63) == 0 && user_ok($fp, Sig::$fpsize)) {
        $area = rd64($t + T_FPU);
        kmemcpy($area, $fp, Sig::$fpsize);
        fpu_sanitize($area);
        fpu_restore($area);
    } else {
        fpu_reset();
    }
    Sys::$noret = true;
    return 0;
}

// ---- syscalls ----------------------------------------------------------------

function sys_rt_sigaction(int $sig, int $act, int $oact, int $size): int
{
    if ($sig < 1 || $sig > 64 || $size != 8) {
        return -EINVAL;
    }
    if (($sig == SIGKILL || $sig == SIGSTOP) && $act != 0) {
        return -EINVAL;
    }
    $t = Sched::$cur;
    $a = sigact($t, $sig);
    if ($act != 0 && !user_ok($act, 32)) {
        return -EFAULT;
    }
    if ($oact != 0) {
        if (!user_ok($oact, 32)) {
            return -EFAULT;
        }
        kmemcpy($oact, $a, 32);
    }
    if ($act != 0) {
        kmemcpy($a, $act, 32);
        sigset_fix($a + 24);
        // Setting a signal to ignored discards it if pending.
        if (sig_ignored($t, $sig)) {
            sigbit_clear($t + T_PEND, $sig);
        }
    }
    return 0;
}

function sys_rt_sigprocmask(int $how, int $set, int $oset, int $size): int
{
    if ($size != 8) {
        return -EINVAL;
    }
    $t = Sched::$cur;
    $m = $t + T_MASK;
    if ($set != 0) {
        if (!user_ok($set, 8)) {
            return -EFAULT;
        }
        if ($how != SIG_BLOCK && $how != SIG_UNBLOCK && $how != SIG_SETMASK) {
            return -EINVAL;
        }
        kmemcpy(Sig::$tmp, $set, 8);
    }
    if ($oset != 0) {
        if (!user_ok($oset, 8)) {
            return -EFAULT;
        }
        kmemcpy($oset, $m, 8);
    }
    if ($set != 0) {
        if ($how == SIG_BLOCK) {
            sigset_or($m, Sig::$tmp);
        } else if ($how == SIG_UNBLOCK) {
            sigset_andnot($m, Sig::$tmp);
        } else {
            kmemcpy($m, Sig::$tmp, 8);
        }
        sigset_fix($m);
    }
    return 0;
}

function sys_rt_sigpending(int $set, int $size): int
{
    if ($size != 8) {
        return -EINVAL;
    }
    if (!user_ok($set, 8)) {
        return -EFAULT;
    }
    $t = Sched::$cur;
    wr32($set, rd32($t + T_PEND) & rd32($t + T_MASK));
    wr32($set + 4, rd32($t + T_PEND + 4) & rd32($t + T_MASK + 4));
    return 0;
}

// Temporarily replace the mask; restored at delivery (or on return).
function sigmask_swap(int $uset): int
{
    if (!user_ok($uset, 8)) {
        return -EFAULT;
    }
    $t = Sched::$cur;
    kmemcpy($t + T_SAVEDMASK, $t + T_MASK, 8);
    wr64($t + T_HAVESAVED, 1);
    kmemcpy($t + T_MASK, $uset, 8);
    sigset_fix($t + T_MASK);
    return 0;
}

function sys_rt_sigsuspend(int $set, int $size): int
{
    if ($size != 8) {
        return -EINVAL;
    }
    $r = sigmask_swap($set);
    if ($r < 0) {
        return $r;
    }
    while (!signal_pending()) {
        sleep_on(0, 0);
    }
    return -ERESTARTNOHAND;
}

// First pending signal that is in the 8-byte set at $set, or 0.
function pending_in(int $t, int $set): int
{
    $sig = 1;
    while ($sig <= 64) {
        if (sigbit($t + T_PEND, $sig) && sigbit($set, $sig)) {
            return $sig;
        }
        $sig++;
    }
    return 0;
}

function sys_rt_sigtimedwait(int $uset, int $info, int $ts, int $size): int
{
    if ($size != 8) {
        return -EINVAL;
    }
    if (!user_ok($uset, 8) || ($info != 0 && !user_ok($info, 128))) {
        return -EFAULT;
    }
    $deadline = 0;
    if ($ts != 0) {
        if (!user_ok($ts, 16)) {
            return -EFAULT;
        }
        $ns = read_timespec($ts);
        if ($ns < 0) {
            return -EINVAL;
        }
        $deadline = time_boot_ns() + $ns;
    }
    $t = Sched::$cur;
    kmemcpy($t + T_WAITSET, $uset, 8);
    sigset_fix($t + T_WAITSET);
    $sig = 0;
    while (true) {
        $sig = pending_in($t, $t + T_WAITSET);
        if ($sig != 0) {
            break;
        }
        if (signal_pending()) {
            $sig = -EINTR;
            break;
        }
        if ($ts != 0 && time_boot_ns() >= $deadline) {
            $sig = -EAGAIN;
            break;
        }
        sleep_on(0, $deadline);
    }
    wr64($t + T_WAITSET, 0);
    if ($sig > 0) {
        sigbit_clear($t + T_PEND, $sig);
        if ($info != 0) {
            kmemset($info, 0, 128);
            wr32($info, $sig);          // si_signo
            wr32($info + 8, 0);         // si_code SI_USER
        }
    }
    return $sig;
}

function sys_pause(): int
{
    while (!signal_pending()) {
        sleep_on(0, 0);
    }
    return -ERESTARTNOHAND;
}

function sys_sigaltstack(int $ss, int $old): int
{
    $t = Sched::$cur;
    if ($old != 0) {
        if (!user_ok($old, 24)) {
            return -EFAULT;
        }
        wr64($old, rd64($t + T_ALTSP));
        $fl = rd64($t + T_ALTFLAGS);
        if (rd64($t + T_ALTSIZE) == 0) {
            $fl = SS_DISABLE;
        }
        wr32($old + 8, $fl);
        wr32($old + 12, 0);
        wr64($old + 16, rd64($t + T_ALTSIZE));
    }
    if ($ss != 0) {
        if (!user_ok($ss, 24)) {
            return -EFAULT;
        }
        $fl = rd32($ss + 8);
        if (($fl & SS_DISABLE) != 0) {
            wr64($t + T_ALTSP, 0);
            wr64($t + T_ALTSIZE, 0);
            wr64($t + T_ALTFLAGS, SS_DISABLE);
            return 0;
        }
        $size = rd64($ss + 16);
        if ($size < 2048) {
            return -ENOMEM;   // MINSIGSTKSZ
        }
        wr64($t + T_ALTSP, rd64($ss));
        wr64($t + T_ALTSIZE, $size);
        wr64($t + T_ALTFLAGS, 0);
    }
    return 0;
}

// alarm(2) and setitimer(ITIMER_REAL) share one timer.
function sys_alarm(int $sec): int
{
    $t = Sched::$cur;
    $now = time_boot_ns();
    $old = rd64($t + T_ALARM);
    $left = 0;
    if ($old != 0) {
        $left = intdiv($old - $now + 999999999, 1000000000);
        if ($left < 1) {
            $left = 1;
        }
    }
    wr64($t + T_ITVAL, 0);
    if ($sec > 0) {
        wr64($t + T_ALARM, $now + $sec * 1000000000);
    } else {
        wr64($t + T_ALARM, 0);
    }
    return $left;
}

function timeval_ns(int $tv): int
{
    return rd64($tv) * 1000000000 + rd64($tv + 8) * 1000;
}

function ns_timeval(int $tv, int $ns): void
{
    wr64($tv, intdiv($ns, 1000000000));
    wr64($tv + 8, intdiv($ns % 1000000000, 1000));
}

// struct itimerval { timeval it_interval; timeval it_value; }
function sys_getitimer(int $which, int $cur): int
{
    if ($which != 0) {
        return -EINVAL;
    }
    if (!user_ok($cur, 32)) {
        return -EFAULT;
    }
    $t = Sched::$cur;
    $a = rd64($t + T_ALARM);
    $left = 0;
    if ($a != 0) {
        $left = $a - time_boot_ns();
        if ($left < 1000) {
            $left = 1000;
        }
    }
    ns_timeval($cur, rd64($t + T_ITVAL));
    ns_timeval($cur + 16, $left);
    return 0;
}

function sys_setitimer(int $which, int $new, int $old): int
{
    if ($which != 0) {
        return -EINVAL;   // only ITIMER_REAL
    }
    if ($old != 0) {
        $r = sys_getitimer($which, $old);
        if ($r < 0) {
            return $r;
        }
    }
    if ($new != 0) {
        if (!user_ok($new, 32)) {
            return -EFAULT;
        }
        $t = Sched::$cur;
        $iv = timeval_ns($new);
        $val = timeval_ns($new + 16);
        wr64($t + T_ITVAL, $iv);
        if ($val > 0) {
            wr64($t + T_ALARM, time_boot_ns() + $val);
        } else {
            wr64($t + T_ALARM, 0);
        }
    }
    return 0;
}

// exec: handlers reset to SIG_DFL (ignored stays ignored), no alt stack.
function signal_exec_reset(int $t): void
{
    $sig = 1;
    while ($sig <= 64) {
        $a = sigact($t, $sig);
        if (rd64($a) != SIG_IGN) {
            kmemset($a, 0, 32);
        } else {
            wr64($a + 8, 0);
        }
        $sig++;
    }
    wr64($t + T_ALTSP, 0);
    wr64($t + T_ALTSIZE, 0);
    wr64($t + T_ALTFLAGS, 0);
}
