<?php
// Kernel objects behind file descriptors that are not plain files:
// eventfd, timerfd, signalfd, epoll, sockets, DRM and evdev files.
// An open file description of such an object has OF_KIND set and OF_OBJ
// pointing at the object; read/write/poll/ioctl/close dispatch on the kind.
// Readiness changes wake CHAN_POLL, which every blocking wait here (and
// poll/select/epoll) sleeps on.

const OF_KIND = 64;
const OF_OBJ = 72;

const K_EVENTFD = 1;
const K_TIMERFD = 2;
const K_SIGNALFD = 3;
const K_EPOLL = 4;
const K_SOCK = 5;
const K_NETLINK = 6;
const K_DRM = 7;
const K_DMABUF = 8;
const K_EVDEV = 9;
const K_PTM = 10;      // pty master
const K_PTS = 11;      // pty slave

const S_IFSOCK = 0xC000;
const POLLRDHUP = 0x2000;
const ETIMEDOUT_ = 110;

final class Kobj
{
    public static int $anon_ino = -1;   // "anon_inode:[...]" for fstat
    public static int $sock_ino = -1;   // "socket:[...]"
    public static int $timers = 0;      // armed timerfd objects (page of pointers)
    public static int $ntimers = 0;
}

function kobj_init(): void
{
    Kobj::$anon_ino = ino_add(ramfs_name_store("/anon_inode:"), 12, 0x180, 0, 0, Clock::$epoch0, 0);
    Kobj::$sock_ino = ino_add(ramfs_name_store("/socket:"), 8, S_IFSOCK | 0x1FF, 0, 0, Clock::$epoch0, 0);
    Kobj::$timers = kpage_alloc(1);
    epoll_init();
    sock_init();
    drm_init();
    evdev_init();
}

// A zeroed page for an object, or 0.
function obj_alloc(): int
{
    $p = pmm_alloc();
    if ($p == 0) {
        return 0;
    }
    $v = phys_to_virt($p);
    kmemset($v, 0, PAGE);
    return $v;
}

function obj_free(int $v): void
{
    pmm_free($v - Pmm::$hhdm);
}

// New open file for object $obj of $kind; returns an fd or -errno (the
// object is not freed on failure: the caller does that).
function kobj_install(int $kind, int $obj, int $ino, int $flags, bool $cloexec): int
{
    $of = of_alloc($ino, ($flags & ~O_ACCMODE) | O_RDWR, 0);
    if ($of == 0) {
        return -ENFILE;
    }
    wr64($of + OF_KIND, $kind);
    wr64($of + OF_OBJ, $obj);
    $fd = fd_install_file($of, $cloexec, 0);
    if ($fd < 0) {
        // Detach so of_put doesn't release the object the caller frees.
        wr64($of + OF_KIND, 0);
        wr64($of + OF_OBJ, 0);
        of_put($of);
    }
    return $fd;
}

// The object behind $fd if it is of $kind, else 0.
function kobj_of(int $fd, int $kind): int
{
    $of = fd_file($fd);
    if ($of == 0 || rd64($of + OF_KIND) != $kind) {
        return 0;
    }
    return rd64($of + OF_OBJ);
}

function of_nonblock(int $of): bool
{
    return (rd64($of + OF_FLAGS) & O_NONBLOCK) != 0;
}

// One step of a blocking wait: 0 to re-check, or -EAGAIN / -ERESTARTSYS.
function kwait(bool $nonblock): int
{
    if ($nonblock) {
        return -EAGAIN;
    }
    if (signal_pending()) {
        return -ERESTARTSYS;
    }
    sleep_on(CHAN_POLL, 0);
    return 0;
}

function kobj_release(int $of): void
{
    $k = rd64($of + OF_KIND);
    $o = rd64($of + OF_OBJ);
    if ($k == K_EVENTFD || $k == K_SIGNALFD) {
        obj_free($o);
    } else if ($k == K_TIMERFD) {
        timer_unlist($o);
        obj_free($o);
    } else if ($k == K_EPOLL) {
        epoll_release($o);
    } else if ($k == K_SOCK) {
        sock_close($o);
    } else if ($k == K_NETLINK) {
        obj_free($o);
    } else if ($k == K_DRM) {
        drm_release($o);
    } else if ($k == K_DMABUF) {
        bo_put($o);
    } else if ($k == K_EVDEV) {
        evdev_release($o);
    } else if ($k == K_PTM) {
        ptm_release($o);
    } else if ($k == K_PTS) {
        pts_release($o);
    }
    wake(CHAN_POLL);
}

