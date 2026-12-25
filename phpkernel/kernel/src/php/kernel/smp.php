<?php
// Multiprocessing, PHP side (see src/c/smp.c for the lock and the APIC).
//
// Only the CPU holding the big kernel lock runs PHP. The statics that
// describe "the running task" (Sched::$cur, Proc::*, Fd::$tab) belong to
// that CPU: kexit_php() writes them back to the task record when the lock
// is dropped, and kenter_php() reloads them from the new holder's current
// task when another CPU had it in between.
//
// Every CPU has an idle task (a record outside the task table, so it never
// shows up in ps or wait4). schedule() switches to it when nothing else is
// runnable; it halts with the lock dropped until an interrupt or an IPI.

const VEC_TIMER = 0xEF;
const VEC_RESCHED = 0xF0;

// Per-CPU tick counters (Smp::$stat + cpu * 32).
const CS_USER = 0;
const CS_SYS = 8;
const CS_IDLE = 16;

final class Smp
{
    public static int $n = 1;         // CPUs online (or coming up)
    public static int $cpu = 0;       // the CPU holding the lock
    public static int $last = 0;      // whose state the statics hold
    public static int $idle = 0;      // idle task records, one page per CPU
    public static int $stat = 0;      // per-CPU tick counters
    public static int $kicks = 0;     // tasks made runnable: idle CPUs to wake
}

function idle_task(int $c): int
{
    return Smp::$idle + $c * PAGE;
}

function is_idle_task(int $t): bool
{
    return $t >= Smp::$idle && $t < Smp::$idle + Smp::$n * PAGE;
}

// An idle record: kernel stack, FPU area and path buffers like a task, no
// address space, and a stack that "returns" into the idle loop the first
// time it is switched to.
function idle_create(int $c): int
{
    $t = idle_task($c);
    $ks = kpage_alloc(KSTACK_PAGES);
    $exe = kpage_alloc(1);
    $cwd = kpage_alloc(1);
    $fpu = kpage_alloc(1);
    if ($ks == 0 || $exe == 0 || $cwd == 0 || $fpu == 0) {
        kpanic("out of memory creating idle tasks");
    }
    wr64($t + T_KSTACK, $ks);
    wr64($t + T_EXEBUF, $exe);
    wr64($t + T_CWDBUF, $cwd);
    wr64($t + T_FPU, $fpu);
    wr64($t + T_STATE, TASK_RUNNING);
    wr64($t + T_ONCPU, $c + 1);
    kmemcpy($t + T_COMM, cstr_ptr("swapper"), 8);
    $top = kstack_top($t);
    wr64($top - 8, 0);
    wr64($top - 16, idle_entry_addr());
    kmemset($top - 64, 0, 48);
    wr64($t + T_RSP, $top - 64);
    return $t;
}

// Boot CPU, before init exists: count CPUs, make the idle tasks, and send
// the other CPUs off to their idle loops (they spin on the lock until init
// first leaves the kernel).
function smp_init(): void
{
    Smp::$n = smp_prepare(Vmm::$kernel_pml4, Clock::$hz);
    Smp::$idle = kpage_alloc(Smp::$n);
    Smp::$stat = kpage_alloc(1);
    if (Smp::$idle == 0 || Smp::$stat == 0) {
        kpanic("out of memory creating idle tasks");
    }
    $c = 0;
    while ($c < Smp::$n) {
        idle_create($c);
        $c++;
    }
    sysfs_cpus();
    klog("smp: ");
    kput_dec(Smp::$n);
    if (Smp::$n == 1) {
        kputs(" CPU (no x2APIC/rdtscp or a single processor)\n");
        return;
    }
    kputs(" CPUs, x2APIC\n");
    $c = 1;
    while ($c < Smp::$n) {
        smp_start_ap($c, kstack_top(idle_task($c)));
        $c++;
    }
}

// The lock changed hands to CPU $cpu.
#[Export] function kenter_php(): void
{
    $cpu = cpu_id();
    Smp::$cpu = $cpu;
    if (Smp::$last != $cpu) {
        $t = smp_cur($cpu);
        Sched::$cur = $t;
        if ($t != 0) {
            task_load_globals($t);
        }
        Smp::$last = $cpu;
    }
}

// CPU $cpu is about to drop the lock.
#[Export] function kexit_php(): void
{
    $cpu = cpu_id();
    $t = Sched::$cur;
    if ($t != 0) {
        task_save($t);
    }
    smp_set_cur($cpu, $t);
    Smp::$last = $cpu;
    if (Smp::$kicks > 0) {
        smp_kick_idle(Smp::$kicks);
        Smp::$kicks = 0;
    }
}

// An application processor, holding the lock, on its idle task's stack.
#[Export] function ap_main_php(): void
{
    $cpu = cpu_id();
    gdt_init();
    fpu_init();
    syscall_init();
    $t = idle_task($cpu);
    Sched::$cur = $t;
    task_load($t);
    smp_ap_lapic();
    smp_set_online($cpu);
    idle_main_php();
}

// The idle task's body: look for work, else halt with the lock dropped.
#[Export] function idle_main_php(): void
{
    while (true) {
        schedule();
    }
}

