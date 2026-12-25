<?php
// Processes: the task table, the scheduler, fork/clone, exit and wait4.
//
// Every task has its own kernel stack. A task that blocks inside a syscall
// simply calls schedule(), which switches kernel stacks (switch_stack in
// entry.S); when it is picked again it returns from schedule() and carries
// on. The kernel is never preempted: interrupts are only enabled in user
// mode and in the idle loop. With several CPUs, kernel code is serialized
// by one big lock (smp.c / smp.php), so the code here still sees a single
// thread of kernel execution; T_ONCPU says which CPU runs each task.
//
// The running task's hot state (address space, brk, cwd, fd table, ...)
// lives in the Proc and Fd statics, the way the single-process kernel had
// it; task_save/task_load move it to and from the task record on a switch.
// Everything other tasks need to see (pid, parent, state, signals) is only
// ever kept in the record.
//
// A task is a thread; a process is a thread group (T_TGID). Threads share
// the address space (T_MM), and usually the descriptor table (T_FDTAB)
// and signal handlers (T_SIGHAND), which are pages refcounted with
// page_get/page_put.
//
// Task record (one page):
//   persistent per slot (survive reuse):
//     0 kernel stack base   8 exe buffer   16 cwd buffer
//    32 FPU save area
//   per task (zeroed at fork):
//    24 fd table (shared object)   64.. see the T_ constants

const NR_TASKS = 512;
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
const T_MM = 120;          // address space (mm/vma.php), shared by threads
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
const T_CTTY = 280;       // controlling tty record (0 = none)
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
const T_TGID = 472;       // thread group (process) id
const T_SIGHAND = 480;    // 64 sigactions of 32 bytes (shared page)
const T_GEXIT = 488;      // being killed by exit_group / execve of another thread
const T_FUTEX = 496;      // set by futex wake
// 504..527: scheduling attributes (schedattr.php)
const T_ONCPU = 528;      // CPU number + 1 while it is some CPU's current task
const T_AFFINITY = 536;   // allowed CPUs (bit mask); 0 = all

const TASK_FREE = 0;
const TASK_RUNNING = 1;   // runnable (or running)
const TASK_SLEEPING = 2;
const TASK_STOPPED = 3;
const TASK_ZOMBIE = 4;

const CLONE_VM = 0x100;
const CLONE_FS = 0x200;
const CLONE_FILES = 0x400;
const CLONE_SIGHAND = 0x800;
const CLONE_PARENT = 0x8000;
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
                $fpu = kpage_alloc(1);
                if ($ks == 0 || $exe == 0 || $cwd == 0 || $fpu == 0) {
                    return 0;
                }
                wr64($t + T_KSTACK, $ks);
                wr64($t + T_EXEBUF, $exe);
                wr64($t + T_CWDBUF, $cwd);
                wr64($t + T_FPU, $fpu);
            }
            kmemset($t + 64, 0, PAGE - 64);
            wr64($t + T_FDTAB, 0);
            wr64($t + T_PID, pid_alloc());
            wr64($t + T_TGID, rd64($t + T_PID));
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
    $mm = rd64($t + T_MM);
    if ($mm != 0) {
        mm_put($mm);
    }
    wr64($t + T_MM, 0);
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
    wr64($t + T_EXELEN, Proc::$exelen);
    wr64($t + T_CWDLEN, Proc::$cwdlen);
    wr64($t + T_FSBASE, Proc::$fs_base);
    wr64($t + T_UMASK, Proc::$umask);
}

// The statics that cache the running task (no hardware state).
function task_load_globals(int $t): void
{
    Proc::$pid = rd64($t + T_TGID);
    Proc::$mm = rd64($t + T_MM);
    Proc::$pml4 = Vmm::$kernel_pml4;
    if (Proc::$mm != 0) {
        Proc::$pml4 = rd64(Proc::$mm + MM_PML4);
    }
    Proc::$exe = rd64($t + T_EXEBUF);
    Proc::$exelen = rd64($t + T_EXELEN);
    Proc::$cwd = rd64($t + T_CWDBUF);
    Proc::$cwdlen = rd64($t + T_CWDLEN);
    Proc::$fs_base = rd64($t + T_FSBASE);
    Proc::$umask = rd64($t + T_UMASK);
    Fd::$tab = rd64($t + T_FDTAB);
}

