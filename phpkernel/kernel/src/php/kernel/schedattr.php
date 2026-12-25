<?php
// Scheduling attributes: nice values (get/setpriority), policies and
// real-time priorities (sched_*scheduler/param/attr), and CPU affinity.
//
// There is a single round-robin run queue, so nice and policies are
// bookkeeping: validated, stored per thread, inherited across fork and
// reported back, but they don't change who runs next. Affinity is real
// (pick_next honours T_AFFINITY). Everyone is root, so lowering nice and
// choosing SCHED_FIFO/RR are allowed.

const T_POLICY = 504;     // SCHED_* (without SCHED_RESET_ON_FORK)
const T_RTPRIO = 512;     // sched_priority, 1..99 for FIFO/RR, else 0
const T_NICE = 520;       // -20..19

const SCHED_OTHER = 0;
const SCHED_FIFO = 1;
const SCHED_RR = 2;
const SCHED_BATCH = 3;
const SCHED_IDLE = 5;
const SCHED_DEADLINE = 6;
const SCHED_RESET_ON_FORK = 0x40000000;

const PRIO_PROCESS = 0;
const PRIO_PGRP = 1;
const PRIO_USER = 2;

const RR_TIMESLICE_NS = 100000000;   // what sched_rr_get_interval reports

// pid 0 = the calling thread.
function sched_target(int $pid): int
{
    if ($pid < 0) {
        return -EINVAL;
    }
    if ($pid == 0) {
        return Sched::$cur;
    }
    $t = task_by_pid($pid);
    if ($t == 0 || rd64($t + T_STATE) == TASK_ZOMBIE) {
        return -ESRCH;
    }
    return $t;
}

function sched_policy_ok(int $policy, int $prio): int
{
    if ($policy == SCHED_FIFO || $policy == SCHED_RR) {
        return ($prio >= 1 && $prio <= 99) ? 0 : -EINVAL;
    }
    if ($policy == SCHED_OTHER || $policy == SCHED_BATCH || $policy == SCHED_IDLE) {
        return $prio == 0 ? 0 : -EINVAL;
    }
    return -EINVAL;     // SCHED_DEADLINE needs admission control we don't have
}

function sched_apply(int $t, int $policy, int $prio): void
{
    wr64($t + T_POLICY, $policy);
    wr64($t + T_RTPRIO, $prio);
}

function nice_clamp(int $n): int
{
    if ($n < -20) {
        return -20;
    }
    if ($n > 19) {
        return 19;
    }
    return $n;
}

// Calls $set (or just reports) for every live thread matching which/who.
// Returns the best (lowest) nice seen, or 100 when nothing matched.
function prio_walk(int $which, int $who, bool $set, int $nice): int
{
    if ($which == PRIO_PROCESS) {
        $t = sched_target($who);
        if (is_err($t)) {
            return 100;
        }
        if ($set) {
            wr64($t + T_NICE, $nice);
        }
        return rd64($t + T_NICE);
    }
    $pg = $who == 0 ? rd64(Sched::$cur + T_PGID) : $who;
    $best = 100;
    $i = 0;
    while ($i < NR_TASKS) {
        $t = task_rec($i);
        $s = rd64($t + T_STATE);
        $i++;
        if ($s == TASK_FREE || $s == TASK_ZOMBIE) {
            continue;
        }
        // PRIO_USER: every process belongs to uid 0.
        if ($which == PRIO_PGRP && rd64($t + T_PGID) != $pg) {
            continue;
        }
        if ($which == PRIO_USER && $who != 0) {
            continue;
        }
        if ($set) {
            wr64($t + T_NICE, $nice);
        }
        $n = rd64($t + T_NICE);
        if ($n < $best) {
            $best = $n;
        }
    }
    return $best;
}

function sys_getpriority(int $which, int $who): int
{
    if ($which < PRIO_PROCESS || $which > PRIO_USER) {
        return -EINVAL;
    }
    $n = prio_walk($which, $who, false, 0);
    if ($n == 100) {
        return -ESRCH;
    }
    return 20 - $n;     // the raw syscall returns 40..1; glibc converts
}

function sys_setpriority(int $which, int $who, int $nice): int
{
    if ($which < PRIO_PROCESS || $which > PRIO_USER) {
        return -EINVAL;
    }
    if (prio_walk($which, $who, true, nice_clamp($nice)) == 100) {
        return -ESRCH;
    }
    return 0;
}

function sys_sched_setscheduler(int $pid, int $policy, int $param): int
{
    $t = sched_target($pid);
    if (is_err($t)) {
        return $t;
    }
    if (!user_ok($param, 4)) {
        return -EFAULT;
    }
    $policy &= ~SCHED_RESET_ON_FORK;
    $prio = sched_rd32s($param);
    $e = sched_policy_ok($policy, $prio);
    if ($e != 0) {
        return $e;
    }
    sched_apply($t, $policy, $prio);
    return 0;
}

function sys_sched_setparam(int $pid, int $param): int
{
    $t = sched_target($pid);
    if (is_err($t)) {
        return $t;
    }
    if (!user_ok($param, 4)) {
        return -EFAULT;
    }
    $prio = sched_rd32s($param);
    $policy = rd64($t + T_POLICY);
    $e = sched_policy_ok($policy, $prio);
    if ($e != 0) {
        return $e;
    }
    sched_apply($t, $policy, $prio);
    return 0;
}

function sys_sched_getparam(int $pid, int $param): int
{
    $t = sched_target($pid);
    if (is_err($t)) {
        return $t;
    }
    return put_user_int($param, rd64($t + T_RTPRIO));
}

