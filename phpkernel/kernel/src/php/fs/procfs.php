<?php
// /proc, Linux-shaped enough for busybox ps/top/free/df/mount.
//
// The root filesystem is a path-keyed read-only inode table, so procfs is
// layered on it:
//  - Generated files are ordinary S_IFREG inodes whose rdev carries a
//    PROC_* kind. Their text is built when the file is opened, into a page
//    owned by the open file description (OF_GEN / OF_GENLEN), so a reader
//    sees one consistent snapshot.
//  - /proc/<pid>/ resolves to the template directory "proc/self" with
//    Path::$ptask naming the task (path_walk does the substitution);
//    "proc/self" itself means the caller.
//  - getdents on /proc appends one directory entry per live pid.

const PROC_KIND = 0x10000;     // rdev marker: PROC_KIND | kind
const PROC_MEMINFO = 1;
const PROC_UPTIME = 2;
const PROC_LOADAVG = 3;
const PROC_MOUNTS = 4;
const PROC_VERSION = 5;
const PROC_STAT = 6;
const PROC_CPUINFO = 7;
const PROC_FILESYSTEMS = 8;
const PROC_MOUNTINFO = 9;
const PROC_POOLSIZE = 10;
const PROC_PID_STAT = 20;
const PROC_PID_STATUS = 21;
const PROC_PID_CMDLINE = 22;
const PROC_PID_COMM = 23;
const PROC_PID_STATM = 24;
const PROC_PID_ENVIRON = 25;

const PROC_NOPID = 1;
const OF_GEN = 40;
const OF_GENLEN = 48;

final class Gen
{
    public static int $p = 0;
    public static int $n = 0;
    public static int $cap = 0;
    public static int $cpuid = 0;     // vendor (12 bytes) at 0, brand at 16
    public static int $scratch = 0;   // GEN_MAX bytes: files are generated here
}

// Largest generated file. Snapshots are copied out of the scratch buffer
// into a window sized to fit.
const GEN_MAX = 65536;

function procfs_init(): void
{
    Gen::$cpuid = kpage_alloc(1);
    Gen::$scratch = kpage_alloc(intdiv(GEN_MAX, PAGE));
    cpu_ident(Gen::$cpuid, Gen::$cpuid + 16);
    procfs_file("proc/meminfo", PROC_MEMINFO);
    procfs_file("proc/uptime", PROC_UPTIME);
    procfs_file("proc/loadavg", PROC_LOADAVG);
    procfs_file("proc/mounts", PROC_MOUNTS);
    procfs_file("proc/version", PROC_VERSION);
    procfs_file("proc/stat", PROC_STAT);
    procfs_file("proc/cpuinfo", PROC_CPUINFO);
    procfs_file("proc/filesystems", PROC_FILESYSTEMS);
    ramfs_ensure("proc/sys", S_IFDIR | 0x16D, 0);
    ramfs_ensure("proc/sys/kernel", S_IFDIR | 0x16D, 0);
    ramfs_ensure("proc/sys/kernel/random", S_IFDIR | 0x16D, 0);
    procfs_file("proc/sys/kernel/random/poolsize", PROC_POOLSIZE);
    procfs_file("proc/self/stat", PROC_PID_STAT);
    procfs_file("proc/self/status", PROC_PID_STATUS);
    procfs_file("proc/self/cmdline", PROC_PID_CMDLINE);
    procfs_file("proc/self/comm", PROC_PID_COMM);
    procfs_file("proc/self/statm", PROC_PID_STATM);
    procfs_file("proc/self/environ", PROC_PID_ENVIRON);
    procfs_file("proc/self/mounts", PROC_MOUNTS);
    procfs_file("proc/self/mountinfo", PROC_MOUNTINFO);
}

function procfs_file(string $path, int $kind): void
{
    ramfs_ensure($path, S_IFREG | 0x124, PROC_KIND | $kind);
}

