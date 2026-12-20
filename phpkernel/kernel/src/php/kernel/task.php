<?php
// Processes: the task table, the scheduler, fork/clone, exit and wait4.
//
// Every task has its own kernel stack. A task that blocks inside a syscall
// simply calls schedule(), which switches kernel stacks (switch_stack in
// entry.S); when it is picked again it returns from schedule() and carries
// on. The kernel is never preempted: interrupts are only enabled in user
// mode and in the idle loop, so there are no locks anywhere.
//
// The running task's hot state (address space, brk, cwd, fd table, ...)
// lives in the Proc and Fd statics, the way the single-process kernel had
// it; task_save/task_load move it to and from the task record on a switch.
// Everything other tasks need to see (pid, parent, state, signals) is only
// ever kept in the record.
//
// Task record (one page):
//   persistent per slot (survive reuse):
//     0 kernel stack base   8 exe buffer   16 cwd buffer
//    24 fd table           32 FPU save area
//   per process (zeroed at fork):
//    64.. see the T_ constants;  512.. 64 sigactions of 32 bytes

const NR_TASKS = 64;
const KSTACK_PAGES = 16;
const KSTACK_SIZE = 65536;

const T_KSTACK = 0;
const T_EXEBUF = 8;
const T_CWDBUF = 16;
const T_FDTAB = 24;
const T_FPU = 32;
const T_STATE = 64;
const T_PID = 72;
const T_PPID = 80;
const T_PGID = 88;
const T_SID = 96;
const T_STATUS = 104;     // wait status once a zombie
const T_RSP = 112;        // saved kernel rsp while switched out
const T_PML4 = 120;
const T_BRK0 = 128;
const T_BRK = 136;
const T_MMAP = 144;
const T_STKLOW = 152;
const T_EXELEN = 160;
const T_CWDLEN = 168;
const T_FSBASE = 176;
const T_UMASK = 184;
const T_CTID = 192;       // clear_child_tid
const T_CHAN = 200;       // what a sleeping task waits for
const T_DEADLINE = 208;   // boot ns; 0 = none
const T_MASK = 216;       // blocked signals (8 raw bytes)
const T_PEND = 224;       // pending signals (8 raw bytes)
const T_SAVEDMASK = 232;  // mask to restore after sigsuspend/ppoll
const T_HAVESAVED = 240;
const T_EXITSIG = 248;    // signal sent to the parent at exit
const T_STOPREP = 256;    // stop signal not yet reported to wait4
const T_CONTREP = 264;    // continued, not yet reported
const T_VFORK = 272;      // 1 while a vfork parent waits for us
const T_CTTY = 280;       // has the console as controlling tty
const T_ALTSP = 288;
const T_ALTSIZE = 296;
const T_ALTFLAGS = 304;
const T_ALARM = 312;      // ITIMER_REAL expiry, boot ns; 0 = off
const T_ITVAL = 320;      // ITIMER_REAL interval, ns
const T_FAULTSIG = 328;
const T_FAULTADDR = 336;
const T_GSBASE = 344;
const T_AUTOREAP = 352;
const T_UTICKS = 360;
const T_STICKS = 368;
const T_CUTICKS = 376;
const T_CSTICKS = 384;
const T_START = 392;      // boot ns at creation
const T_WAITSET = 400;    // sigtimedwait: blocked signals that still wake us
const T_COMM = 416;       // 16 bytes: basename of the exec'd file, NUL-padded
const T_ARGSTART = 432;   // user range of the argv strings (/proc/N/cmdline)
const T_ARGEND = 440;
const T_ENVEND = 448;     // env strings follow argv, up to here (/proc/N/environ)
const T_PDEATHSIG = 456;  // prctl(PR_SET_PDEATHSIG)
const T_PRFLAGS = 464;    // prctl flags (PRF_*)
const T_SIGACT = 512;

const TASK_FREE = 0;
const TASK_RUNNING = 1;   // runnable (or running)
const TASK_SLEEPING = 2;
const TASK_STOPPED = 3;
const TASK_ZOMBIE = 4;