function kobj_read(int $of, int $buf, int $n): int
{
    $k = rd64($of + OF_KIND);
    $o = rd64($of + OF_OBJ);
    if ($k == K_EVENTFD) {
        return eventfd_read($of, $o, $buf, $n);
    }
    if ($k == K_TIMERFD) {
        return timerfd_read($of, $o, $buf, $n);
    }
    if ($k == K_SIGNALFD) {
        return signalfd_read($of, $o, $buf, $n);
    }
    if ($k == K_SOCK) {
        return sock_read($o, $buf, $n, of_nonblock($of), 0, 0, 0);
    }
    if ($k == K_NETLINK) {
        return netlink_read($of, $o, $buf, $n);
    }
    if ($k == K_DRM) {
        return drm_read($of, $o, $buf, $n);
    }
    if ($k == K_EVDEV) {
        return evdev_read($of, $o, $buf, $n);
    }
    if ($k == K_PTM) {
        return ptm_read($of, $o, $buf, $n);
    }
    if ($k == K_PTS) {
        return tty_read($o, $buf, $n, rd64($of + OF_FLAGS));
    }
    return -EINVAL;
}

function kobj_write(int $of, int $buf, int $n): int
{
    $k = rd64($of + OF_KIND);
    $o = rd64($of + OF_OBJ);
    if ($k == K_EVENTFD) {
        return eventfd_write($of, $o, $buf, $n);
    }
    if ($k == K_SOCK) {
        return sock_write($o, $buf, $n, of_nonblock($of), 0, 0, 0);
    }
    if ($k == K_NETLINK) {
        return $n;
    }
    if ($k == K_EVDEV) {
        return evdev_write($o, $buf, $n);
    }
    if ($k == K_PTM) {
        return ptm_write($of, $o, $buf, $n);
    }
    if ($k == K_PTS) {
        return tty_write($o, $buf, $n, of_nonblock($of));
    }
    return -EINVAL;
}

function kobj_poll(int $of): int
{
    $k = rd64($of + OF_KIND);
    $o = rd64($of + OF_OBJ);
    if ($k == K_EVENTFD) {
        $r = 0;
        if (rd64($o) > 0) {
            $r |= POLLIN | POLLRDNORM;
        }
        if (rd64($o) < 0x0FFFFFFFFFFFFFFF) {
            $r |= POLLOUT | POLLWRNORM;
        }
        return $r;
    }
    if ($k == K_TIMERFD) {
        timer_update($o, time_boot_ns());
        if (rd64($o + TFD_TICKS) > 0) {
            return POLLIN | POLLRDNORM;
        }
        return 0;
    }
    if ($k == K_SIGNALFD) {
        if (signalfd_next($o) != 0) {
            return POLLIN | POLLRDNORM;
        }
        return 0;
    }
    if ($k == K_EPOLL) {
        return epoll_poll($o);
    }
    if ($k == K_SOCK) {
        return sock_poll($o);
    }
    if ($k == K_NETLINK) {
        return POLLOUT | POLLWRNORM;
    }
    if ($k == K_DRM) {
        return drm_poll($o);
    }
    if ($k == K_EVDEV) {
        return evdev_poll($o);
    }
    if ($k == K_PTM) {
        return ptm_poll($o);
    }
    if ($k == K_PTS) {
        return pts_poll($o);
    }
    return POLLIN | POLLOUT;
}

function kobj_ioctl(int $of, int $req, int $arg): int
{
    $k = rd64($of + OF_KIND);
    $o = rd64($of + OF_OBJ);
    if ($k == K_DRM) {
        return drm_ioctl($of, $o, $req, $arg);
    }
    if ($k == K_EVDEV) {
        return evdev_ioctl($o, $req, $arg);
    }
    if ($k == K_PTM || $k == K_PTS) {
        return tty_ioctl($o, $req, $arg, $k == K_PTM);
    }
    if ($k == K_SOCK && $req == 0x541B) {        // FIONREAD
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr32($arg, sock_avail($o));
        return 0;
    }
    return -ENOTTY;
}

// ---- eventfd ---------------------------------------------------------------
// Object: 0 counter, 8 flags.

const EFD_SEMAPHORE = 1;