// Make $t this CPU's running task: statics, page table, TLS bases, stacks.
function task_load(int $t): void
{
    task_load_globals($t);
    if ((read_cr3() & PTE_ADDR) != Proc::$pml4) {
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
    // $cur's stack stays live until switch_stack has saved it, but nobody
    // else can pick it before then: they would need the lock we hold.
    wr64($cur + T_ONCPU, 0);
    wr64($next + T_ONCPU, Smp::$cpu + 1);
    if (rd64($cur + T_STATE) == TASK_RUNNING && !is_idle_task($cur)) {
        Smp::$kicks = Smp::$kicks + 1;   // preempted, still runnable: an idle CPU can take it
    }
    Sched::$cur = $next;
    task_load($next);
    fpu_restore(rd64($next + T_FPU));
    switch_stack($cur + T_RSP, rd64($next + T_RSP));
}

// Next runnable task for this CPU after the current one (round robin), or
// 0. Skips tasks running on other CPUs or not allowed here. Zombies nobody
// will wait for are freed on the way.
function pick_next(): int
{
    $cur = Sched::$cur;
    $cpu = Smp::$cpu;
    $base = $cpu;
    if (!is_idle_task($cur)) {
        $base = intdiv($cur - Sched::$tab, PAGE);
    }
    $k = 1;
    while ($k <= NR_TASKS) {
        $t = task_rec(($base + $k) % NR_TASKS);
        $s = rd64($t + T_STATE);
        if ($s == TASK_RUNNING) {
            if (($t == $cur || rd64($t + T_ONCPU) == 0) && task_allowed($t, $cpu)) {
                return $t;
            }
        } else if ($s == TASK_ZOMBIE && rd64($t + T_AUTOREAP) != 0 && rd64($t + T_ONCPU) == 0) {
            task_free($t);
        }
        $k++;
    }
    return 0;
}

// Give up the CPU. Returns once the current task is runnable and picked
// again (immediately, if nothing else wants to run). With nothing to run,
// a task hands over to this CPU's idle task, which halts.
function schedule(): void
{
    while (true) {
        $n = pick_next();
        if ($n != 0) {
            task_switch($n);
            return;
        }
        $idle = idle_task(Smp::$cpu);
        if (Sched::$cur != $idle) {
            task_switch($idle);
            return;
        }
        Sched::$idling = true;
        idle_wait();
        Sched::$idling = false;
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
            task_wakeup($t);
        }
        $i++;
    }
}

// Wake at most $n tasks sleeping on $chan (futex). Returns how many.
function wake_n(int $chan, int $n): int
{
    $k = 0;
    $i = 0;
    while ($i < NR_TASKS && $k < $n) {
        $t = task_rec($i);
        if (rd64($t + T_STATE) == TASK_SLEEPING && rd64($t + T_CHAN) == $chan) {
            task_wakeup($t);
            wr64($t + T_FUTEX, 1);
            $k++;
        }
        $i++;
    }
    return $k;
}

