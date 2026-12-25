<?php
// epoll(7), level-triggered (EPOLLET is treated as level-triggered:
// correct for programs that drain their fds, which edge-triggered users
// must do anyway). An epoll object is one page: 0 count, entries of
// 32 bytes from EP_ENT: fd, open file, events, data. Entries are keyed by
// (fd, open file) like Linux, and vanish when the open file is released.
// Every epoll object is in Ep::$list so releases can find them.

const EP_ENT = 64;
const EP_MAX = 126;
const EPOLL_CTL_ADD = 1;
const EPOLL_CTL_DEL = 2;
const EPOLL_CTL_MOD = 3;
const EPOLLONESHOT = 0x40000000;
const ELOOP_ = 40;

final class Ep
{
    public static int $list = 0;
    public static int $n = 0;
    public static int $depth = 0;
}

function epoll_init(): void
{
    Ep::$list = kpage_alloc(1);
}

function sys_epoll_create1(int $flags): int
{
    if (($flags & ~O_CLOEXEC) != 0) {
        return -EINVAL;
    }
    if (Ep::$n >= 512) {
        return -EMFILE;
    }
    $o = obj_alloc();
    if ($o == 0) {
        return -ENOMEM;
    }
    $fd = kobj_install(K_EPOLL, $o, Kobj::$anon_ino, 0, ($flags & O_CLOEXEC) != 0);
    if ($fd < 0) {
        obj_free($o);
        return $fd;
    }
    wr64(Ep::$list + Ep::$n * 8, $o);
    Ep::$n = Ep::$n + 1;
    return $fd;
}

function epoll_release(int $o): void
{
    $i = 0;
    while ($i < Ep::$n) {
        if (rd64(Ep::$list + $i * 8) == $o) {
            Ep::$n = Ep::$n - 1;
            wr64(Ep::$list + $i * 8, rd64(Ep::$list + Ep::$n * 8));
            break;
        }
        $i++;
    }
    obj_free($o);
}

function ep_ent(int $o, int $i): int
{
    return $o + EP_ENT + $i * 32;
}

function ep_remove_at(int $o, int $i): void
{
    $n = rd64($o) - 1;
    if ($i != $n) {
        kmemcpy(ep_ent($o, $i), ep_ent($o, $n), 32);
    }
    kmemset(ep_ent($o, $n), 0, 32);
    wr64($o, $n);
}

// An open file is going away: drop it from every epoll set.
function epoll_forget(int $of): void
{
    $k = 0;
    while ($k < Ep::$n) {
        $o = rd64(Ep::$list + $k * 8);
        $i = 0;
        while ($i < rd64($o)) {
            if (rd64(ep_ent($o, $i) + 8) == $of) {
                ep_remove_at($o, $i);
            } else {
                $i++;
            }
        }
        $k++;
    }
}

function ep_find(int $o, int $fd, int $of): int
{
    $i = 0;
    while ($i < rd64($o)) {
        $e = ep_ent($o, $i);
        if (rd64($e) == $fd && rd64($e + 8) == $of) {
            return $i;
        }
        $i++;
    }
    return -1;
}

function sys_epoll_ctl(int $epfd, int $op, int $fd, int $uev): int
{
    $o = kobj_of($epfd, K_EPOLL);
    if ($o == 0) {
        return fd_valid($epfd) ? -EINVAL : -EBADF;
    }
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    if ($fd == $epfd) {
        return -EINVAL;
    }
    $ino = rd64($of + OF_INO);
    if (rd64($of + OF_KIND) == 0 && rd64($of + OF_PIPE) == 0 && (ino_is($ino, S_IFREG) || ino_is($ino, S_IFDIR))) {
        return -EPERM;
    }
    $ev = 0;
    $data = 0;
    if ($op != EPOLL_CTL_DEL) {
        if (!user_ok($uev, 12)) {
            return -EFAULT;
        }
        $ev = rd32($uev) & 0xFFFFFFFF;
        $data = rd64($uev + 4);
    }
    $i = ep_find($o, $fd, $of);
    if ($op == EPOLL_CTL_ADD) {
        if ($i >= 0) {
            return -EEXIST;
        }
        if (rd64($o) >= EP_MAX) {
            return -ENOSPC;
        }
        $e = ep_ent($o, rd64($o));
        wr64($e, $fd);
        wr64($e + 8, $of);
        wr64($e + 16, $ev);
        wr64($e + 24, $data);
        wr64($o, rd64($o) + 1);
        wake(CHAN_POLL);
        return 0;
    }
    if ($i < 0) {
        return -ENOENT;
    }
    if ($op == EPOLL_CTL_DEL) {
        ep_remove_at($o, $i);
        return 0;
    }
    if ($op == EPOLL_CTL_MOD) {
        $e = ep_ent($o, $i);
        wr64($e + 16, $ev);
        wr64($e + 24, $data);
        wake(CHAN_POLL);
        return 0;
    }
    return -EINVAL;
}