const CLONE_VM = 0x100;
const CLONE_VFORK = 0x4000;
const CLONE_THREAD = 0x10000;
const CLONE_SETTLS = 0x80000;
const CLONE_PARENT_SETTID = 0x100000;
const CLONE_CHILD_CLEARTID = 0x200000;
const CLONE_CHILD_SETTID = 0x1000000;

const WNOHANG = 1;
const WUNTRACED = 2;
const WCONTINUED = 8;

const ERESTARTSYS = 512;
const ERESTARTNOINTR = 513;
const ERESTARTNOHAND = 514;

final class Sched
{
    public static int $tab = 0;
    public static int $cur = 0;
    public static int $next_pid = 2;
    public static int $ticks = 0;
    public static int $nr = 0;        // live tasks (for sysinfo)
    public static int $idle_ticks = 0;
    public static bool $idling = false;
    public static int $switches = 0;
    public static int $last_pid = 0;
}

function task_rec(int $i): int
{
    return Sched::$tab + $i * PAGE;
}

function task_init(): void
{
    Sched::$tab = kpage_alloc(NR_TASKS);
}

function cur(): int
{
    return Sched::$cur;
}

function kstack_top(int $t): int
{
    return rd64($t + T_KSTACK) + KSTACK_SIZE;
}

// The user-mode trap frame sits at the very top of every kernel stack.
function task_frame(int $t): int
{
    return kstack_top($t) - FRAME_SIZE;
}

function task_alloc(): int
{
    $i = 0;
    while ($i < NR_TASKS) {
        $t = task_rec($i);
        if (rd64($t + T_STATE) == TASK_FREE) {
            if (rd64($t + T_KSTACK) == 0) {
                $ks = kpage_alloc(KSTACK_PAGES);
                $exe = kpage_alloc(1);
                $cwd = kpage_alloc(1);
                $fds = kpage_alloc(1);
                $fpu = kpage_alloc(1);
                if ($ks == 0 || $exe == 0 || $cwd == 0 || $fds == 0 || $fpu == 0) {
                    return 0;
                }
                wr64($t + T_KSTACK, $ks);
                wr64($t + T_EXEBUF, $exe);
                wr64($t + T_CWDBUF, $cwd);
                wr64($t + T_FDTAB, $fds);
                wr64($t + T_FPU, $fpu);
            }
            kmemset($t + 64, 0, PAGE - 64);
            kmemset(rd64($t + T_FDTAB), 0, PAGE);
            wr64($t + T_PID, pid_alloc());
            wr64($t + T_START, time_boot_ns());
            Sched::$nr = Sched::$nr + 1;
            return $t;
        }
        $i++;
    }
    return 0;
}

function pid_alloc(): int
{
    while (true) {
        $p = Sched::$next_pid;
        Sched::$next_pid = $p + 1;
        if (Sched::$next_pid >= 32768) {
            Sched::$next_pid = 2;
        }
        if (task_by_pid($p) == 0 && pgrp_exists($p) == false) {
            Sched::$last_pid = $p;
            return $p;
        }
    }
    return 0;
}

function task_free(int $t): void
{
    $pml4 = rd64($t + T_PML4);
    if ($pml4 != 0) {
        vmm_destroy($pml4);
    }
    wr64($t + T_PML4, 0);
    wr64($t + T_STATE, TASK_FREE);
    Sched::$nr = Sched::$nr - 1;
}

function task_by_pid(int $pid): int
{
    if ($pid <= 0) {
        return 0;
    }
    $i = 0;
    while ($i < NR_TASKS) {
        $t = task_rec($i);
        $s = rd64($t + T_STATE);
        if ($s != TASK_FREE && rd64($t + T_PID) == $pid) {
            return $t;
        }
        $i++;
    }
    return 0;
}

function pgrp_exists(int $pgid): bool
{
    $i = 0;
    while ($i < NR_TASKS) {
        $t = task_rec($i);
        $s = rd64($t + T_STATE);
        if ($s != TASK_FREE && $s != TASK_ZOMBIE && rd64($t + T_PGID) == $pgid) {
            return true;
        }
        $i++;
    }
    return false;
}