function proc_kind(int $ino): int
{
    if (!ino_is($ino, S_IFREG)) {
        return 0;
    }
    $r = ino_rdev($ino);
    if (($r & PROC_KIND) == 0) {
        return 0;
    }
    return $r & 0xFFFF;
}

function proc_under(int $ino): bool
{
    return ino_namelen($ino) >= 4 && mem_eq_str(ino_name($ino), 4, "proc")
        && (ino_namelen($ino) == 4 || rd8(ino_name($ino) + 4) == 47);
}

// ---- text building -----------------------------------------------------

function g_mem(int $src, int $n): void
{
    if (Gen::$n + $n > Gen::$cap) {
        $n = Gen::$cap - Gen::$n;
    }
    if ($n > 0) {
        kmemcpy(Gen::$p + Gen::$n, $src, $n);
        Gen::$n = Gen::$n + $n;
    }
}

function g_lit(string $s): void
{
    $p = cstr_ptr($s);
    g_mem($p, kstrlen($p));
}

function g_c(int $c): void
{
    if (Gen::$n < Gen::$cap) {
        wr8(Gen::$p + Gen::$n, $c);
        Gen::$n = Gen::$n + 1;
    }
}

function g_dec(int $v): void
{
    if ($v < 0) {
        g_c(45);
        $v = -$v;
    }
    if ($v >= 10) {
        g_dec(intdiv($v, 10));
    }
    g_c(48 + $v % 10);
}

function g_dec2(int $v): void
{
    g_c(48 + intdiv($v, 10) % 10);
    g_c(48 + $v % 10);
}

// Decimal right-aligned in $w columns (for meminfo's "%8lu kB").
function g_decw(int $v, int $w): void
{
    $d = 1;
    $x = $v;
    while ($x >= 10) {
        $x = intdiv($x, 10);
        $d++;
    }
    while ($d < $w) {
        g_c(32);
        $d++;
    }
    g_dec($v);
}

function g_kb(string $label, int $kb): void
{
    g_lit($label);
    g_decw($kb, 8);
    g_lit(" kB\n");
}

// ---- per-task facts ----------------------------------------------------

function proc_exe_ptr(int $t): int
{
    if ($t == Sched::$cur) {
        return Proc::$exe;
    }
    return rd64($t + T_EXEBUF);
}

function proc_exe_len(int $t): int
{
    if ($t == Sched::$cur) {
        return Proc::$exelen;
    }
    return rd64($t + T_EXELEN);
}

function proc_comm_len(int $t): int
{
    $n = 0;
    while ($n < 15 && rd8($t + T_COMM + $n) != 0) {
        $n++;
    }
    return $n;
}

function proc_state_char(int $t): int
{
    $s = rd64($t + T_STATE);
    if ($s == TASK_SLEEPING) {
        return 83;      // S
    }
    if ($s == TASK_STOPPED) {
        return 84;      // T
    }
    if ($s == TASK_ZOMBIE) {
        return 90;      // Z
    }
    return 82;          // R
}

function proc_has_tty(int $t): bool
{
    return tty_ctty($t) != 0;
}

// Pages of user memory: heap, stack, everything mmap'd. Counted from the
// page tables, so it is the resident size (all memory is resident here).
function task_pml4(int $t): int
{
    $mm = rd64($t + T_MM);
    if ($mm == 0) {
        return 0;
    }
    return rd64($mm + MM_PML4);
}

function proc_user_pages(int $t): int
{
    $pml4 = task_pml4($t);
    if ($pml4 == 0 || rd64($t + T_STATE) == TASK_ZOMBIE) {
        return 0;
    }
    return vmm_count_user($pml4);
}

// Copy [va, va+n) of another address space into Gen.
function g_user(int $pml4, int $va, int $n): void
{
    if ($pml4 == 0) {
        return;
    }
    while ($n > 0) {
        $pa = vmm_translate($pml4, $va);
        if ($pa < 0) {
            return;
        }
        $chunk = PAGE - ($va & 0xFFF);
        if ($chunk > $n) {
            $chunk = $n;
        }
        g_mem(phys_to_virt($pa), $chunk);
        $va += $chunk;
        $n -= $chunk;
    }
}