function sys_eventfd2(int $initval, int $flags): int
{
    if (($flags & ~(EFD_SEMAPHORE | O_NONBLOCK | O_CLOEXEC)) != 0) {
        return -EINVAL;
    }
    $o = obj_alloc();
    if ($o == 0) {
        return -ENOMEM;
    }
    wr64($o, $initval & 0xFFFFFFFF);
    wr64($o + 8, $flags & EFD_SEMAPHORE);
    $fd = kobj_install(K_EVENTFD, $o, Kobj::$anon_ino, $flags & O_NONBLOCK, ($flags & O_CLOEXEC) != 0);
    if ($fd < 0) {
        obj_free($o);
    }
    return $fd;
}

function eventfd_read(int $of, int $o, int $buf, int $n): int
{
    if ($n < 8) {
        return -EINVAL;
    }
    while (rd64($o) == 0) {
        $r = kwait(of_nonblock($of));
        if ($r < 0) {
            return $r;
        }
    }
    $v = rd64($o);
    if ((rd64($o + 8) & EFD_SEMAPHORE) != 0) {
        wr64($buf, 1);
        wr64($o, $v - 1);
    } else {
        wr64($buf, $v);
        wr64($o, 0);
    }
    wake(CHAN_POLL);
    return 8;
}

function eventfd_write(int $of, int $o, int $buf, int $n): int
{
    if ($n < 8) {
        return -EINVAL;
    }
    $v = rd64($buf);
    if ($v < 0 || $v >= 0x0FFFFFFFFFFFFFFF) {
        return -EINVAL;
    }
    while (rd64($o) + $v >= 0x0FFFFFFFFFFFFFFF) {
        $r = kwait(of_nonblock($of));
        if ($r < 0) {
            return $r;
        }
    }
    wr64($o, rd64($o) + $v);
    wake(CHAN_POLL);
    return 8;
}

// ---- timerfd ---------------------------------------------------------------

const TFD_CLOCK = 0;
const TFD_EXPIRY = 8;      // boot ns of the next expiry, 0 = disarmed
const TFD_INTERVAL = 16;
const TFD_TICKS = 24;
const TFD_LISTED = 32;
const TFD_TIMER_ABSTIME = 1;

function sys_timerfd_create(int $clk, int $flags): int
{
    if ($clk != 0 && $clk != 1 && $clk != 7 && $clk != 8 && $clk != 9) {
        return -EINVAL;
    }
    if (($flags & ~(O_NONBLOCK | O_CLOEXEC)) != 0) {
        return -EINVAL;
    }
    $o = obj_alloc();
    if ($o == 0) {
        return -ENOMEM;
    }
    wr64($o + TFD_CLOCK, $clk);
    $fd = kobj_install(K_TIMERFD, $o, Kobj::$anon_ino, $flags & O_NONBLOCK, ($flags & O_CLOEXEC) != 0);
    if ($fd < 0) {
        obj_free($o);
    }
    return $fd;
}

function timer_list(int $o): void
{
    if (rd64($o + TFD_LISTED) != 0) {
        return;
    }
    if (Kobj::$ntimers >= 512) {
        return;      // still correct, just checked lazily on read/poll
    }
    wr64(Kobj::$timers + Kobj::$ntimers * 8, $o);
    Kobj::$ntimers = Kobj::$ntimers + 1;
    wr64($o + TFD_LISTED, 1);
}

function timer_unlist(int $o): void
{
    if (rd64($o + TFD_LISTED) == 0) {
        return;
    }
    $i = 0;
    while ($i < Kobj::$ntimers) {
        if (rd64(Kobj::$timers + $i * 8) == $o) {
            Kobj::$ntimers = Kobj::$ntimers - 1;
            wr64(Kobj::$timers + $i * 8, rd64(Kobj::$timers + Kobj::$ntimers * 8));
            break;
        }
        $i++;
    }
    wr64($o + TFD_LISTED, 0);
}

// Account expirations up to $now; true if any happened.
function timer_update(int $o, int $now): bool
{
    $e = rd64($o + TFD_EXPIRY);
    if ($e == 0 || $now < $e) {
        return false;
    }
    $iv = rd64($o + TFD_INTERVAL);
    if ($iv > 0) {
        $k = intdiv($now - $e, $iv) + 1;
        wr64($o + TFD_TICKS, rd64($o + TFD_TICKS) + $k);
        wr64($o + TFD_EXPIRY, $e + $k * $iv);
    } else {
        wr64($o + TFD_TICKS, rd64($o + TFD_TICKS) + 1);
        wr64($o + TFD_EXPIRY, 0);
    }
    return true;
}