// ---- switching -----------------------------------------------------------

function task_save(int $t): void
{
    wr64($t + T_PML4, Proc::$pml4);
    wr64($t + T_BRK0, Proc::$brk_start);
    wr64($t + T_BRK, Proc::$brk);
    wr64($t + T_MMAP, Proc::$mmap_next);
    wr64($t + T_STKLOW, Proc::$stack_low);
    wr64($t + T_EXELEN, Proc::$exelen);
    wr64($t + T_CWDLEN, Proc::$cwdlen);
    wr64($t + T_FSBASE, Proc::$fs_base);
    wr64($t + T_UMASK, Proc::$umask);
}

function task_load(int $t): void
{
    Proc::$pid = rd64($t + T_PID);
    Proc::$pml4 = rd64($t + T_PML4);
    Proc::$brk_start = rd64($t + T_BRK0);
    Proc::$brk = rd64($t + T_BRK);
    Proc::$mmap_next = rd64($t + T_MMAP);
    Proc::$stack_low = rd64($t + T_STKLOW);
    Proc::$exe = rd64($t + T_EXEBUF);
    Proc::$exelen = rd64($t + T_EXELEN);
    Proc::$cwd = rd64($t + T_CWDBUF);
    Proc::$cwdlen = rd64($t + T_CWDLEN);
    Proc::$fs_base = rd64($t + T_FSBASE);
    Proc::$umask = rd64($t + T_UMASK);
    Fd::$tab = rd64($t + T_FDTAB);
    if (Proc::$pml4 != 0 && (read_cr3() & PTE_ADDR) != Proc::$pml4) {
        write_cr3(Proc::$pml4);
    }
    wrmsr(MSR_FS_BASE, Proc::$fs_base);
    wrmsr(MSR_GS_BASE, rd64($t + T_GSBASE));
    $top = kstack_top($t);
    wr64(tss_addr() + 4, $top);
    set_syscall_stack($top);
}

function task_switch(int $next): void
{
    $cur = Sched::$cur;
    if ($next == $cur) {
        return;
    }
    fpu_save(rd64($cur + T_FPU));
    task_save($cur);
    Sched::$switches = Sched::$switches + 1;
    Sched::$cur = $next;
    task_load($next);
    fpu_restore(rd64($next + T_FPU));
    switch_stack($cur + T_RSP, rd64($next + T_RSP));
}

// Next runnable task after the current one (round robin), or 0. Zombies
// nobody will wait for are freed on the way.
function pick_next(): int
{
    $base = intdiv(Sched::$cur - Sched::$tab, PAGE);
    $k = 1;
    while ($k <= NR_TASKS) {
        $t = task_rec(($base + $k) % NR_TASKS);
        $s = rd64($t + T_STATE);
        if ($s == TASK_RUNNING) {
            return $t;
        }
        if ($s == TASK_ZOMBIE && rd64($t + T_AUTOREAP) != 0 && $t != Sched::$cur) {
            task_free($t);
        }
        $k++;
    }
    return 0;
}

// Give up the CPU. Returns once the current task is runnable and picked
// again (immediately, if nothing else wants to run).
function schedule(): void
{
    while (true) {
        $n = pick_next();
        if ($n != 0) {
            task_switch($n);
            return;
        }
        // Nothing to run: wait for an interrupt (input, the timer).
        Sched::$idling = true;
        cpu_idle();
        Sched::$idling = false;
        sched_timers();
    }
}

// Sleep until woken via wake($chan), a signal, or $deadline (boot ns,
// 0 = none). Callers re-check their condition in a loop.
function sleep_on(int $chan, int $deadline): void
{
    $t = Sched::$cur;
    wr64($t + T_STATE, TASK_SLEEPING);
    wr64($t + T_CHAN, $chan);
    wr64($t + T_DEADLINE, $deadline);
    schedule();
    wr64($t + T_CHAN, 0);
    wr64($t + T_DEADLINE, 0);
}