// ---- generators --------------------------------------------------------

function gen_meminfo(): void
{
    $total = Pmm::$total * 4;
    $free = (Pmm::$total - Pmm::$used) * 4;
    g_kb("MemTotal:       ", $total);
    g_kb("MemFree:        ", $free);
    g_kb("MemAvailable:   ", $free);
    g_kb("Buffers:        ", 0);
    g_kb("Cached:         ", 0);
    g_kb("SwapCached:     ", 0);
    g_kb("Active:         ", 0);
    g_kb("Inactive:       ", 0);
    g_kb("SwapTotal:      ", 0);
    g_kb("SwapFree:       ", 0);
    g_kb("Shmem:          ", 0);
    g_kb("SReclaimable:   ", 0);
}

function gen_uptime(): void
{
    $cs = intdiv(time_boot_ns(), 10000000);
    $idle = Sched::$idle_ticks;
    g_dec(intdiv($cs, 100));
    g_c(46);
    g_dec2($cs % 100);
    g_c(32);
    g_dec(intdiv($idle, 100));
    g_c(46);
    g_dec2($idle % 100);
    g_c(10);
}

function proc_count(bool $running_only): int
{
    $n = 0;
    $i = 0;
    while ($i < NR_TASKS) {
        $s = rd64(task_rec($i) + T_STATE);
        if ($s != TASK_FREE && (!$running_only || $s == TASK_RUNNING)) {
            $n++;
        }
        $i++;
    }
    return $n;
}

function gen_loadavg(): void
{
    g_lit("0.00 0.00 0.00 ");
    g_dec(proc_count(true));
    g_c(47);
    g_dec(proc_count(false));
    g_c(32);
    g_dec(Sched::$last_pid);
    g_c(10);
}

function gen_stat(): void
{
    // Line 0 sums every CPU; then one line per CPU.
    $line = -1;
    while ($line < Smp::$n) {
        $u = 0;
        $sy = 0;
        $id = 0;
        $c = 0;
        while ($c < Smp::$n) {
            if ($line < 0 || $line == $c) {
                $s = Smp::$stat + $c * 32;
                $u += rd64($s + CS_USER);
                $sy += rd64($s + CS_SYS);
                $id += rd64($s + CS_IDLE);
            }
            $c++;
        }
        if ($line < 0) {
            g_lit("cpu  ");
        } else {
            g_lit("cpu");
            g_dec($line);
            g_c(32);
        }
        g_dec($u);
        g_lit(" 0 ");
        g_dec($sy);
        g_c(32);
        g_dec($id);
        g_lit(" 0 0 0 0 0 0\n");
        $line++;
    }
    g_lit("intr 0\nctxt ");
    g_dec(Sched::$switches);
    g_lit("\nbtime ");
    g_dec(Clock::$epoch0);
    g_lit("\nprocesses ");
    g_dec(Sched::$last_pid);
    g_lit("\nprocs_running ");
    g_dec(proc_count(true));
    g_lit("\nprocs_blocked 0\n");
}

function gen_pid_stat(int $t): void
{
    g_dec(rd64($t + T_PID));
    g_lit(" (");
    g_mem($t + T_COMM, proc_comm_len($t));
    g_lit(") ");
    g_c(proc_state_char($t));
    g_c(32);
    g_dec(rd64($t + T_PPID));
    g_c(32);
    g_dec(rd64($t + T_PGID));
    g_c(32);
    g_dec(rd64($t + T_SID));
    if (proc_has_tty($t)) {
        g_c(32);
        g_dec(tty_devnum(tty_ctty($t)));  // tty_nr
        g_c(32);
        g_dec(rd64(tty_ctty($t) + TY_PGRP));
    } else {
        g_lit(" 0 -1");
    }
    g_lit(" 4194304 0 0 0 0 ");         // flags, minflt, cminflt, majflt, cmajflt
    g_dec(rd64($t + T_UTICKS));
    g_c(32);
    g_dec(rd64($t + T_STICKS));
    g_c(32);
    g_dec(rd64($t + T_CUTICKS));
    g_c(32);
    g_dec(rd64($t + T_CSTICKS));
    g_lit(" 20 0 1 0 ");                // priority, nice, threads, itrealvalue
    g_dec(intdiv(rd64($t + T_START), intdiv(1000000000, PIT_HZ)));
    $pages = proc_user_pages($t);
    g_c(32);
    g_dec($pages * PAGE);               // vsize
    g_c(32);
    g_dec($pages);                      // rss
    g_lit(" 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 ");
    g_dec(rd64($t + T_EXITSIG));
    g_lit(" 0 0 0 0 0 0 0 0 0 0 0 0\n");
}

