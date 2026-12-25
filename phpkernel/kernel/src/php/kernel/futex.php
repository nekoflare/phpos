<?php
// futex(2). A waiter sleeps on its futex word's physical address (after
// user_ok has made the page present and, if writable, private), so
// private and shared futexes work the same way.

const FUTEX_WAIT = 0;
const FUTEX_WAKE = 1;
const FUTEX_REQUEUE = 3;
const FUTEX_CMP_REQUEUE = 4;
const FUTEX_WAKE_OP = 5;
const FUTEX_WAIT_BITSET = 9;
const FUTEX_WAKE_BITSET = 10;
const FUTEX_CLOCK_REALTIME = 256;
const ETIMEDOUT = 110;

// Sleep-channel key for the futex word at $uaddr, or -errno.
function futex_key(int $uaddr): int
{
    if (($uaddr & 3) != 0) {
        return -EINVAL;
    }
    if (!user_ok($uaddr, 4)) {
        return -EFAULT;
    }
    $p = vmm_translate(Proc::$pml4, $uaddr);
    if ($p < 0) {
        return -EFAULT;
    }
    return $p;
}

function futex_wake_addr(int $uaddr, int $n): int
{
    $k = futex_key($uaddr);
    if ($k < 0) {
        return $k;
    }
    return wake_n($k, $n);
}

// Absolute timespec on $clk (realtime or monotonic) as boot ns, or -1.
function abs_timespec_boot(int $ts, bool $real): int
{
    $sec = rd64($ts);
    $nsec = rd64($ts + 8);
    if ($sec < 0 || $nsec < 0 || $nsec >= 1000000000) {
        return -1;
    }
    if ($real) {
        $sec = $sec - Clock::$epoch0;
        if ($sec < 0) {
            return 1;
        }
    }
    if ($sec > 1000000000) {
        return 0;   // too far away to matter: no timeout
    }
    $d = $sec * 1000000000 + $nsec;
    if ($d == 0) {
        $d = 1;
    }
    return $d;
}

function sys_futex(int $uaddr, int $op, int $val, int $utime, int $uaddr2, int $val3): int
{
    $cmd = $op & 0x7F;
    $val = $val & 0xFFFFFFFF;
    if ($cmd == FUTEX_WAIT || $cmd == FUTEX_WAIT_BITSET) {
        $k = futex_key($uaddr);
        if ($k < 0) {
            return $k;
        }
        $deadline = 0;
        if ($utime != 0) {
            if (!user_ok($utime, 16)) {
                return -EFAULT;
            }
            if ($cmd == FUTEX_WAIT) {
                $rel = read_timespec($utime);
                if ($rel < 0) {
                    return -EINVAL;
                }
                $deadline = time_boot_ns() + $rel;
                if ($deadline == 0) {
                    $deadline = 1;
                }
            } else {
                $deadline = abs_timespec_boot($utime, ($op & FUTEX_CLOCK_REALTIME) != 0);
                if ($deadline < 0) {
                    return -EINVAL;
                }
            }
        }
        if ((rd32($uaddr) & 0xFFFFFFFF) != $val) {
            return -EAGAIN;
        }
        $t = Sched::$cur;
        wr64($t + T_FUTEX, 0);
        sleep_on($k, $deadline);
        if (rd64($t + T_FUTEX) != 0) {
            wr64($t + T_FUTEX, 0);
            return 0;
        }
        if (signal_pending()) {
            if ($deadline != 0) {
                return -EINTR;
            }
            return -ERESTARTSYS;
        }
        if ($deadline != 0 && time_boot_ns() >= $deadline) {
            return -ETIMEDOUT;
        }
        return 0;   // spurious wakeup: allowed
    }
    if ($cmd == FUTEX_WAKE || $cmd == FUTEX_WAKE_BITSET) {
        if ($val <= 0) {
            return 0;
        }
        return futex_wake_addr($uaddr, $val);
    }
    if ($cmd == FUTEX_REQUEUE || $cmd == FUTEX_CMP_REQUEUE) {
        $k = futex_key($uaddr);
        if ($k < 0) {
            return $k;
        }
        $k2 = futex_key($uaddr2);
        if ($k2 < 0) {
            return $k2;
        }
        if ($cmd == FUTEX_CMP_REQUEUE && (rd32($uaddr) & 0xFFFFFFFF) != ($val3 & 0xFFFFFFFF)) {
            return -EAGAIN;
        }
        $woken = wake_n($k, $val);
        $limit = $utime;     // val2: how many to requeue
        $moved = 0;
        $i = 0;
        while ($i < NR_TASKS && $moved < $limit) {
            $t = task_rec($i);
            if (rd64($t + T_STATE) == TASK_SLEEPING && rd64($t + T_CHAN) == $k) {
                wr64($t + T_CHAN, $k2);
                $moved++;
            }
            $i++;
        }
        return $woken + $moved;
    }
    if ($cmd == FUTEX_WAKE_OP) {
        // *uaddr2 = op(*uaddr2, oparg); wake uaddr; wake uaddr2 if cmp.
        $k2 = futex_key($uaddr2);
        if ($k2 < 0) {
            return $k2;
        }
        $o = ($val3 >> 28) & 0xF;
        $cmp = ($val3 >> 24) & 0xF;
        $oparg = ($val3 >> 12) & 0xFFF;
        $cmparg = $val3 & 0xFFF;
        if (($o & 8) != 0) {
            $oparg = 1 << $oparg;
            $o = $o & 7;
        }
        $old = rd32($uaddr2) & 0xFFFFFFFF;
        $new = $old;
        if ($o == 0) {
            $new = $oparg;
        } else if ($o == 1) {
            $new = $old + $oparg;
        } else if ($o == 2) {
            $new = $old | $oparg;
        } else if ($o == 3) {
            $new = $old & ~$oparg;
        } else if ($o == 4) {
            $new = $old ^ $oparg;
        }
        wr32($uaddr2, $new & 0xFFFFFFFF);
        $n = futex_wake_addr($uaddr, $val);
        $hit = false;
        if ($cmp == 0) {
            $hit = $old == $cmparg;
        } else if ($cmp == 1) {
            $hit = $old != $cmparg;
        } else if ($cmp == 2) {
            $hit = $old < $cmparg;
        } else if ($cmp == 3) {
            $hit = $old <= $cmparg;
        } else if ($cmp == 4) {
            $hit = $old > $cmparg;
        } else if ($cmp == 5) {
            $hit = $old >= $cmparg;
        }
        if ($hit) {
            $n += wake_n($k2, $utime);
        }
        return $n;
    }
    return -ENOSYS;
}