function wake(int $chan): void
{
    $i = 0;
    while ($i < NR_TASKS) {
        $t = task_rec($i);
        if (rd64($t + T_STATE) == TASK_SLEEPING && rd64($t + T_CHAN) == $chan) {
            wr64($t + T_STATE, TASK_RUNNING);
        }
        $i++;
    }
}

// Timer tick work: expire sleeps and ITIMER_REAL/alarm.
function sched_timers(): void
{
    $now = time_boot_ns();
    $i = 0;
    while ($i < NR_TASKS) {
        $t = task_rec($i);
        $s = rd64($t + T_STATE);
        if ($s == TASK_SLEEPING) {
            $d = rd64($t + T_DEADLINE);
            if ($d != 0 && $now >= $d) {
                wr64($t + T_STATE, TASK_RUNNING);
            }
        }
        if ($s != TASK_FREE && $s != TASK_ZOMBIE) {
            $a = rd64($t + T_ALARM);
            if ($a != 0 && $now >= $a) {
                $iv = rd64($t + T_ITVAL);
                if ($iv > 0) {
                    wr64($t + T_ALARM, $a + $iv);
                    if ($a + $iv <= $now) {
                        wr64($t + T_ALARM, $now + $iv);
                    }
                } else {
                    wr64($t + T_ALARM, 0);
                }
                send_signal($t, SIGALRM);
            }
        }
        $i++;
    }
}

// The timer interrupt (100 Hz).
function timer_tick(bool $user): void
{
    Sched::$ticks = Sched::$ticks + 1;
    $t = Sched::$cur;
    if (Sched::$idling) {
        Sched::$idle_ticks = Sched::$idle_ticks + 1;
    } else if ($t != 0) {
        if ($user) {
            wr64($t + T_UTICKS, rd64($t + T_UTICKS) + 1);
        } else {
            wr64($t + T_STICKS, rd64($t + T_STICKS) + 1);
        }
    }
    tty_rx_poll();
    sched_timers();
    if ($user && $t != 0) {
        schedule();      // preempt: round robin, one tick per slice
    }
}

const PIT_HZ = 100;

function timer_init(): void
{
    $div = intdiv(1193182 + intdiv(PIT_HZ, 2), PIT_HZ);
    outb(0x43, 0x34);           // channel 0, lo/hi, mode 2 (rate generator)
    outb(0x40, $div & 0xFF);
    outb(0x40, $div >> 8);
}

// ---- the first process ---------------------------------------------------

function task_create_init(): int
{
    Sched::$next_pid = 1;
    $t = task_alloc();
    Sched::$cur = $t;
    task_load($t);
    wr64($t + T_STATE, TASK_RUNNING);
    wr64($t + T_EXITSIG, SIGCHLD);
    Proc::$umask = 0x12;
    return $t;
}

// ---- fork / clone --------------------------------------------------------