// From the timer tick.
function kobj_timers(int $now): void
{
    $hit = false;
    $i = 0;
    while ($i < Kobj::$ntimers) {
        if (timer_update(rd64(Kobj::$timers + $i * 8), $now)) {
            $hit = true;
        }
        $i++;
    }
    if (drm_tick($now)) {
        $hit = true;
    }
    if ($hit) {
        wake(CHAN_POLL);
    }
}

function timerfd_read(int $of, int $o, int $buf, int $n): int
{
    if ($n < 8) {
        return -EINVAL;
    }
    while (true) {
        timer_update($o, time_boot_ns());
        if (rd64($o + TFD_TICKS) > 0) {
            break;
        }
        $r = kwait(of_nonblock($of));
        if ($r < 0) {
            return $r;
        }
    }
    wr64($buf, rd64($o + TFD_TICKS));
    wr64($o + TFD_TICKS, 0);
    return 8;
}

function write_ns_timespec(int $p, int $ns): void
{
    if ($ns < 0) {
        $ns = 0;
    }
    wr64($p, intdiv($ns, 1000000000));
    wr64($p + 8, $ns % 1000000000);
}

function timerfd_cur(int $o, int $uold): void
{
    $now = time_boot_ns();
    timer_update($o, $now);
    write_ns_timespec($uold, rd64($o + TFD_INTERVAL));
    $e = rd64($o + TFD_EXPIRY);
    if ($e == 0) {
        write_ns_timespec($uold + 16, 0);
    } else {
        $left = $e - $now;
        if ($left < 1) {
            $left = 1;
        }
        write_ns_timespec($uold + 16, $left);
    }
}

function sys_timerfd_settime(int $fd, int $flags, int $unew, int $uold): int
{
    $o = kobj_of($fd, K_TIMERFD);
    if ($o == 0) {
        return fd_valid($fd) ? -EINVAL : -EBADF;
    }
    if (!user_ok($unew, 32)) {
        return -EFAULT;
    }
    if ($uold != 0) {
        if (!user_ok($uold, 32)) {
            return -EFAULT;
        }
        timerfd_cur($o, $uold);
    }
    $iv = read_timespec($unew);
    $val = read_timespec($unew + 16);
    if ($iv < 0 || $val < 0) {
        return -EINVAL;
    }
    wr64($o + TFD_TICKS, 0);
    wr64($o + TFD_INTERVAL, $iv);
    if ($val == 0) {
        wr64($o + TFD_EXPIRY, 0);
        timer_unlist($o);
        return 0;
    }
    $now = time_boot_ns();
    $e = 0;
    if (($flags & TFD_TIMER_ABSTIME) != 0) {
        if (clock_is_real(rd64($o + TFD_CLOCK))) {
            $sec = rd64($unew + 16) - Clock::$epoch0;
            $e = $sec * 1000000000 + rd64($unew + 24);
        } else {
            $e = $val;
        }
        if ($e < 1) {
            $e = 1;
        }
    } else {
        $e = $now + $val;
    }
    wr64($o + TFD_EXPIRY, $e);
    timer_list($o);
    if ($e <= $now) {
        timer_update($o, $now);
        wake(CHAN_POLL);
    }
    return 0;
}

function sys_timerfd_gettime(int $fd, int $ucur): int
{
    $o = kobj_of($fd, K_TIMERFD);
    if ($o == 0) {
        return fd_valid($fd) ? -EINVAL : -EBADF;
    }
    if (!user_ok($ucur, 32)) {
        return -EFAULT;
    }
    timerfd_cur($o, $ucur);
    return 0;
}

// ---- signalfd --------------------------------------------------------------
// Object: 0 signal mask (bit sig-1).

function sys_signalfd4(int $fd, int $umask, int $size, int $flags): int
{
    if ($size != 8) {
        return -EINVAL;
    }
    if (($flags & ~(O_NONBLOCK | O_CLOEXEC)) != 0) {
        return -EINVAL;
    }
    if (!user_ok($umask, 8)) {
        return -EFAULT;
    }
    $m = rd64($umask);
    // SIGKILL and SIGSTOP can't be read this way.
    $m = $m & ~((1 << (SIGKILL - 1)) | (1 << (SIGSTOP - 1)));
    if ($fd != -1) {
        $o = kobj_of($fd, K_SIGNALFD);
        if ($o == 0) {
            return fd_valid($fd) ? -EINVAL : -EBADF;
        }
        wr64($o, $m);
        return $fd;
    }
    $o = obj_alloc();
    if ($o == 0) {
        return -ENOMEM;
    }
    wr64($o, $m);
    $r = kobj_install(K_SIGNALFD, $o, Kobj::$anon_ino, $flags & O_NONBLOCK, ($flags & O_CLOEXEC) != 0);
    if ($r < 0) {
        obj_free($o);
    }
    return $r;
}