// Timer tick work: expire sleeps and ITIMER_REAL/alarm.
function sched_timers(): void
{
    $now = time_boot_ns();
    kobj_timers($now);
    $i = 0;
    while ($i < NR_TASKS) {
        $t = task_rec($i);
        $s = rd64($t + T_STATE);
        if ($s == TASK_SLEEPING) {
            $d = rd64($t + T_DEADLINE);
            if ($d != 0 && $now >= $d) {
                task_wakeup($t);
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

// The PIT interrupt (100 Hz, boot CPU): time-based work for everyone,
// plus this CPU's own tick.
function timer_tick(bool $user): void
{
    Sched::$ticks = Sched::$ticks + 1;
    $t = Sched::$cur;
    cpu_tick(Smp::$cpu, $user);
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
    $fds = pmm_alloc();
    $sh = pmm_alloc();
    if ($t == 0 || $fds == 0 || $sh == 0) {
        kpanic("out of memory creating init");
    }
    wr64($t + T_FDTAB, phys_to_virt($fds));
    wr64($t + T_SIGHAND, phys_to_virt($sh));
    Sched::$cur = $t;
    task_load($t);
    wr64($t + T_STATE, TASK_RUNNING);
    wr64($t + T_ONCPU, 1);
    wr64($t + T_EXITSIG, SIGCHLD);
    Proc::$umask = 0x12;
    return $t;
}

// ---- fork / clone --------------------------------------------------------

// Drop a reference to a shared page object (fd table, handlers); true if
// it was the last one (the caller then tears it down and frees it).
function obj_put_last(int $va): bool
{
    $p = $va - Pmm::$hhdm;
    if (page_ref($p) <= 1) {
        return true;
    }
    page_put($p);
    return false;
}

function obj_get(int $va): void
{
    page_get($va - Pmm::$hhdm);
}

function do_fork(int $f, int $flags, int $newsp, int $ptid, int $ctid, int $tls): int
{
    $thread = ($flags & CLONE_THREAD) != 0;
    if ($thread && (($flags & CLONE_SIGHAND) == 0 || ($flags & CLONE_VM) == 0)) {
        return -EINVAL;
    }
    if (($flags & CLONE_SIGHAND) != 0 && ($flags & CLONE_VM) == 0) {
        return -EINVAL;
    }
    $p = Sched::$cur;
    $c = task_alloc();
    if ($c == 0) {
        return -EAGAIN;
    }
    $mm = 0;
    if (($flags & CLONE_VM) != 0) {
        $mm = Proc::$mm;
        mm_get($mm);
    } else {
        $mm = mm_clone(Proc::$mm);
        if ($mm == 0) {
            wr64($c + T_STATE, TASK_FREE);
            Sched::$nr = Sched::$nr - 1;
            return -ENOMEM;
        }
    }
    $fds = Fd::$tab;
    if (($flags & CLONE_FILES) != 0) {
        obj_get($fds);
    } else {
        $np = pmm_alloc();
        if ($np == 0) {
            mm_put($mm);
            wr64($c + T_STATE, TASK_FREE);
            Sched::$nr = Sched::$nr - 1;
            return -ENOMEM;
        }
        $fds = phys_to_virt($np);
        fd_fork($fds, Fd::$tab);
    }
    $sh = rd64($p + T_SIGHAND);
    if (($flags & CLONE_SIGHAND) != 0) {
        obj_get($sh);
    } else {
        $np = pmm_alloc();
        if ($np == 0) {
            fd_table_put($fds);
            mm_put($mm);
            wr64($c + T_STATE, TASK_FREE);
            Sched::$nr = Sched::$nr - 1;
            return -ENOMEM;
        }
        kmemcpy(phys_to_virt($np), $sh, 64 * 32);
        $sh = phys_to_virt($np);
    }
    $pid = rd64($c + T_PID);
    task_save($p);
    // Inherit everything per-task, then reset what fork doesn't keep.
    kmemcpy($c + T_MM, $p + T_MM, PAGE - T_MM);
    prctl_fork($c);
    wr64($c + T_PID, $pid);
    wr64($c + T_MM, $mm);
    wr64($c + T_FDTAB, $fds);
    wr64($c + T_SIGHAND, $sh);
    wr64($c + T_ONCPU, 0);
    task_wakeup($c);
    if ($thread) {
        wr64($c + T_TGID, rd64($p + T_TGID));
        wr64($c + T_PPID, rd64($p + T_PPID));
        wr64($c + T_EXITSIG, 0);
        wr64($c + T_AUTOREAP, 1);
    } else {
        wr64($c + T_TGID, $pid);
        wr64($c + T_PPID, rd64($p + T_TGID));
        if (($flags & CLONE_PARENT) != 0) {
            wr64($c + T_PPID, rd64($p + T_PPID));
        }
        wr64($c + T_EXITSIG, $flags & 0xFF);
        wr64($c + T_AUTOREAP, 0);
        // A new process starts with no pending signals of its own.
        wr64($c + T_PEND, 0);
    }
    wr64($c + T_PEND, 0);
    wr64($c + T_PGID, rd64($p + T_PGID));
    wr64($c + T_SID, rd64($p + T_SID));
    wr64($c + T_CHAN, 0);
    wr64($c + T_DEADLINE, 0);
    wr64($c + T_HAVESAVED, 0);
    wr64($c + T_STOPREP, 0);
    wr64($c + T_CONTREP, 0);
    wr64($c + T_VFORK, 0);
    wr64($c + T_ALARM, 0);
    wr64($c + T_ITVAL, 0);
    wr64($c + T_FAULTSIG, 0);
    wr64($c + T_UTICKS, 0);
    wr64($c + T_STICKS, 0);
    wr64($c + T_CUTICKS, 0);
    wr64($c + T_CSTICKS, 0);
    wr64($c + T_START, time_boot_ns());
    wr64($c + T_CTID, 0);
    wr64($c + T_GEXIT, 0);
    wr64($c + T_FUTEX, 0);
    if ($thread) {
        // Threads get a fresh alternate-stack setting (Linux: none).
        wr64($c + T_ALTSP, 0);
        wr64($c + T_ALTSIZE, 0);
        wr64($c + T_ALTFLAGS, SS_DISABLE);
        wr64($c + T_ALTFLAGS, 0);
    }
    kmemcpy(rd64($c + T_EXEBUF), Proc::$exe, PAGE);
    kmemcpy(rd64($c + T_CWDBUF), Proc::$cwd, PAGE);
    fpu_save(rd64($p + T_FPU));
    kmemcpy(rd64($c + T_FPU), rd64($p + T_FPU), PAGE);

    if (($flags & CLONE_SETTLS) != 0) {
        wr64($c + T_FSBASE, $tls);
    }
    if (($flags & CLONE_PARENT_SETTID) != 0 && user_ok($ptid, 4)) {
        wr32($ptid, $pid);
    }
    if (($flags & CLONE_CHILD_SETTID) != 0 && (($ctid & 0xFFF) <= PAGE - 4)) {
        if (($flags & CLONE_VM) != 0) {
            if (user_ok($ctid, 4)) {
                wr32($ctid, $pid);
            }
        } else {
            // In the child's (copy-on-write) space: write through its own
            // private copy of the page.
            $saved = Proc::$mm;
            $savedp = Proc::$pml4;
            Proc::$mm = $mm;
            Proc::$pml4 = rd64($mm + MM_PML4);
            write_cr3(Proc::$pml4);
            if (user_ok($ctid, 4)) {
                wr32($ctid, $pid);
            }
            Proc::$mm = $saved;
            Proc::$pml4 = $savedp;
            write_cr3($savedp);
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

function fd_table_put(int $fds): void
{
    if ($fds == 0) {
        return;
    }
    if (obj_put_last($fds)) {
        $saved = Fd::$tab;
        Fd::$tab = $fds;
        fd_close_all();
        Fd::$tab = $saved;
        pmm_free($fds - Pmm::$hhdm);
    }
}

// Other live threads of $t's group.
function group_others(int $t): int
{
    $g = rd64($t + T_TGID);
    $n = 0;
    $i = 0;
    while ($i < NR_TASKS) {
        $o = task_rec($i);
        $s = rd64($o + T_STATE);
        if ($o != $t && $s != TASK_FREE && $s != TASK_ZOMBIE && rd64($o + T_TGID) == $g) {
            $n++;
        }
        $i++;
    }
    return $n;
}

// Kill the other threads of the current group (exit_group, execve).
function group_kill_others(): void
{
    $me = Sched::$cur;
    $g = rd64($me + T_TGID);
    $i = 0;
    while ($i < NR_TASKS) {
        $o = task_rec($i);
        $s = rd64($o + T_STATE);
        if ($o != $me && $s != TASK_FREE && $s != TASK_ZOMBIE && rd64($o + T_TGID) == $g) {
            wr64($o + T_GEXIT, 1);
            sigbit_set($o + T_PEND, SIGKILL);
            if ($s == TASK_SLEEPING || $s == TASK_STOPPED) {
                task_wakeup($o);
            }
            task_kick($o);
        }
        $i++;
    }
}

function exec_kill_threads(): void
{
    group_kill_others();
}

// exit_group / a fatal signal: the whole process goes, with $status.
function group_exit(int $status): void
{
    $t = Sched::$cur;
    $leader = task_by_pid(rd64($t + T_TGID));
    if ($leader != 0 && rd64($leader + T_GEXIT) == 0) {
        wr64($leader + T_STATUS, $status);
        wr64($leader + T_GEXIT, 2);
    }
    group_kill_others();
    proc_exit($status);
}

// ---- exit / wait ---------------------------------------------------------

// The current thread is gone ($status in wait(2) format). The last
// thread out takes the process with it.
function proc_exit(int $status): void
{
    $t = Sched::$cur;
    $tgid = rd64($t + T_TGID);
    if ($tgid == 1 && group_others($t) == 0) {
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
    if ($ctid != 0 && Proc::$mm != 0 && user_ok($ctid, 4)) {
        wr32($ctid, 0);
        futex_wake_addr($ctid, 1);
    }
    fd_table_put(Fd::$tab);
    wr64($t + T_FDTAB, 0);
    Fd::$tab = 0;
    $sh = rd64($t + T_SIGHAND);
    vfork_release($t);
    wr64($t + T_ALARM, 0);
    // Leave the address space before dropping it.
    $mm = Proc::$mm;
    Proc::$mm = 0;
    Proc::$pml4 = Vmm::$kernel_pml4;
    write_cr3(Vmm::$kernel_pml4);
    wr64($t + T_MM, 0);
    if ($mm != 0) {
        mm_put($mm);
    }

    $leader = task_by_pid($tgid);
    if ($leader != $t && $leader != 0 && rd64($leader + T_GEXIT) == 0) {
        $leader = $leader;   // a plain thread exit: the leader's status stands
    }
    if (group_others($t) > 0) {
        // Other threads carry on. A thread just goes; the leader stays a
        // zombie until the last one is done.
        wr64($t + T_STATE, TASK_ZOMBIE);
        if ($leader == $t) {
            if (rd64($t + T_GEXIT) != 2) {
                wr64($t + T_STATUS, $status);
            }
        } else {
            wr64($t + T_AUTOREAP, 1);
        }
        if ($sh != 0 && !obj_put_last($sh)) {
            $sh = 0;
        }
        schedule();
        kpanic("zombie scheduled");
    }
    // Last thread: the process exits. Report through the leader.
    if ($leader != 0 && $leader != $t) {
        wr64($t + T_STATE, TASK_ZOMBIE);
        wr64($t + T_AUTOREAP, 1);
        if (rd64($leader + T_GEXIT) == 2) {
            $status = rd64($leader + T_STATUS);
        } else {
            $status = rd64($leader + T_STATUS);
        }
    } else {
        $leader = $t;
        if (rd64($t + T_GEXIT) == 2) {
            $status = rd64($t + T_STATUS);
        }
    }
    process_exit_notify($leader, $status);
    if ($sh != 0 && obj_put_last($sh)) {
        pmm_free($sh - Pmm::$hhdm);
    }
    wr64($t + T_SIGHAND, 0);
    schedule();
    kpanic("zombie scheduled");
}

// The process led by $l has ended: reparent its children, end its
// session, and tell the parent.
function process_exit_notify(int $l, int $status): void
{
    $pid = rd64($l + T_TGID);
    // Orphans go to the nearest child subreaper, else init; those that
    // asked get their parent-death signal.
    $rpid = reaper_for($l);
    $reaper = task_by_pid($rpid);
    $i = 0;
    while ($i < NR_TASKS) {
        $c = task_rec($i);
        if (rd64($c + T_STATE) != TASK_FREE && rd64($c + T_TGID) != $pid && rd64($c + T_PPID) == $pid) {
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
    if (rd64($l + T_SID) == $pid) {
        tty_session_end($pid);
    }
    wr64($l + T_STATUS, $status);
    wr64($l + T_STATE, TASK_ZOMBIE);
    $parent = task_by_pid(rd64($l + T_PPID));
    if ($parent != 0) {
        $act = sigact($parent, SIGCHLD);
        if (rd64($act) == SIG_IGN || (rd64($act + 8) & SA_NOCLDWAIT) != 0) {
            wr64($l + T_AUTOREAP, 1);
        } else if (rd64($l + T_EXITSIG) != 0) {
            send_signal($parent, rd64($l + T_EXITSIG));
        }
        wake($parent);
        wake_group($parent);
    } else {
        wr64($l + T_AUTOREAP, 1);
    }
}

// Wake every thread of $t's group sleeping on its own record (wait4 in a
// non-leader thread sleeps on itself).
function wake_group(int $t): void
{
    $g = rd64($t + T_TGID);
    $i = 0;
    while ($i < NR_TASKS) {
        $o = task_rec($i);
        if (rd64($o + T_STATE) == TASK_SLEEPING && rd64($o + T_TGID) == $g && rd64($o + T_CHAN) == $o) {
            task_wakeup($o);
        }
        $i++;
    }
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
    $mypid = rd64($me + T_TGID);
    while (true) {
        $found = false;
        $i = 0;
        while ($i < NR_TASKS) {
            $c = task_rec($i);
            $s = rd64($c + T_STATE);
            if ($s != TASK_FREE && rd64($c + T_PPID) == $mypid && rd64($c + T_PID) == rd64($c + T_TGID) && rd64($c + T_AUTOREAP) == 0 && wait_match($c, $pid)) {
                $found = true;
                $cpid = rd64($c + T_PID);
                if ($s == TASK_ZOMBIE && group_others($c) == 0) {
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

// waitid(2). idtype: P_ALL 0, P_PID 1, P_PGID 2 (no pidfds). Fills a
// siginfo_t: si_signo 0, si_code 8, si_pid 16, si_uid 20, si_status 24.
function sys_waitid(int $idtype, int $id, int $info, int $options, int $rusage): int
{
    $WNOHANG = 1;
    $WSTOPPED = 2;
    $WEXITED = 4;
    $WCONT = 8;
    $WNOWAIT = 0x01000000;
    if (($options & ~($WNOHANG | $WSTOPPED | $WEXITED | $WCONT | $WNOWAIT | 0x40000000 | 0x80000000)) != 0) {
        return -EINVAL;
    }
    if (($options & ($WSTOPPED | $WEXITED | $WCONT)) == 0) {
        return -EINVAL;
    }
    $sel = -1;
    if ($idtype == 1) {
        if ($id <= 0) {
            return -EINVAL;
        }
        $sel = $id;
    } else if ($idtype == 2) {
        if ($id < 0) {
            return -EINVAL;
        }
        $sel = $id == 0 ? 0 : -$id;
    } else if ($idtype != 0) {
        return -EINVAL;
    }
    if ($info != 0) {
        if (!user_ok($info, 128)) {
            return -EFAULT;
        }
        kmemset($info, 0, 128);
    }
    if ($rusage != 0) {
        if (!user_ok($rusage, 144)) {
            return -EFAULT;
        }
        kmemset($rusage, 0, 144);
    }
    $me = Sched::$cur;
    $mypid = rd64($me + T_TGID);
    while (true) {
        $found = false;
        $i = 0;
        while ($i < NR_TASKS) {
            $c = task_rec($i);
            $s = rd64($c + T_STATE);
            if ($s != TASK_FREE && rd64($c + T_PPID) == $mypid && rd64($c + T_PID) == rd64($c + T_TGID) && rd64($c + T_AUTOREAP) == 0 && wait_match($c, $sel)) {
                $found = true;
                $cpid = rd64($c + T_PID);
                $code = 0;
                $status = 0;
                if (($options & $WEXITED) != 0 && $s == TASK_ZOMBIE && group_others($c) == 0) {
                    $st = rd64($c + T_STATUS);
                    if (($st & 0x7F) == 0) {
                        $code = 1;                          // CLD_EXITED
                        $status = ($st >> 8) & 0xFF;
                    } else {
                        $code = ($st & 0x80) != 0 ? 3 : 2;  // CLD_DUMPED / CLD_KILLED
                        $status = $st & 0x7F;
                    }
                    if ($rusage != 0) {
                        rusage_fill($rusage, rd64($c + T_UTICKS) + rd64($c + T_CUTICKS), rd64($c + T_STICKS) + rd64($c + T_CSTICKS));
                    }
                    if (($options & $WNOWAIT) == 0) {
                        wr64($me + T_CUTICKS, rd64($me + T_CUTICKS) + rd64($c + T_UTICKS) + rd64($c + T_CUTICKS));
                        wr64($me + T_CSTICKS, rd64($me + T_CSTICKS) + rd64($c + T_STICKS) + rd64($c + T_CSTICKS));
                        task_free($c);
                    }
                } else if (($options & $WSTOPPED) != 0 && $s == TASK_STOPPED && rd64($c + T_STOPREP) != 0) {
                    $code = 5;                              // CLD_STOPPED
                    $status = rd64($c + T_STOPREP);
                    if (($options & $WNOWAIT) == 0) {
                        wr64($c + T_STOPREP, 0);
                    }
                } else if (($options & $WCONT) != 0 && rd64($c + T_CONTREP) != 0) {
                    $code = 6;                              // CLD_CONTINUED
                    $status = SIGCONT;
                    if (($options & $WNOWAIT) == 0) {
                        wr64($c + T_CONTREP, 0);
                    }
                }
                if ($code != 0) {
                    if ($info != 0) {
                        wr32($info, SIGCHLD);
                        wr32($info + 8, $code);
                        wr32($info + 16, $cpid);
                        wr32($info + 24, $status);
                    }
                    return 0;
                }
            }
            $i++;
        }
        if (!$found) {
            return -ECHILD;
        }
        if (($options & $WNOHANG) != 0) {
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