function sys_sched_getscheduler(int $pid): int
{
    $t = sched_target($pid);
    if (is_err($t)) {
        return $t;
    }
    return rd64($t + T_POLICY);
}

function sys_sched_prio_max(int $policy): int
{
    if ($policy == SCHED_FIFO || $policy == SCHED_RR) {
        return 99;
    }
    if ($policy == SCHED_OTHER || $policy == SCHED_BATCH || $policy == SCHED_IDLE
        || $policy == SCHED_DEADLINE) {
        return 0;
    }
    return -EINVAL;
}

function sys_sched_prio_min(int $policy): int
{
    $m = sys_sched_prio_max($policy);
    if ($m < 0) {
        return $m;
    }
    return $m == 99 ? 1 : 0;
}

function sys_sched_rr_get_interval(int $pid, int $ts): int
{
    $t = sched_target($pid);
    if (is_err($t)) {
        return $t;
    }
    if (!user_ok($ts, 16)) {
        return -EFAULT;
    }
    $ns = rd64($t + T_POLICY) == SCHED_FIFO ? 0 : RR_TIMESLICE_NS;
    wr64($ts, intdiv($ns, 1000000000));
    wr64($ts + 8, $ns % 1000000000);
    return 0;
}

// struct sched_attr (SCHED_ATTR_SIZE_VER0 = 48 bytes): size, policy, flags,
// nice, priority, runtime, deadline, period.
function sys_sched_setattr(int $pid, int $attr, int $flags): int
{
    if ($flags != 0) {
        return -EINVAL;
    }
    $t = sched_target($pid);
    if (is_err($t)) {
        return $t;
    }
    if (!user_ok($attr, 48)) {
        return -EFAULT;
    }
    $size = rd32($attr);
    if ($size != 0 && $size < 48) {
        return -E2BIG;
    }
    $policy = rd32($attr + 4);
    $aflags = rd64($attr + 8);
    $nice = sched_rd32s($attr + 16);
    $prio = rd32($attr + 20);
    if (($aflags & ~0x7F) != 0) {
        return -EINVAL;
    }
    $keep = ($aflags & 0x08) != 0;          // SCHED_FLAG_KEEP_POLICY
    if ($keep) {
        $policy = rd64($t + T_POLICY);
    }
    if (($aflags & 0x10) == 0 || !$keep) {  // !SCHED_FLAG_KEEP_PARAMS
        $e = sched_policy_ok($policy, $prio);
        if ($e != 0) {
            return $e;
        }
        sched_apply($t, $policy, $prio);
    }
    if ($policy == SCHED_OTHER || $policy == SCHED_BATCH) {
        wr64($t + T_NICE, nice_clamp($nice));
    }
    return 0;
}

function sys_sched_getattr(int $pid, int $attr, int $size, int $flags): int
{
    if ($flags != 0 || $size < 48) {
        return -EINVAL;
    }
    $t = sched_target($pid);
    if (is_err($t)) {
        return $t;
    }
    $n = $size > 56 ? 56 : $size;
    if (!user_ok($attr, $n)) {
        return -EFAULT;
    }
    kmemset($attr, 0, $n);
    wr32($attr, $n);
    wr32($attr + 4, rd64($t + T_POLICY));
    wr32($attr + 16, rd64($t + T_NICE));
    wr32($attr + 20, rd64($t + T_RTPRIO));
    return 0;
}

// Affinity masks: bit c = CPU c (T_AFFINITY, 0 meaning every CPU). The
// kernel copies out whole longs; masks never exceed 64 CPUs here.
function task_affinity(int $t): int
{
    $m = rd64($t + T_AFFINITY);
    if ($m == 0) {
        return cpus_mask();
    }
    return $m & cpus_mask();
}

function sys_sched_getaffinity(int $pid, int $len, int $mask): int
{
    $t = sched_target($pid);
    if (is_err($t)) {
        return $t;
    }
    if ($len < 8 || ($len & 7) != 0) {
        return -EINVAL;
    }
    if (!user_ok($mask, 8)) {
        return -EFAULT;
    }
    wr64($mask, task_affinity($t));
    return 8;
}

function sys_sched_setaffinity(int $pid, int $len, int $mask): int
{
    $t = sched_target($pid);
    if (is_err($t)) {
        return $t;
    }
    if ($len <= 0) {
        return -EINVAL;
    }
    $n = $len < 8 ? $len : 8;
    if (!user_ok($mask, $n)) {
        return -EFAULT;
    }
    $m = 0;
    $k = 0;
    while ($k < $n) {
        $m |= rd8($mask + $k) << ($k * 8);
        $k++;
    }
    $m &= cpus_mask();
    if ($m == 0) {
        return -EINVAL;   // no CPU it could run on
    }
    if ($m == cpus_mask()) {
        $m = 0;
    }
    wr64($t + T_AFFINITY, $m);
    if ($t == Sched::$cur) {
        if (!task_allowed($t, Smp::$cpu)) {
            schedule();   // move now: another CPU picks us up
        }
    } else {
        task_kick($t);
    }
    return 0;
}

// getcpu(cpu, node, tcache)
function sys_getcpu(int $cpu, int $node): int
{
    if ($cpu != 0 && put_user_int($cpu, Smp::$cpu) < 0) {
        return -EFAULT;
    }
    if ($node != 0 && put_user_int($node, 0) < 0) {
        return -EFAULT;
    }
    return 0;
}

function sched_rd32s(int $a): int
{
    $v = rd32($a) & 0xFFFFFFFF;
    return $v >= 0x80000000 ? $v - 0x100000000 : $v;
}