function idle_wait(): void
{
    kexit_php();
    smp_idle_halt(Smp::$cpu);
    kenter_php();
}

// A task became runnable: idle CPUs should look for it.
function task_wakeup(int $t): void
{
    if (rd64($t + T_STATE) != TASK_RUNNING) {
        wr64($t + T_STATE, TASK_RUNNING);
        Smp::$kicks = Smp::$kicks + 1;
    }
}

// Make $t notice a pending signal soon if it runs on another CPU.
function task_kick(int $t): void
{
    $on = rd64($t + T_ONCPU);
    if ($on != 0 && $on - 1 != Smp::$cpu) {
        smp_kick_cpu($on - 1);
    }
}

// Tick accounting for CPU $c.
function cpu_tick(int $c, bool $user): void
{
    $t = Sched::$cur;
    $s = Smp::$stat + $c * 32;
    if ($t == 0 || is_idle_task($t)) {
        wr64($s + CS_IDLE, rd64($s + CS_IDLE) + 1);
        Sched::$idle_ticks = Sched::$idle_ticks + 1;
    } else if ($user) {
        wr64($s + CS_USER, rd64($s + CS_USER) + 1);
        wr64($t + T_UTICKS, rd64($t + T_UTICKS) + 1);
    } else {
        wr64($s + CS_SYS, rd64($s + CS_SYS) + 1);
        wr64($t + T_STICKS, rd64($t + T_STICKS) + 1);
    }
}

// The per-CPU LAPIC timer of an application processor (100 Hz).
function ap_tick(bool $user): void
{
    cpu_tick(Smp::$cpu, $user);
    if ($user) {
        schedule();      // preempt: round robin, one tick per slice
    }
}

// Mask of the CPUs that exist (sched_getaffinity, /sys).
function cpus_mask(): int
{
    return (1 << Smp::$n) - 1;
}

// Can $t run on CPU $c?
function task_allowed(int $t, int $c): bool
{
    $m = rd64($t + T_AFFINITY);
    return $m == 0 || ($m & (1 << $c)) != 0;
}

// ---- /sys/devices/system/cpu ---------------------------------------------

final class SysCpu
{
    public static int $buf = 0;      // names and file contents
    public static int $used = 0;
}

function syscpu_put(int $src, int $n): int
{
    $d = SysCpu::$buf + SysCpu::$used;
    kmemcpy($d, $src, $n);
    SysCpu::$used = SysCpu::$used + $n;
    return $d;
}

function syscpu_put_lit(string $s): int
{
    $p = cstr_ptr($s);
    return syscpu_put($p, kstrlen($p));
}

function syscpu_put_dec(int $v): void
{
    if ($v >= 10) {
        syscpu_put_dec(intdiv($v, 10));
    }
    wr8(SysCpu::$buf + SysCpu::$used, 48 + $v % 10);
    SysCpu::$used = SysCpu::$used + 1;
}

// A node under sys/devices/system/cpu/, named prefix + optional number +
// optional suffix; regular files get $data/$size as contents.
function syscpu_node(string $leaf, int $num, string $tail, int $mode, int $data, int $size): void
{
    $name = syscpu_put_lit("sys/devices/system/cpu/");
    syscpu_put_lit($leaf);
    if ($num >= 0) {
        syscpu_put_dec($num);
    }
    syscpu_put_lit($tail);
    $n = SysCpu::$buf + SysCpu::$used - $name;
    if (ramfs_find($name, $n) < 0) {
        ino_add($name, $n, $mode, $data, $size, Clock::$epoch0, 0);
    }
}

// "0\n" or "0-N\n"
function syscpu_range(): int
{
    $d = SysCpu::$buf + SysCpu::$used;
    syscpu_put_lit("0");
    if (Smp::$n > 1) {
        syscpu_put_lit("-");
        syscpu_put_dec(Smp::$n - 1);
    }
    syscpu_put_lit("\n");
    return $d;
}

// What glibc (get_nprocs*), Mesa and friends read to count CPUs.
function sysfs_cpus(): void
{
    SysCpu::$buf = kpage_alloc(2);
    if (SysCpu::$buf == 0) {
        return;
    }
    ramfs_ensure("sys/devices", S_IFDIR | 0x1ED, 0);
    ramfs_ensure("sys/devices/system", S_IFDIR | 0x1ED, 0);
    ramfs_ensure("sys/devices/system/cpu", S_IFDIR | 0x1ED, 0);
    $r = syscpu_range();
    $n = SysCpu::$buf + SysCpu::$used - $r;
    syscpu_node("online", -1, "", S_IFREG | 0x124, $r, $n);
    syscpu_node("possible", -1, "", S_IFREG | 0x124, $r, $n);
    syscpu_node("present", -1, "", S_IFREG | 0x124, $r, $n);
    $one = syscpu_put_lit("1\n");
    $c = 0;
    while ($c < Smp::$n) {
        syscpu_node("cpu", $c, "", S_IFDIR | 0x1ED, 0, 0);
        syscpu_node("cpu", $c, "/online", S_IFREG | 0x1A4, $one, 2);
        $c++;
    }
}