// Ready events of entry $e (0 if none or disabled).
function ep_ready(int $e): int
{
    $want = rd64($e + 16);
    if (($want & 0xFFFF) == 0) {
        return 0;             // disabled by EPOLLONESHOT
    }
    return of_poll(rd64($e + 8)) & ($want | POLLERR | POLLHUP) & 0xFFFF;
}

function epoll_poll(int $o): int
{
    if (Ep::$depth >= 4) {
        return 0;
    }
    Ep::$depth = Ep::$depth + 1;
    $r = 0;
    $i = 0;
    while ($i < rd64($o)) {
        if (ep_ready(ep_ent($o, $i)) != 0) {
            $r = POLLIN | POLLRDNORM;
            break;
        }
        $i++;
    }
    Ep::$depth = Ep::$depth - 1;
    return $r;
}

// Collect up to $max ready events into user $uevs; returns the count.
function ep_collect(int $o, int $uevs, int $max): int
{
    $got = 0;
    $n = rd64($o);
    $i = 0;
    while ($i < $n && $got < $max) {
        $e = ep_ent($o, $i);
        Ep::$depth = 1;
        $r = ep_ready($e);
        Ep::$depth = 0;
        if ($r != 0) {
            $u = $uevs + $got * 12;
            wr32($u, $r);
            wr64($u + 4, rd64($e + 24));
            $got++;
            if ((rd64($e + 16) & EPOLLONESHOT) != 0) {
                wr64($e + 16, rd64($e + 16) & ~0xFFFF);
            }
        }
        $i++;
    }
    // Rotate so a busy fd at the front can't starve the others.
    if ($got > 0 && $n > 1) {
        kmemcpy(Sig::$tmp, ep_ent($o, 0), 32);
        kmemmove(ep_ent($o, 0), ep_ent($o, 1), ($n - 1) * 32);
        kmemcpy(ep_ent($o, $n - 1), Sig::$tmp, 32);
    }
    return $got;
}

function do_epoll_wait(int $epfd, int $uevs, int $max, int $timeout_ns): int
{
    $o = kobj_of($epfd, K_EPOLL);
    if ($o == 0) {
        return fd_valid($epfd) ? -EINVAL : -EBADF;
    }
    if ($max <= 0 || $max > 65536) {
        return -EINVAL;
    }
    if (!user_ok($uevs, $max * 12)) {
        return -EFAULT;
    }
    $deadline = 0;
    if ($timeout_ns > 0) {
        $deadline = time_boot_ns() + $timeout_ns;
    }
    while (true) {
        tty_rx_poll();
        $got = ep_collect($o, $uevs, $max);
        if ($got > 0 || $timeout_ns == 0) {
            return $got;
        }
        if ($deadline != 0 && time_boot_ns() >= $deadline) {
            return 0;
        }
        if (signal_pending()) {
            return -EINTR;
        }
        fbcon_cursor_show();
        sleep_on(CHAN_POLL, $deadline);
    }
    return 0;
}

function sys_epoll_pwait(int $epfd, int $uevs, int $max, int $timeout_ms, int $sigmask, int $size): int
{
    $t = -1;
    if ($timeout_ms >= 0) {
        $t = $timeout_ms * 1000000;
    }
    return epoll_wait_masked($epfd, $uevs, $max, $t, $sigmask, $size);
}

function sys_epoll_pwait2(int $epfd, int $uevs, int $max, int $uts, int $sigmask, int $size): int
{
    $t = -1;
    if ($uts != 0) {
        if (!user_ok($uts, 16)) {
            return -EFAULT;
        }
        $t = read_timespec($uts);
        if ($t < 0) {
            return -EINVAL;
        }
    }
    return epoll_wait_masked($epfd, $uevs, $max, $t, $sigmask, $size);
}

function epoll_wait_masked(int $epfd, int $uevs, int $max, int $t, int $sigmask, int $size): int
{
    if ($sigmask != 0) {
        if ($size != 8) {
            return -EINVAL;
        }
        $r = sigmask_swap($sigmask);
        if ($r < 0) {
            return $r;
        }
    }
    $r = do_epoll_wait($epfd, $uevs, $max, $t);
    $c = Sched::$cur;
    if ($sigmask != 0 && $r != -EINTR && rd64($c + T_HAVESAVED) != 0) {
        kmemcpy($c + T_MASK, $c + T_SAVEDMASK, 8);
        wr64($c + T_HAVESAVED, 0);
    }
    return $r;
}