// Lowest pending signal of the calling thread that the signalfd takes.
function signalfd_next(int $o): int
{
    $t = Sched::$cur;
    $m = rd64($o);
    $sig = 1;
    while ($sig <= 64) {
        if ((($m >> ($sig - 1)) & 1) != 0 && sigbit($t + T_PEND, $sig)) {
            return $sig;
        }
        $sig++;
    }
    return 0;
}

function signalfd_read(int $of, int $o, int $buf, int $n): int
{
    if ($n < 128) {
        return -EINVAL;
    }
    $t = Sched::$cur;
    $got = 0;
    while ($got + 128 <= $n) {
        $sig = signalfd_next($o);
        if ($sig == 0) {
            if ($got > 0) {
                break;
            }
            $r = kwait(of_nonblock($of));
            if ($r < 0) {
                return $r;
            }
            continue;
        }
        sigbit_clear($t + T_PEND, $sig);
        $p = $buf + $got;
        kmemset($p, 0, 128);
        wr32($p, $sig);         // ssi_signo
        wr32($p + 8, 0);        // ssi_code: SI_USER
        $got += 128;
    }
    return $got;
}

// ---- memfd -----------------------------------------------------------------

function sys_memfd_create(int $uname, int $flags): int
{
    if (($flags & ~0x1F) != 0) {      // CLOEXEC ALLOW_SEALING HUGETLB NOEXEC_SEAL EXEC
        return -EINVAL;
    }
    $i = ramw_create_anon(0x1FF);
    if ($i < 0) {
        return $i;
    }
    $fd = fd_install($i, O_RDWR | (($flags & 1) != 0 ? O_CLOEXEC : 0), 0);
    if ($fd < 0) {
        ramw_last_close($i);
    }
    return $fd;
}

// ---- statx -----------------------------------------------------------------

function sys_statx(int $dirfd, int $upath, int $flags, int $mask, int $buf): int
{
    if (!user_ok($buf, 256)) {
        return -EFAULT;
    }
    $ino = -1;
    if (($flags & AT_EMPTY_PATH) != 0 && user_ok($upath, 1) && rd8($upath) == 0) {
        if ($dirfd == AT_FDCWD) {
            $ino = ramfs_find(Proc::$cwd, Proc::$cwdlen);
        } else {
            $ino = fd_ino($dirfd);
            if ($ino < 0) {
                return -EBADF;
            }
        }
    } else {
        $ino = resolve_user($dirfd, $upath, ($flags & AT_SYMLINK_NOFOLLOW) == 0);
        if ($ino < 0) {
            return $ino;
        }
    }
    $st = Sig::$tmp;          // a kernel scratch page
    vfs_stat_k($ino, $st);
    kmemset($buf, 0, 256);
    wr32($buf, 0x17FF);                    // BASIC_STATS | BTIME | MNT_ID
    wr32($buf + 4, rd64($st + 56));        // blksize
    wr32($buf + 16, rd64($st + 16));       // nlink
    wr32($buf + 20, rd32($st + 28));       // uid
    wr32($buf + 24, rd32($st + 32));       // gid
    wr16($buf + 28, rd32($st + 24));       // mode
    wr64($buf + 32, rd64($st + 8));        // ino
    wr64($buf + 40, rd64($st + 48));       // size
    wr64($buf + 48, rd64($st + 64));       // blocks
    $t = rd64($st + 88);
    wr64($buf + 64, $t);                   // atime
    wr64($buf + 80, $t);                   // btime
    wr64($buf + 96, $t);                   // ctime
    wr64($buf + 112, $t);                  // mtime
    $rdev = rd64($st + 40);
    wr32($buf + 128, ($rdev >> 8) & 0xFFF);
    wr32($buf + 132, ($rdev & 0xFF) | (($rdev >> 12) & 0xFFF00));
    $dev = rd64($st);
    wr32($buf + 136, ($dev >> 8) & 0xFFF);
    wr32($buf + 140, ($dev & 0xFF) | (($dev >> 12) & 0xFFF00));
    wr64($buf + 144, $dev + 1);            // mnt_id: one per mounted fs
    return 0;
}
