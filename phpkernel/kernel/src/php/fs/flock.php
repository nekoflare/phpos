<?php
// flock(2): advisory whole-file locks. As on Linux, a lock belongs to the
// open file description, so dup'd and inherited descriptors share it, and
// it goes away with the description's last close. Changing the lock type
// is not atomic: the old lock is dropped first, then the new one taken.

const LOCK_SH = 1;
const LOCK_EX = 2;
const LOCK_NB = 4;
const LOCK_UN = 8;
const OF_LOCK = 56;     // 0 none, LOCK_SH or LOCK_EX

// What a lock is on: the pipe, or the inode. (Pipes are kernel addresses,
// inode keys small numbers, so they never collide.)
function flock_key(int $of): int
{
    $p = rd64($of + OF_PIPE);
    if ($p != 0) {
        return $p;
    }
    return rd64($of + OF_INO) + 1;
}

// Wait channel for a key: an address nothing else sleeps on.
function flock_chan(int $key): int
{
    if ($key < 0) {
        return $key + 1;
    }
    return ino_rec($key - 1) + 56;
}

// Would $type on $of conflict with another description's lock?
function flock_conflict(int $of, int $type): bool
{
    $key = flock_key($of);
    $k = 0;
    while ($k < NR_OFILES) {
        $o = Fd::$files + $k * OFILE_SIZE;
        if ($o != $of && rd64($o + OF_REF) != 0) {
            $held = rd64($o + OF_LOCK);
            if ($held != 0 && ($type == LOCK_EX || $held == LOCK_EX) && flock_key($o) == $key) {
                return true;
            }
        }
        $k++;
    }
    return false;
}

function flock_release(int $of): void
{
    if (rd64($of + OF_LOCK) != 0) {
        wr64($of + OF_LOCK, 0);
        wake(flock_chan(flock_key($of)));
    }
}

function sys_flock(int $fd, int $op): int
{
    $of = fd_file($fd);
    if ($of == 0 || (rd64($of + OF_FLAGS) & O_PATH) != 0) {
        return -EBADF;
    }
    $nb = ($op & LOCK_NB) != 0;
    $type = $op & ~LOCK_NB;
    if ($type == LOCK_UN) {
        flock_release($of);
        return 0;
    }
    if ($type != LOCK_SH && $type != LOCK_EX) {
        return -EINVAL;
    }
    if (rd64($of + OF_LOCK) == $type) {
        return 0;
    }
    flock_release($of);
    while (flock_conflict($of, $type)) {
        if ($nb) {
            return -EAGAIN;
        }
        if (signal_pending()) {
            return -ERESTARTSYS;
        }
        sleep_on(flock_chan(flock_key($of)), 0);
    }
    wr64($of + OF_LOCK, $type);
    return 0;
}
