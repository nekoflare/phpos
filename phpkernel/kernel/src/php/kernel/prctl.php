<?php
// prctl(2) and close_range(2).
//
// Everyone is root with every capability, so the capability queries say
// so, and no_new_privs (which only matters for setuid exec) is recorded
// and inherited but has nothing to restrict.

const PR_SET_PDEATHSIG = 1;
const PR_GET_PDEATHSIG = 2;
const PR_GET_DUMPABLE = 3;
const PR_SET_DUMPABLE = 4;
const PR_GET_KEEPCAPS = 7;
const PR_SET_KEEPCAPS = 8;
const PR_SET_NAME = 15;
const PR_GET_NAME = 16;
const PR_CAPBSET_READ = 23;
const PR_SET_CHILD_SUBREAPER = 36;
const PR_GET_CHILD_SUBREAPER = 37;
const PR_SET_NO_NEW_PRIVS = 38;
const PR_GET_NO_NEW_PRIVS = 39;
const CAP_LAST_CAP = 40;

// T_PRFLAGS bits.
const PRF_NO_NEW_PRIVS = 1;
const PRF_SUBREAPER = 2;
const PRF_NOT_DUMPABLE = 4;
const PRF_KEEPCAPS = 8;

function prf_get(int $bit): int
{
    return (rd64(Sched::$cur + T_PRFLAGS) & $bit) != 0 ? 1 : 0;
}

function prf_set(int $bit, bool $on): void
{
    $t = Sched::$cur;
    $f = rd64($t + T_PRFLAGS) & ~$bit;
    if ($on) {
        $f |= $bit;
    }
    wr64($t + T_PRFLAGS, $f);
}

function put_user_int(int $uptr, int $v): int
{
    if (!user_ok($uptr, 4)) {
        return -EFAULT;
    }
    wr32($uptr, $v);
    return 0;
}

function sys_prctl(int $op, int $a2, int $a3, int $a4, int $a5): int
{
    $t = Sched::$cur;
    if ($op == PR_SET_PDEATHSIG) {
        if ($a2 < 0 || $a2 > 64) {
            return -EINVAL;
        }
        wr64($t + T_PDEATHSIG, $a2);
        return 0;
    }
    if ($op == PR_GET_PDEATHSIG) {
        return put_user_int($a2, rd64($t + T_PDEATHSIG));
    }
    if ($op == PR_GET_DUMPABLE) {
        return 1 - prf_get(PRF_NOT_DUMPABLE);
    }
    if ($op == PR_SET_DUMPABLE) {
        if ($a2 != 0 && $a2 != 1) {
            return -EINVAL;
        }
        prf_set(PRF_NOT_DUMPABLE, $a2 == 0);
        return 0;
    }
    if ($op == PR_GET_KEEPCAPS) {
        return prf_get(PRF_KEEPCAPS);
    }
    if ($op == PR_SET_KEEPCAPS) {
        if ($a2 != 0 && $a2 != 1) {
            return -EINVAL;
        }
        prf_set(PRF_KEEPCAPS, $a2 == 1);
        return 0;
    }
    if ($op == PR_SET_NAME) {
        // Up to 15 bytes, NUL-terminated or not.
        $n = 0;
        while ($n < 15) {
            if (!user_ok($a2 + $n, 1)) {
                return -EFAULT;
            }
            if (rd8($a2 + $n) == 0) {
                break;
            }
            $n++;
        }
        kmemset($t + T_COMM, 0, 16);
        kmemcpy($t + T_COMM, $a2, $n);
        return 0;
    }
    if ($op == PR_GET_NAME) {
        if (!user_ok($a2, 16)) {
            return -EFAULT;
        }
        kmemcpy($a2, $t + T_COMM, 16);
        wr8($a2 + 15, 0);
        return 0;
    }
    if ($op == PR_CAPBSET_READ) {
        if ($a2 < 0 || $a2 > CAP_LAST_CAP) {
            return -EINVAL;
        }
        return 1;
    }
    if ($op == PR_SET_CHILD_SUBREAPER) {
        prf_set(PRF_SUBREAPER, $a2 != 0);
        return 0;
    }
    if ($op == PR_GET_CHILD_SUBREAPER) {
        return put_user_int($a2, prf_get(PRF_SUBREAPER));
    }
    if ($op == PR_SET_NO_NEW_PRIVS) {
        if ($a2 != 1 || $a3 != 0 || $a4 != 0 || $a5 != 0) {
            return -EINVAL;
        }
        prf_set(PRF_NO_NEW_PRIVS, true);
        return 0;
    }
    if ($op == PR_GET_NO_NEW_PRIVS) {
        if ($a2 != 0 || $a3 != 0 || $a4 != 0 || $a5 != 0) {
            return -EINVAL;
        }
        return prf_get(PRF_NO_NEW_PRIVS);
    }
    return -EINVAL;
}

// fork: the child keeps no_new_privs, dumpable and keepcaps, but not the
// parent-death signal or the subreaper role.
function prctl_fork(int $c): void
{
    wr64($c + T_PDEATHSIG, 0);
    wr64($c + T_PRFLAGS, rd64($c + T_PRFLAGS) & ~PRF_SUBREAPER);
}

// Where the orphans of exiting task $t go: the nearest living ancestor
// that is a child subreaper, else init.
function reaper_for(int $t): int
{
    $ppid = rd64($t + T_PPID);
    $n = 0;
    while ($ppid > 1 && $n < NR_TASKS) {
        $a = task_by_pid($ppid);
        if ($a == 0) {
            break;
        }
        if (rd64($a + T_STATE) != TASK_ZOMBIE && (rd64($a + T_PRFLAGS) & PRF_SUBREAPER) != 0) {
            return $ppid;
        }
        $ppid = rd64($a + T_PPID);
        $n++;
    }
    return 1;
}

const CLOSE_RANGE_UNSHARE = 2;
const CLOSE_RANGE_CLOEXEC = 4;

function sys_close_range(int $first, int $last, int $flags): int
{
    $first &= 0xFFFFFFFF;
    $last &= 0xFFFFFFFF;
    if (($flags & ~(CLOSE_RANGE_UNSHARE | CLOSE_RANGE_CLOEXEC)) != 0 || $first > $last) {
        return -EINVAL;
    }
    // Descriptor tables are never shared (no CLONE_FILES), so UNSHARE
    // has nothing to do.
    if ($last >= NR_FDS) {
        $last = NR_FDS - 1;
    }
    $fd = $first;
    while ($fd <= $last) {
        if (fd_valid($fd)) {
            if (($flags & CLOSE_RANGE_CLOEXEC) != 0) {
                wr64(fd_rec($fd) + 8, 1);
            } else {
                fd_close($fd);
            }
        }
        $fd++;
    }
    return 0;
}