function do_fork(int $f, int $flags, int $newsp, int $ptid, int $ctid, int $tls): int
{
    if (($flags & CLONE_THREAD) != 0) {
        return -EINVAL;    // no threads (yet)
    }
    $p = Sched::$cur;
    $c = task_alloc();
    if ($c == 0) {
        return -EAGAIN;
    }
    $pml4 = vmm_clone(Proc::$pml4);
    if ($pml4 == 0) {
        task_free($c);
        return -ENOMEM;
    }
    $pid = rd64($c + T_PID);
    task_save($p);
    // Inherit everything per-process, then reset what fork doesn't keep.
    kmemcpy($c + T_PML4, $p + T_PML4, PAGE - T_PML4);
    prctl_fork($c);
    wr64($c + T_PML4, $pml4);
    wr64($c + T_STATE, TASK_RUNNING);
    wr64($c + T_PPID, rd64($p + T_PID));
    wr64($c + T_PGID, rd64($p + T_PGID));
    wr64($c + T_SID, rd64($p + T_SID));
    wr64($c + T_CHAN, 0);
    wr64($c + T_DEADLINE, 0);
    wr64($c + T_PEND, 0);
    wr64($c + T_HAVESAVED, 0);
    wr64($c + T_EXITSIG, $flags & 0xFF);
    wr64($c + T_STOPREP, 0);
    wr64($c + T_CONTREP, 0);
    wr64($c + T_VFORK, 0);
    wr64($c + T_ALARM, 0);
    wr64($c + T_ITVAL, 0);
    wr64($c + T_FAULTSIG, 0);
    wr64($c + T_AUTOREAP, 0);
    wr64($c + T_UTICKS, 0);
    wr64($c + T_STICKS, 0);
    wr64($c + T_CUTICKS, 0);
    wr64($c + T_CSTICKS, 0);
    wr64($c + T_START, time_boot_ns());
    wr64($c + T_CTID, 0);
    kmemcpy(rd64($c + T_EXEBUF), Proc::$exe, PAGE);
    kmemcpy(rd64($c + T_CWDBUF), Proc::$cwd, PAGE);
    fd_fork(rd64($c + T_FDTAB), Fd::$tab);
    fpu_save(rd64($p + T_FPU));
    kmemcpy(rd64($c + T_FPU), rd64($p + T_FPU), PAGE);

    if (($flags & CLONE_SETTLS) != 0) {
        wr64($c + T_FSBASE, $tls);
    }
    if (($flags & CLONE_PARENT_SETTID) != 0 && user_ok($ptid, 4)) {
        wr32($ptid, $pid);
        $pp = vmm_translate($pml4, $ptid);
        if ($pp >= 0) {
            wr32(phys_to_virt($pp), $pid);
        }
    }
    if (($flags & CLONE_CHILD_SETTID) != 0) {
        $cp = vmm_translate($pml4, $ctid);
        if ($cp >= 0 && (($ctid & 0xFFF) <= PAGE - 4)) {
            wr32(phys_to_virt($cp), $pid);
        }
    }
    if (($flags & CLONE_CHILD_CLEARTID) != 0) {
        wr64($c + T_CTID, $ctid);
    }

    // The child's kernel stack: a copy of our trap frame (returning 0),
    // under a switch_stack frame that "returns" into fork_entry.
    $cf = task_frame($c);
    kmemcpy($cf, $f, FRAME_SIZE);
    wr64($cf + F_RAX, 0);
    if ($newsp != 0) {
        wr64($cf + F_RSP, $newsp);
    }
    wr64($cf - 8, fork_entry_addr());
    kmemset($cf - 56, 0, 48);
    wr64($c + T_RSP, $cf - 56);

    if (($flags & CLONE_VFORK) != 0) {
        wr64($c + T_VFORK, 1);
        while (rd64($c + T_VFORK) == 1 && rd64($c + T_PID) == $pid) {
            sleep_on($c + T_VFORK, 0);
        }
    }
    return $pid;
}

// A vfork child has exec'd or exited: let the parent go.
function vfork_release(int $t): void
{
    if (rd64($t + T_VFORK) != 0) {
        wr64($t + T_VFORK, 0);
        wake($t + T_VFORK);
    }
}

// ---- exit / wait ---------------------------------------------------------