function gen_pid_status(int $t): void
{
    g_lit("Name:\t");
    g_mem($t + T_COMM, proc_comm_len($t));
    g_lit("\nUmask:\t0022\nState:\t");
    $c = proc_state_char($t);
    g_c($c);
    if ($c == 83) {
        g_lit(" (sleeping)");
    } else if ($c == 84) {
        g_lit(" (stopped)");
    } else if ($c == 90) {
        g_lit(" (zombie)");
    } else {
        g_lit(" (running)");
    }
    g_lit("\nTgid:\t");
    g_dec(rd64($t + T_PID));
    g_lit("\nPid:\t");
    g_dec(rd64($t + T_PID));
    g_lit("\nPPid:\t");
    g_dec(rd64($t + T_PPID));
    g_lit("\nUid:\t0\t0\t0\t0\nGid:\t0\t0\t0\t0\n");
    $kb = proc_user_pages($t) * 4;
    g_kb("VmSize:\t", $kb);
    g_kb("VmRSS:\t", $kb);
    g_lit("Threads:\t1\n");
}

function gen_pid_cmdline(int $t): void
{
    $a = rd64($t + T_ARGSTART);
    $e = rd64($t + T_ARGEND);
    if (rd64($t + T_STATE) == TASK_ZOMBIE || $a == 0 || $e <= $a) {
        return;
    }
    g_user(task_pml4($t), $a, $e - $a);
}

function gen_pid_environ(int $t): void
{
    $a = rd64($t + T_ARGEND);
    $e = rd64($t + T_ENVEND);
    if (rd64($t + T_STATE) == TASK_ZOMBIE || $a == 0 || $e <= $a) {
        return;
    }
    g_user(task_pml4($t), $a, $e - $a);
}

function gen_cpuinfo(): void
{
    $c = 0;
    while ($c < Smp::$n) {
        g_lit("processor\t: ");
        g_dec($c);
        g_lit("\nvendor_id\t: ");
        g_mem(Gen::$cpuid, 12);
        g_lit("\nmodel name\t: ");
        g_mem(Gen::$cpuid + 16, kstrlen(Gen::$cpuid + 16));
        g_lit("\ncpu MHz\t\t: ");
        g_dec(intdiv(Clock::$khz, 1000));
        g_lit("\nphysical id\t: 0\nsiblings\t: ");
        g_dec(Smp::$n);
        g_lit("\ncore id\t\t: ");
        g_dec($c);
        g_lit("\ncpu cores\t: ");
        g_dec(Smp::$n);
        g_lit("\napicid\t\t: ");
        g_dec(Smp::$n > 1 ? smp_apic_id($c) : 0);
        g_lit("\nflags\t\t: fpu sse sse2\n\n");
        $c++;
    }
}