// The current process is gone. $status is in wait(2) format.
function proc_exit(int $status): void
{
    $t = Sched::$cur;
    $pid = rd64($t + T_PID);
    if ($pid == 1) {
        klog("");
        kputs("Kernel panic - not syncing: Attempted to kill init! exitcode=0x");
        kput_hex_w($status, 8);
        kputs("\n");
        cpu_cli();
        while (true) {
            cpu_halt();
        }
    }
    $ctid = rd64($t + T_CTID);
    if ($ctid != 0 && user_ok($ctid, 4)) {
        wr32($ctid, 0);
    }
    fd_close_all();
    vmm_clear_user(Proc::$pml4);
    vfork_release($t);
    wr64($t + T_ALARM, 0);

    // Orphans go to the nearest child subreaper, else init; those that
    // asked get their parent-death signal.
    $rpid = reaper_for($t);
    $reaper = task_by_pid($rpid);
    $i = 0;
    while ($i < NR_TASKS) {
        $c = task_rec($i);
        if (rd64($c + T_STATE) != TASK_FREE && $c != $t && rd64($c + T_PPID) == $pid) {
            wr64($c + T_PPID, $rpid);
            if (rd64($c + T_STATE) == TASK_ZOMBIE) {
                if ($reaper != 0) {
                    wake($reaper);
                }
            } else if (rd64($c + T_PDEATHSIG) != 0) {
                send_signal($c, rd64($c + T_PDEATHSIG));
            }
        }
        $i++;
    }
    if (rd64($t + T_SID) == $pid) {
        tty_session_end($pid);
    }

    wr64($t + T_STATUS, $status);
    wr64($t + T_STATE, TASK_ZOMBIE);
    $parent = task_by_pid(rd64($t + T_PPID));
    if ($parent != 0) {
        $act = sigact($parent, SIGCHLD);
        if (rd64($act) == SIG_IGN || (rd64($act + 8) & SA_NOCLDWAIT) != 0) {
            wr64($t + T_AUTOREAP, 1);
        } else if (rd64($t + T_EXITSIG) != 0) {
            send_signal($parent, rd64($t + T_EXITSIG));
        }
        wake($parent);
    } else {
        wr64($t + T_AUTOREAP, 1);
    }
    schedule();
    kpanic("zombie scheduled");
}

// Does child $c match wait4's pid argument?
function wait_match(int $c, int $pid): bool
{
    if ($pid > 0) {
        return rd64($c + T_PID) == $pid;
    }
    if ($pid == 0) {
        return rd64($c + T_PGID) == rd64(Sched::$cur + T_PGID);
    }
    if ($pid < -1) {
        return rd64($c + T_PGID) == -$pid;
    }
    return true;
}

function sys_wait4(int $pid, int $ustatus, int $options, int $rusage): int
{
    if (($options & ~(WNOHANG | WUNTRACED | WCONTINUED | 0x40000000 | 0x80000000)) != 0) {
        return -EINVAL;
    }
    if ($ustatus != 0 && !user_ok($ustatus, 4)) {
        return -EFAULT;
    }
    if ($rusage != 0) {
        if (!user_ok($rusage, 144)) {
            return -EFAULT;
        }
        kmemset($rusage, 0, 144);
    }
    $me = Sched::$cur;
    $mypid = rd64($me + T_PID);
    while (true) {
        $found = false;
        $i = 0;
        while ($i < NR_TASKS) {
            $c = task_rec($i);
            $s = rd64($c + T_STATE);
            if ($s != TASK_FREE && rd64($c + T_PPID) == $mypid && rd64($c + T_AUTOREAP) == 0 && wait_match($c, $pid)) {
                $found = true;
                $cpid = rd64($c + T_PID);
                if ($s == TASK_ZOMBIE) {
                    if ($ustatus != 0) {
                        wr32($ustatus, rd64($c + T_STATUS));
                    }
                    if ($rusage != 0) {
                        rusage_fill($rusage, rd64($c + T_UTICKS) + rd64($c + T_CUTICKS), rd64($c + T_STICKS) + rd64($c + T_CSTICKS));
                    }
                    wr64($me + T_CUTICKS, rd64($me + T_CUTICKS) + rd64($c + T_UTICKS) + rd64($c + T_CUTICKS));
                    wr64($me + T_CSTICKS, rd64($me + T_CSTICKS) + rd64($c + T_STICKS) + rd64($c + T_CSTICKS));
                    task_free($c);
                    return $cpid;
                }
                if (($options & WUNTRACED) != 0 && $s == TASK_STOPPED && rd64($c + T_STOPREP) != 0) {
                    if ($ustatus != 0) {
                        wr32($ustatus, (rd64($c + T_STOPREP) << 8) | 0x7F);
                    }
                    wr64($c + T_STOPREP, 0);
                    return $cpid;
                }
                if (($options & WCONTINUED) != 0 && rd64($c + T_CONTREP) != 0) {
                    if ($ustatus != 0) {
                        wr32($ustatus, 0xFFFF);
                    }
                    wr64($c + T_CONTREP, 0);
                    return $cpid;
                }
            }
            $i++;
        }
        if (!$found) {
            return -ECHILD;
        }
        if (($options & WNOHANG) != 0) {
            return 0;
        }
        if (signal_pending()) {
            return -ERESTARTSYS;
        }
        sleep_on($me, 0);
    }
    return -ECHILD;
}

// struct rusage: ru_utime and ru_stime timevals from 100 Hz ticks.
function rusage_fill(int $ru, int $uticks, int $sticks): void
{
    wr64($ru, intdiv($uticks, PIT_HZ));
    wr64($ru + 8, ($uticks % PIT_HZ) * intdiv(1000000, PIT_HZ));
    wr64($ru + 16, intdiv($sticks, PIT_HZ));
    wr64($ru + 24, ($sticks % PIT_HZ) * intdiv(1000000, PIT_HZ));
}

function sys_getrusage(int $who, int $ru): int
{
    if (!user_ok($ru, 144)) {
        return -EFAULT;
    }
    kmemset($ru, 0, 144);
    $t = Sched::$cur;
    if ($who == 0 || $who == 1) {        // RUSAGE_SELF, RUSAGE_THREAD
        rusage_fill($ru, rd64($t + T_UTICKS), rd64($t + T_STICKS));
    } else if ($who == -1) {              // RUSAGE_CHILDREN
        rusage_fill($ru, rd64($t + T_CUTICKS), rd64($t + T_CSTICKS));
    } else {
        return -EINVAL;
    }
    return 0;
}

// struct tms, in clock ticks (AT_CLKTCK = 100 = PIT_HZ).
function sys_times(int $buf): int
{
    $t = Sched::$cur;
    if ($buf != 0) {
        if (!user_ok($buf, 32)) {
            return -EFAULT;
        }
        wr64($buf, rd64($t + T_UTICKS));
        wr64($buf + 8, rd64($t + T_STICKS));
        wr64($buf + 16, rd64($t + T_CUTICKS));
        wr64($buf + 24, rd64($t + T_CSTICKS));
    }
    return Sched::$ticks;
}

// ---- process groups and sessions -----------------------------------------

function sys_setpgid(int $pid, int $pgid): int
{
    $me = Sched::$cur;
    $t = $me;
    if ($pid != 0 && $pid != rd64($me + T_PID)) {
        $t = task_by_pid($pid);
        if ($t == 0 || rd64($t + T_PPID) != rd64($me + T_PID)) {
            return -ESRCH;
        }
        if (rd64($t + T_SID) != rd64($me + T_SID)) {
            return -EPERM;
        }
    }
    if ($pgid < 0) {
        return -EINVAL;
    }
    if ($pgid == 0) {
        $pgid = rd64($t + T_PID);
    }
    if (rd64($t + T_SID) == rd64($t + T_PID)) {
        return -EPERM;    // session leaders can't move
    }
    wr64($t + T_PGID, $pgid);
    return 0;
}

function sys_getpgid(int $pid): int
{
    $t = Sched::$cur;
    if ($pid != 0) {
        $t = task_by_pid($pid);
        if ($t == 0) {
            return -ESRCH;
        }
    }
    return rd64($t + T_PGID);
}

function sys_getsid(int $pid): int
{
    $t = Sched::$cur;
    if ($pid != 0) {
        $t = task_by_pid($pid);
        if ($t == 0) {
            return -ESRCH;
        }
    }
    return rd64($t + T_SID);
}

function sys_setsid(): int
{
    $t = Sched::$cur;
    $pid = rd64($t + T_PID);
    if (pgrp_exists($pid)) {
        return -EPERM;
    }
    wr64($t + T_SID, $pid);
    wr64($t + T_PGID, $pid);
    wr64($t + T_CTTY, 0);
    return $pid;
}

function sys_getppid(): int
{
    return rd64(Sched::$cur + T_PPID);
}