// Fill the open file's snapshot. Returns -errno or 0.
function procfs_open(int $of, int $ino): int
{
    $kind = proc_kind($ino);
    if ($kind == 0) {
        return 0;
    }
    $t = Path::$ptask;
    if ($t == Sched::$cur) {
        task_save($t);
    }
    Gen::$p = Gen::$scratch;
    Gen::$n = 0;
    Gen::$cap = GEN_MAX;
    if ($kind == PROC_MEMINFO) {
        gen_meminfo();
    } else if ($kind == PROC_UPTIME) {
        gen_uptime();
    } else if ($kind == PROC_LOADAVG) {
        gen_loadavg();
    } else if ($kind == PROC_MOUNTS) {
        gen_mounts();
    } else if ($kind == PROC_POOLSIZE) {
        g_lit("256\n");                 // bits, as on Linux since 5.18
    } else if ($kind == PROC_MOUNTINFO) {
        gen_mountinfo();
    } else if ($kind == PROC_VERSION) {
        g_lit("Linux version 6.12.0-phpkernel (aphp) #1 SMP PREEMPT_DYNAMIC aPHP\n");
    } else if ($kind == PROC_STAT) {
        gen_stat();
    } else if ($kind == PROC_CPUINFO) {
        gen_cpuinfo();
    } else if ($kind == PROC_FILESYSTEMS) {
        g_lit("nodev\trootfs\nnodev\tramfs\nnodev\ttmpfs\nnodev\tdevtmpfs\nnodev\tproc\nnodev\tdevpts\n");
    } else if ($kind == PROC_PID_STAT) {
        gen_pid_stat($t);
    } else if ($kind == PROC_PID_STATUS) {
        gen_pid_status($t);
    } else if ($kind == PROC_PID_CMDLINE) {
        gen_pid_cmdline($t);
    } else if ($kind == PROC_PID_ENVIRON) {
        gen_pid_environ($t);
    } else if ($kind == PROC_PID_COMM) {
        g_mem($t + T_COMM, proc_comm_len($t));
        g_c(10);
    } else if ($kind == PROC_PID_STATM) {
        $pg = proc_user_pages($t);
        g_dec($pg);
        g_c(32);
        g_dec($pg);
        g_lit(" 0 0 0 0 0\n");
    }
    $buf = kwin_alloc();
    if ($buf == 0) {
        return -ENOMEM;
    }
    if (!kwin_grow($buf, 0, gen_cap(Gen::$n))) {
        kwin_free($buf, gen_cap(Gen::$n));
        return -ENOMEM;
    }
    kmemcpy($buf, Gen::$scratch, Gen::$n);
    wr64($of + OF_GEN, $buf);
    wr64($of + OF_GENLEN, Gen::$n);
    return 0;
}

function gen_cap(int $n): int
{
    if ($n < PAGE) {
        return PAGE;
    }
    return page_up($n);
}

function procfs_release(int $of): void
{
    $b = rd64($of + OF_GEN);
    if ($b != 0) {
        kwin_free($b, gen_cap(rd64($of + OF_GENLEN)));
    }
}

// ---- /proc/<pid> lookup and listing ------------------------------------

// Path::$out is "proc" and the next component is [$p, $p+$n): a pid?
// Returns the task, 0 if not a number, PROC_NOPID if no such process.
// (Task records live in the higher half, so they are negative ints.)
function procfs_pid_component(int $p, int $n): int
{
    if ($n == 0 || $n > 9) {
        return 0;
    }
    $v = 0;
    $i = 0;
    while ($i < $n) {
        $c = rd8($p + $i);
        if ($c < 48 || $c > 57) {
            return 0;
        }
        $v = $v * 10 + $c - 48;
        $i++;
    }
    $t = task_by_pid($v);
    if ($t == 0) {
        return PROC_NOPID;
    }
    return $t;
}

// getdents position $k (0-based) past the inode table, in /proc: fills
// $name with the pid's digits and returns the length, or 0 to skip.
function procfs_dirent(int $k, int $name): int
{
    $t = task_rec($k);
    if (rd64($t + T_STATE) == TASK_FREE) {
        return 0;
    }
    $save_p = Gen::$p;
    $save_n = Gen::$n;
    $save_c = Gen::$cap;
    Gen::$p = $name;
    Gen::$n = 0;
    Gen::$cap = 16;
    g_dec(rd64($t + T_PID));
    $n = Gen::$n;
    Gen::$p = $save_p;
    Gen::$n = $save_n;
    Gen::$cap = $save_c;
    return $n;
}
