<?php
// AF_UNIX stream sockets (SOCK_SEQPACKET and SOCK_DGRAM socketpairs are
// carried as streams), with SCM_RIGHTS fd passing and SO_PEERCRED, plus a
// do-nothing AF_NETLINK socket for libudev's monitor.
//
// A socket is one page. Each connected end owns a receive ring (a kernel
// window); the peer writes into it. Passed descriptors ride in a queue of
// (stream position, open file) pairs: a read starting at a position that
// carries files receives them, and a read never runs past the next
// position that carries files, so they arrive with their data.

const AF_UNIX = 1;
const AF_INET = 2;
const AF_NETLINK = 16;
const AF_INET6 = 10;
const SOCK_STREAM = 1;
const SOCK_DGRAM = 2;
const SOCK_SEQPACKET = 5;
const SOCK_NONBLOCK = 0x800;
const SOCK_CLOEXEC = 0x80000;
const SOL_SOCKET = 1;
const SCM_RIGHTS = 1;
const SCM_CREDENTIALS = 2;
const MSG_PEEK = 2;
const MSG_CTRUNC = 8;
const MSG_TRUNC = 0x20;
const MSG_DONTWAIT = 0x40;
const MSG_WAITALL = 0x100;
const MSG_NOSIGNAL = 0x4000;
const MSG_CMSG_CLOEXEC = 0x40000000;
const ENOTSOCK = 88;
const EOPNOTSUPP = 95;
const EAFNOSUPPORT = 97;
const EADDRINUSE = 98;
const EISCONN = 106;
const ENOTCONN = 107;
const ECONNREFUSED = 111;
const ENOPROTOOPT = 92;
const EPROTONOSUPPORT = 93;

const SK_TYPE = 0;
const SK_STATE = 8;        // 0 new, 1 listening, 2 connected, 3 peer gone
const SK_PEER = 16;
const SK_BUF = 24;
const SK_RPOS = 32;
const SK_WPOS = 40;
const SK_SHUT = 48;        // 1 we shut reading, 2 we shut writing, 4 peer shut writing
const SK_BOUND = 56;       // 1 if in the bind table
const SK_BINO = 64;        // inode of a bound path, or -1
const SK_ADDRLEN = 72;
const SK_ADDR = 80;        // our sockaddr_un (110 bytes)
const SK_PADDRLEN = 192;
const SK_PADDR = 200;      // peer's sockaddr_un
const SK_CRED_PID = 312;   // the peer's credentials
const SK_OWNER = 320;      // creator's tgid (for the peer's SO_PEERCRED)
const SK_NBACK = 328;
const SK_BACKMAX = 336;
const SK_AHEAD = 344;      // passed-file queue: next to deliver
const SK_ATAIL = 352;      // next free
const SK_LISTENER = 360;   // the listener holding us in its backlog, or 0
const SK_PASSCRED = 368;
const SK_BACKLOG = 1024;   // up to 128 pending connections
const SK_ANC = 2048;       // 128 entries: position, open file
const SK_ANC_N = 128;
const SK_RING = 0x20000;   // 128 KiB receive buffer

final class Sk
{
    public static int $binds = 0;     // bound sockets
    public static int $nbinds = 0;
    public static int $autobind = 0;
}

function sock_init(): void
{
    Sk::$binds = kpage_alloc(1);
}

function sock_new(int $type): int
{
    $s = obj_alloc();
    if ($s == 0) {
        return 0;
    }
    wr64($s + SK_TYPE, $type);
    wr64($s + SK_BINO, -1);
    wr64($s + SK_OWNER, rd64(Sched::$cur + T_TGID));
    wr64($s + SK_ADDRLEN, 2);
    wr16($s + SK_ADDR, AF_UNIX);
    return $s;
}

// Give $s a receive ring; false when out of memory.
function sock_ring(int $s): bool
{
    if (rd64($s + SK_BUF) != 0) {
        return true;
    }
    $w = kwin_alloc();
    if ($w == 0) {
        return false;
    }
    if (!kwin_grow($w, 0, SK_RING)) {
        kwin_free($w, SK_RING);
        return false;
    }
    wr64($s + SK_BUF, $w);
    return true;
}

function sock_connect_pair(int $a, int $b): bool
{
    if (!sock_ring($a) || !sock_ring($b)) {
        return false;
    }
    wr64($a + SK_PEER, $b);
    wr64($b + SK_PEER, $a);
    wr64($a + SK_STATE, 2);
    wr64($b + SK_STATE, 2);
    wr64($a + SK_CRED_PID, rd64($b + SK_OWNER));
    wr64($b + SK_CRED_PID, rd64($a + SK_OWNER));
    return true;
}

function sock_unbind(int $s): void
{
    if (rd64($s + SK_BOUND) == 0) {
        return;
    }
    $i = 0;
    while ($i < Sk::$nbinds) {
        if (rd64(Sk::$binds + $i * 8) == $s) {
            Sk::$nbinds = Sk::$nbinds - 1;
            wr64(Sk::$binds + $i * 8, rd64(Sk::$binds + Sk::$nbinds * 8));
            break;
        }
        $i++;
    }
    wr64($s + SK_BOUND, 0);
}

// Drop the passed files still queued on $s.
function sock_drop_anc(int $s): void
{
    while (rd64($s + SK_AHEAD) != rd64($s + SK_ATAIL)) {
        $h = rd64($s + SK_AHEAD);
        $e = $s + SK_ANC + ($h % SK_ANC_N) * 16;
        $of = rd64($e + 8);
        wr64($s + SK_AHEAD, $h + 1);
        of_put($of);
    }
}

function sock_close(int $s): void
{
    sock_unbind($s);
    // Pending connections nobody accepted: their clients see a hangup.
    $n = rd64($s + SK_NBACK);
    wr64($s + SK_NBACK, 0);
    $i = 0;
    while ($i < $n) {
        $c = rd64($s + SK_BACKLOG + $i * 8);
        wr64($c + SK_LISTENER, 0);
        sock_close($c);
        $i++;
    }
    $p = rd64($s + SK_PEER);
    if ($p != 0) {
        wr64($p + SK_PEER, 0);
        wr64($p + SK_STATE, 3);
        wr64($p + SK_SHUT, rd64($p + SK_SHUT) | 4);
        wr64($s + SK_PEER, 0);
    }
    sock_drop_anc($s);
    $w = rd64($s + SK_BUF);
    if ($w != 0) {
        kwin_free($w, SK_RING);
    }
    obj_free($s);
    wake(CHAN_POLL);
}

function sock_avail(int $s): int
{
    return rd64($s + SK_WPOS) - rd64($s + SK_RPOS);
}

function sock_poll(int $s): int
{
    $st = rd64($s + SK_STATE);
    if ($st == 1) {
        return rd64($s + SK_NBACK) > 0 ? POLLIN | POLLRDNORM : 0;
    }
    if ($st == 0) {
        return POLLOUT | POLLWRNORM;
    }
    $r = 0;
    if (sock_avail($s) > 0) {
        $r |= POLLIN | POLLRDNORM;
    }
    $shut = rd64($s + SK_SHUT);
    if (($shut & 4) != 0 || ($shut & 1) != 0) {
        $r |= POLLIN | POLLRDNORM | POLLRDHUP;
    }
    $p = rd64($s + SK_PEER);
    if ($p == 0) {
        $r |= POLLHUP;
    } else if (($shut & 2) == 0 && sock_avail($p) < SK_RING) {
        $r |= POLLOUT | POLLWRNORM;
    }
    if (($shut & 6) == 6) {
        $r |= POLLHUP;
    }
    return $r;
}

// Copy $n bytes between a ring and memory.
function ring_put(int $s, int $src, int $n): void
{
    $buf = rd64($s + SK_BUF);
    $w = rd64($s + SK_WPOS);
    $off = $w % SK_RING;
    $first = SK_RING - $off;
    if ($first > $n) {
        $first = $n;
    }
    kmemcpy($buf + $off, $src, $first);
    if ($n > $first) {
        kmemcpy($buf, $src + $first, $n - $first);
    }
    wr64($s + SK_WPOS, $w + $n);
}

function ring_get(int $s, int $dst, int $n, bool $consume): void
{
    $buf = rd64($s + SK_BUF);
    $r = rd64($s + SK_RPOS);
    $off = $r % SK_RING;
    $first = SK_RING - $off;
    if ($first > $n) {
        $first = $n;
    }
    kmemcpy($dst, $buf + $off, $first);
    if ($n > $first) {
        kmemcpy($dst + $first, $buf, $n - $first);
    }
    if ($consume) {
        wr64($s + SK_RPOS, $r + $n);
    }
}

// Send from user memory. $files/$nfiles: open files (already referenced)
// to attach at the start of this data; they are released on failure.
function sock_write(int $s, int $buf, int $n, bool $nonblock, int $mflags, int $files, int $nfiles): int
{
    $sent = 0;
    while (true) {
        $p = rd64($s + SK_PEER);
        if ($p == 0 || (rd64($s + SK_SHUT) & 2) != 0) {
            sock_put_files($files, $nfiles);
            if ($sent > 0) {
                return $sent;
            }
            if (rd64($s + SK_STATE) == 0 || rd64($s + SK_STATE) == 1) {
                return -ENOTCONN;
            }
            if (($mflags & MSG_NOSIGNAL) == 0) {
                send_signal_thread(Sched::$cur, SIGPIPE);
            }
            return -EPIPE;
        }
        $room = SK_RING - sock_avail($p);
        if ($nfiles > 0 && rd64($p + SK_ATAIL) - rd64($p + SK_AHEAD) + $nfiles > SK_ANC_N) {
            $room = 0;
        }
        if ($room > 0 && $n - $sent > 0) {
            if ($nfiles > 0) {
                $i = 0;
                while ($i < $nfiles) {
                    $t = rd64($p + SK_ATAIL);
                    $e = $p + SK_ANC + ($t % SK_ANC_N) * 16;
                    wr64($e, rd64($p + SK_WPOS));
                    wr64($e + 8, rd64($files + $i * 8));
                    wr64($p + SK_ATAIL, $t + 1);
                    $i++;
                }
                $nfiles = 0;
            }
            $k = $n - $sent;
            if ($k > $room) {
                $k = $room;
            }
            ring_put($p, $buf + $sent, $k);
            $sent += $k;
            wake(CHAN_POLL);
        }
        if ($sent >= $n) {
            sock_put_files($files, $nfiles);
            return $sent;
        }
        if ($nonblock || ($mflags & MSG_DONTWAIT) != 0) {
            sock_put_files($files, $nfiles);
            return $sent > 0 ? $sent : -EAGAIN;
        }
        if (signal_pending()) {
            sock_put_files($files, $nfiles);
            return $sent > 0 ? $sent : -ERESTARTSYS;
        }
        sleep_on(CHAN_POLL, 0);
    }
    return $sent;
}

function sock_put_files(int $files, int $n): void
{
    $i = 0;
    while ($i < $n) {
        of_put(rd64($files + $i * 8));
        $i++;
    }
}

// Receive into user memory. Passed files at the read position are
// installed as descriptors into $fds (room for $maxfds; the excess is
// closed and Sk... sets *$truncp). Returns bytes; *$nfdsp gets the count.
final class SkRx
{
    public static int $nfds = 0;
    public static bool $ctrunc = false;
}

function sock_read(int $s, int $buf, int $n, bool $nonblock, int $mflags, int $fds, int $maxfds): int
{
    SkRx::$nfds = 0;
    SkRx::$ctrunc = false;
    if (rd64($s + SK_STATE) == 1 || rd64($s + SK_STATE) == 0) {
        return -ENOTCONN;
    }
    while (sock_avail($s) == 0) {
        if ((rd64($s + SK_SHUT) & 5) != 0 || rd64($s + SK_PEER) == 0) {
            return 0;
        }
        if ($n == 0) {
            return 0;
        }
        $r = kwait($nonblock || ($mflags & MSG_DONTWAIT) != 0);
        if ($r < 0) {
            return $r;
        }
    }
    $rpos = rd64($s + SK_RPOS);
    $limit = sock_avail($s);
    $peek = ($mflags & MSG_PEEK) != 0;
    // Files at our position come with this read; the next batch bounds it.
    $h = rd64($s + SK_AHEAD);
    while ($h != rd64($s + SK_ATAIL)) {
        $e = $s + SK_ANC + ($h % SK_ANC_N) * 16;
        $pos = rd64($e);
        if ($pos > $rpos) {
            if ($pos - $rpos < $limit) {
                $limit = $pos - $rpos;
            }
            break;
        }
        if (!$peek) {
            $of = rd64($e + 8);
            $h++;
            wr64($s + SK_AHEAD, $h);
            if ($fds != 0 && SkRx::$nfds < $maxfds) {
                $fd = fd_install_file($of, ($mflags & MSG_CMSG_CLOEXEC) != 0, 0);
                if ($fd < 0) {
                    of_put($of);
                    SkRx::$ctrunc = true;
                } else {
                    wr32($fds + SkRx::$nfds * 4, $fd);
                    SkRx::$nfds = SkRx::$nfds + 1;
                }
            } else {
                of_put($of);
                SkRx::$ctrunc = true;
            }
        } else {
            $h++;
        }
    }
    $k = $n;
    if ($k > $limit) {
        $k = $limit;
    }
    ring_get($s, $buf, $k, !$peek);
    if (!$peek) {
        wake(CHAN_POLL);
    }
    return $k;
}

// ---- syscalls ----------------------------------------------------------------

function sys_socket(int $domain, int $type, int $proto): int
{
    $base = $type & 0xF;
    $flags = $type & ~0xF;
    if (($flags & ~(SOCK_NONBLOCK | SOCK_CLOEXEC)) != 0) {
        return -EINVAL;
    }
    $nb = ($flags & SOCK_NONBLOCK) != 0 ? O_NONBLOCK : 0;
    $ce = ($flags & SOCK_CLOEXEC) != 0;
    if ($domain == AF_UNIX) {
        if ($base != SOCK_STREAM && $base != SOCK_SEQPACKET && $base != SOCK_DGRAM) {
            return -EPROTONOSUPPORT;
        }
        $s = sock_new($base);
        if ($s == 0) {
            return -ENOMEM;
        }
        $fd = kobj_install(K_SOCK, $s, Kobj::$sock_ino, $nb, $ce);
        if ($fd < 0) {
            obj_free($s);
        }
        return $fd;
    }
    if ($domain == AF_NETLINK) {
        $o = obj_alloc();
        if ($o == 0) {
            return -ENOMEM;
        }
        wr64($o + 16, $proto);
        $fd = kobj_install(K_NETLINK, $o, Kobj::$sock_ino, $nb, $ce);
        if ($fd < 0) {
            obj_free($o);
        }
        return $fd;
    }
    return -EAFNOSUPPORT;
}

function sys_socketpair(int $domain, int $type, int $proto, int $usv): int
{
    if ($domain != AF_UNIX) {
        return -EAFNOSUPPORT;
    }
    $base = $type & 0xF;
    $flags = $type & ~0xF;
    if ($base != SOCK_STREAM && $base != SOCK_SEQPACKET && $base != SOCK_DGRAM) {
        return -EPROTONOSUPPORT;
    }
    if (!user_ok($usv, 8)) {
        return -EFAULT;
    }
    $a = sock_new($base);
    $b = sock_new($base);
    if ($a == 0 || $b == 0 || !sock_connect_pair($a, $b)) {
        if ($a != 0) {
            sock_close($a);
        }
        if ($b != 0) {
            sock_close($b);
        }
        return -ENOMEM;
    }
    $nb = ($flags & SOCK_NONBLOCK) != 0 ? O_NONBLOCK : 0;
    $ce = ($flags & SOCK_CLOEXEC) != 0;
    $fa = kobj_install(K_SOCK, $a, Kobj::$sock_ino, $nb, $ce);
    if ($fa < 0) {
        sock_close($a);
        sock_close($b);
        return $fa;
    }
    $fb = kobj_install(K_SOCK, $b, Kobj::$sock_ino, $nb, $ce);
    if ($fb < 0) {
        fd_close($fa);
        sock_close($b);
        return $fb;
    }
    wr32($usv, $fa);
    wr32($usv + 4, $fb);
    return 0;
}

// Kernel pointers are negative ints: errors are only -1..-4095.
function is_err(int $v): bool
{
    return $v < 0 && $v >= -4095;
}

// The AF_UNIX socket behind $fd, or -errno.
function sock_fd(int $fd): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    if (rd64($of + OF_KIND) != K_SOCK) {
        return -ENOTSOCK;
    }
    return rd64($of + OF_OBJ);
}

// Same name? (Abstract names compare as bytes; paths by inode.)
function sock_find_bound(int $uaddr, int $len, int $ino): int
{
    $i = 0;
    while ($i < Sk::$nbinds) {
        $s = rd64(Sk::$binds + $i * 8);
        if ($ino >= 0) {
            if (rd64($s + SK_BINO) == $ino) {
                return $s;
            }
        } else if (rd64($s + SK_BINO) < 0 && rd64($s + SK_ADDRLEN) == $len && mem_eq($s + SK_ADDR, $uaddr, $len)) {
            return $s;
        }
        $i++;
    }
    return 0;
}

function sys_bind(int $fd, int $uaddr, int $len): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    if (rd64($of + OF_KIND) == K_NETLINK) {
        $o = rd64($of + OF_OBJ);
        wr64($o, rd64(Sched::$cur + T_TGID));
        if ($len >= 12 && user_ok($uaddr, 12)) {
            wr64($o + 8, rd32($uaddr + 8));
        }
        return 0;
    }
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    if ($len < 2 || $len > 110 || !user_ok($uaddr, $len)) {
        return -EINVAL;
    }
    if (rd16($uaddr) != AF_UNIX) {
        return -EINVAL;
    }
    if (rd64($s + SK_BOUND) != 0) {
        return -EINVAL;
    }
    if (Sk::$nbinds >= 512) {
        return -ENOSPC;
    }
    if ($len == 2) {
        // Autobind: an abstract name of five hex digits.
        Sk::$autobind = Sk::$autobind + 1;
        wr16($s + SK_ADDR, AF_UNIX);
        wr8($s + SK_ADDR + 2, 0);
        $v = Sk::$autobind;
        $k = 0;
        while ($k < 5) {
            $d = ($v >> ((4 - $k) * 4)) & 15;
            wr8($s + SK_ADDR + 3 + $k, $d < 10 ? 48 + $d : 87 + $d);
            $k++;
        }
        wr64($s + SK_ADDRLEN, 8);
    } else if (rd8($uaddr + 2) == 0) {
        if (sock_find_bound($uaddr, $len, -1) != 0) {
            return -EADDRINUSE;
        }
        kmemcpy($s + SK_ADDR, $uaddr, $len);
        wr64($s + SK_ADDRLEN, $len);
    } else {
        $r = ramw_resolve_new(AT_FDCWD, $uaddr + 2);
        if ($r == -EEXIST) {
            return -EADDRINUSE;
        }
        if ($r < 0) {
            return $r;
        }
        $i = ramw_create(RamW::$a, RamW::$alen, S_IFSOCK | (0x1FF & ~Proc::$umask), 0);
        if ($i < 0) {
            return $i;
        }
        // The address as given, up to and including its NUL.
        $n = 2;
        while ($n < $len && rd8($uaddr + $n) != 0) {
            $n++;
        }
        kmemcpy($s + SK_ADDR, $uaddr, $n);
        wr8($s + SK_ADDR + $n, 0);
        if ($n < $len) {
            $n++;
        }
        wr64($s + SK_ADDRLEN, $n);
        wr64($s + SK_BINO, $i);
    }
    wr64(Sk::$binds + Sk::$nbinds * 8, $s);
    Sk::$nbinds = Sk::$nbinds + 1;
    wr64($s + SK_BOUND, 1);
    return 0;
}

function sys_listen(int $fd, int $backlog): int
{
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    if (rd64($s + SK_BOUND) == 0 || rd64($s + SK_STATE) >= 2) {
        return -EINVAL;
    }
    if ($backlog <= 0 || $backlog > 128) {
        $backlog = 128;
    }
    wr64($s + SK_BACKMAX, $backlog);
    wr64($s + SK_STATE, 1);
    wr64($s + SK_OWNER, rd64(Sched::$cur + T_TGID));
    return 0;
}

function sys_connect(int $fd, int $uaddr, int $len): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    if (rd64($of + OF_KIND) == K_NETLINK) {
        return 0;
    }
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    if ($len < 3 || $len > 110 || !user_ok($uaddr, $len) || rd16($uaddr) != AF_UNIX) {
        return -EINVAL;
    }
    if (rd64($s + SK_STATE) == 2 || rd64($s + SK_STATE) == 1) {
        return -EISCONN;
    }
    $l = 0;
    if (rd8($uaddr + 2) == 0) {
        $l = sock_find_bound($uaddr, $len, -1);
    } else {
        $ino = resolve_user(AT_FDCWD, $uaddr + 2, true);
        if ($ino < 0) {
            return $ino;
        }
        if (!ino_is($ino, S_IFSOCK)) {
            return -ECONNREFUSED;
        }
        $l = sock_find_bound(0, 0, $ino);
    }
    if ($l == 0 || rd64($l + SK_STATE) != 1) {
        return -ECONNREFUSED;
    }
    if (rd64($l + SK_NBACK) >= rd64($l + SK_BACKMAX)) {
        return -EAGAIN;
    }
    $c = sock_new(rd64($s + SK_TYPE));
    if ($c == 0) {
        return -ENOMEM;
    }
    wr64($c + SK_OWNER, rd64($l + SK_OWNER));
    if (!sock_connect_pair($s, $c)) {
        sock_close($c);
        return -ENOMEM;
    }
    // The accepted end is named like the listener; we see it as our peer.
    kmemcpy($c + SK_ADDR, $l + SK_ADDR, 112);
    wr64($c + SK_ADDRLEN, rd64($l + SK_ADDRLEN));
    kmemcpy($s + SK_PADDR, $l + SK_ADDR, 112);
    wr64($s + SK_PADDRLEN, rd64($l + SK_ADDRLEN));
    kmemcpy($c + SK_PADDR, $s + SK_ADDR, 112);
    wr64($c + SK_PADDRLEN, rd64($s + SK_ADDRLEN));
    wr64($c + SK_LISTENER, $l);
    $n = rd64($l + SK_NBACK);
    wr64($l + SK_BACKLOG + $n * 8, $c);
    wr64($l + SK_NBACK, $n + 1);
    wake(CHAN_POLL);
    return 0;
}

function sys_accept4(int $fd, int $uaddr, int $ulen, int $flags): int
{
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    if (($flags & ~(SOCK_NONBLOCK | SOCK_CLOEXEC)) != 0) {
        return -EINVAL;
    }
    if (rd64($s + SK_STATE) != 1) {
        return -EINVAL;
    }
    $of = fd_file($fd);
    while (rd64($s + SK_NBACK) == 0) {
        $r = kwait(of_nonblock($of));
        if ($r < 0) {
            return $r;
        }
        if (rd64($s + SK_STATE) != 1) {
            return -EINVAL;
        }
    }
    $c = rd64($s + SK_BACKLOG);
    $n = rd64($s + SK_NBACK) - 1;
    kmemmove($s + SK_BACKLOG, $s + SK_BACKLOG + 8, $n * 8);
    wr64($s + SK_NBACK, $n);
    wr64($c + SK_LISTENER, 0);
    $nfd = kobj_install(K_SOCK, $c, Kobj::$sock_ino, ($flags & SOCK_NONBLOCK) != 0 ? O_NONBLOCK : 0, ($flags & SOCK_CLOEXEC) != 0);
    if ($nfd < 0) {
        sock_close($c);
        return $nfd;
    }
    if ($uaddr != 0) {
        sock_put_addr($c + SK_PADDR, rd64($c + SK_PADDRLEN), $uaddr, $ulen);
    }
    wake(CHAN_POLL);
    return $nfd;
}

// Write a socket address to user $uaddr with in/out length at $ulen.
function sock_put_addr(int $a, int $alen, int $uaddr, int $ulen): int
{
    if (!user_ok($ulen, 4)) {
        return -EFAULT;
    }
    $room = rd32($ulen);
    if ($room < 0 || $room > 0x10000) {
        return -EINVAL;
    }
    $k = $alen;
    if ($k > $room) {
        $k = $room;
    }
    if ($k > 0) {
        if (!user_ok($uaddr, $k)) {
            return -EFAULT;
        }
        kmemcpy($uaddr, $a, $k);
    }
    wr32($ulen, $alen);
    return 0;
}

function sys_getsockname(int $fd, int $uaddr, int $ulen): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    if (rd64($of + OF_KIND) == K_NETLINK) {
        $o = rd64($of + OF_OBJ);
        $t = Sig::$tmp;
        kmemset($t, 0, 12);
        wr16($t, AF_NETLINK);
        wr32($t + 4, rd64($o));
        wr32($t + 8, rd64($o + 8));
        return sock_put_addr($t, 12, $uaddr, $ulen);
    }
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    return sock_put_addr($s + SK_ADDR, rd64($s + SK_ADDRLEN), $uaddr, $ulen);
}

function sys_getpeername(int $fd, int $uaddr, int $ulen): int
{
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    if (rd64($s + SK_STATE) != 2) {
        return -ENOTCONN;
    }
    $n = rd64($s + SK_PADDRLEN);
    if ($n == 0) {
        $t = Sig::$tmp;
        wr16($t, AF_UNIX);
        return sock_put_addr($t, 2, $uaddr, $ulen);
    }
    return sock_put_addr($s + SK_PADDR, $n, $uaddr, $ulen);
}

function sys_shutdown(int $fd, int $how): int
{
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    if ($how < 0 || $how > 2) {
        return -EINVAL;
    }
    if (rd64($s + SK_STATE) < 2) {
        return -ENOTCONN;
    }
    $p = rd64($s + SK_PEER);
    if ($how == 0 || $how == 2) {
        wr64($s + SK_SHUT, rd64($s + SK_SHUT) | 1);
    }
    if ($how == 1 || $how == 2) {
        wr64($s + SK_SHUT, rd64($s + SK_SHUT) | 2);
        if ($p != 0) {
            wr64($p + SK_SHUT, rd64($p + SK_SHUT) | 4);
        }
    }
    wake(CHAN_POLL);
    return 0;
}

function sys_setsockopt(int $fd, int $level, int $opt, int $uval, int $len): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    $k = rd64($of + OF_KIND);
    if ($k != K_SOCK && $k != K_NETLINK) {
        return -ENOTSOCK;
    }
    if ($k == K_SOCK && $level == SOL_SOCKET && $opt == 16 && $len >= 4 && user_ok($uval, 4)) {
        wr64(rd64($of + OF_OBJ) + SK_PASSCRED, rd32($uval));   // SO_PASSCRED
    }
    return 0;
}

function sys_getsockopt(int $fd, int $level, int $opt, int $uval, int $ulen): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    $k = rd64($of + OF_KIND);
    if ($k != K_SOCK && $k != K_NETLINK) {
        return -ENOTSOCK;
    }
    if (!user_ok($ulen, 4)) {
        return -EFAULT;
    }
    if ($level != SOL_SOCKET) {
        return -ENOPROTOOPT;
    }
    $s = rd64($of + OF_OBJ);
    $t = Sig::$tmp;
    kmemset($t, 0, 16);
    $n = 4;
    if ($opt == 17) {                  // SO_PEERCRED
        if ($k != K_SOCK || rd64($s + SK_STATE) < 2) {
            wr32($t, 0);
        } else {
            wr32($t, rd64($s + SK_CRED_PID));
        }
        wr32($t + 4, 0);
        wr32($t + 8, 0);
        $n = 12;
    } else if ($opt == 3) {            // SO_TYPE
        wr32($t, $k == K_SOCK ? rd64($s + SK_TYPE) : 3);
    } else if ($opt == 4) {            // SO_ERROR
        wr32($t, 0);
    } else if ($opt == 7 || $opt == 8) {   // SO_SNDBUF / SO_RCVBUF
        wr32($t, SK_RING);
    } else if ($opt == 30) {           // SO_ACCEPTCONN
        wr32($t, ($k == K_SOCK && rd64($s + SK_STATE) == 1) ? 1 : 0);
    } else if ($opt == 39) {           // SO_DOMAIN
        wr32($t, $k == K_SOCK ? AF_UNIX : AF_NETLINK);
    } else if ($opt == 38) {           // SO_PROTOCOL
        wr32($t, $k == K_SOCK ? 0 : rd64($s + 16));
    } else if ($opt == 16) {           // SO_PASSCRED
        wr32($t, $k == K_SOCK ? rd64($s + SK_PASSCRED) : 0);
    } else {
        return -ENOPROTOOPT;
    }
    $room = rd32($ulen);
    if ($room < $n) {
        $n = $room;
    }
    if ($n > 0) {
        if (!user_ok($uval, $n)) {
            return -EFAULT;
        }
        kmemcpy($uval, $t, $n);
    }
    wr32($ulen, $n);
    return 0;
}

// Gather SCM_RIGHTS files from a msghdr's control buffer into $out
// (references taken). Returns the count or -errno.
function scm_gather(int $ctl, int $clen, int $out, int $max): int
{
    $n = 0;
    $p = 0;
    while ($p + 16 <= $clen) {
        $c = $ctl + $p;
        $len = rd64($c);
        if ($len < 16 || $p + $len > $clen) {
            break;
        }
        if (rd32($c + 8) == SOL_SOCKET && rd32($c + 12) == SCM_RIGHTS) {
            $k = intdiv($len - 16, 4);
            $i = 0;
            while ($i < $k) {
                $fd = s32(rd32($c + 16 + $i * 4));
                $of = fd_file($fd);
                if ($of == 0 || $n >= $max) {
                    sock_put_files($out, $n);
                    return $of == 0 ? -EBADF : -EINVAL;
                }
                wr64($of + OF_REF, rd64($of + OF_REF) + 1);
                wr64($out + $n * 8, $of);
                $n++;
                $i++;
            }
        }
        $p += ($len + 7) & ~7;
    }
    return $n;
}

function sys_sendmsg(int $fd, int $msg, int $flags): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    if (!user_ok($msg, 56)) {
        return -EFAULT;
    }
    $iov = rd64($msg + 16);
    $niov = rd64($msg + 24);
    $ctl = rd64($msg + 32);
    $clen = rd64($msg + 40);
    if ($niov < 0 || $niov > 1024 || !user_ok($iov, $niov * 16)) {
        return -EINVAL;
    }
    if (rd64($of + OF_KIND) == K_NETLINK) {
        $t = 0;
        $i = 0;
        while ($i < $niov) {
            $t += rd64($iov + $i * 16 + 8);
            $i++;
        }
        return $t;
    }
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    $files = Sig::$tmp + 2048;
    $nfiles = 0;
    if ($ctl != 0 && $clen > 0) {
        if ($clen > 4096 || !user_ok($ctl, $clen)) {
            return -EFAULT;
        }
        $nfiles = scm_gather($ctl, $clen, $files, 253);
        if ($nfiles < 0) {
            return $nfiles;
        }
    }
    // Stash the files: Sig::$tmp is scratch other paths may reuse.
    $keep = 0;
    if ($nfiles > 0) {
        $keep = obj_alloc();
        if ($keep == 0) {
            sock_put_files($files, $nfiles);
            return -ENOMEM;
        }
        kmemcpy($keep, $files, $nfiles * 8);
    }
    $total = 0;
    $i = 0;
    $nb = of_nonblock($of);
    while ($i < $niov) {
        $b = rd64($iov + $i * 16);
        $l = rd64($iov + $i * 16 + 8);
        if ($l > 0) {
            if (!user_ok($b, $l)) {
                sock_put_files($keep, $nfiles);
                $nfiles = 0;
                if ($total == 0) {
                    $total = -EFAULT;
                }
                break;
            }
            $r = sock_write($s, $b, $l, $nb, $flags, $keep, $nfiles);
            $nfiles = 0;
            if ($r < 0) {
                if ($total == 0) {
                    $total = $r;
                }
                break;
            }
            $total += $r;
            if ($r < $l) {
                break;
            }
        }
        $i++;
    }
    sock_put_files($keep, $nfiles);   // nothing was sent to carry them
    if ($keep != 0) {
        obj_free($keep);
    }
    return $total;
}

function sys_recvmsg(int $fd, int $msg, int $flags): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    if (!user_ok($msg, 56)) {
        return -EFAULT;
    }
    if (rd64($of + OF_KIND) == K_NETLINK) {
        return netlink_read($of, rd64($of + OF_OBJ), 0, 0);
    }
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    $iov = rd64($msg + 16);
    $niov = rd64($msg + 24);
    $ctl = rd64($msg + 32);
    $clen = rd64($msg + 40);
    if ($niov < 0 || $niov > 1024 || !user_ok($iov, $niov * 16)) {
        return -EINVAL;
    }
    $maxfds = 0;
    if ($ctl != 0 && $clen >= 20) {
        if (!user_ok($ctl, $clen)) {
            return -EFAULT;
        }
        $maxfds = intdiv($clen - 16, 4);
        if ($maxfds > 253) {
            $maxfds = 253;
        }
    }
    $fds = obj_alloc();
    if ($fds == 0) {
        return -ENOMEM;
    }
    $nfds = 0;
    $ctrunc = false;
    $total = 0;
    $nb = of_nonblock($of);
    $i = 0;
    while ($i < $niov) {
        $b = rd64($iov + $i * 16);
        $l = rd64($iov + $i * 16 + 8);
        if ($l > 0) {
            if (!user_ok($b, $l)) {
                if ($total == 0) {
                    $total = -EFAULT;
                }
                break;
            }
            // Only the first piece may block or take files.
            $r = sock_read($s, $b, $l, $nb || $total > 0, $flags, $total == 0 ? $fds : 0, $maxfds);
            if ($total == 0) {
                $nfds = SkRx::$nfds;
                $ctrunc = SkRx::$ctrunc;
            }
            if ($r == -EAGAIN && $total > 0) {
                break;
            }
            if ($r < 0) {
                if ($total == 0) {
                    $total = $r;
                }
                break;
            }
            $total += $r;
            if ($r < $l || sock_avail($s) == 0) {
                break;
            }
        }
        $i++;
    }
    $mf = 0;
    if ($nfds > 0) {
        wr64($ctl, 16 + $nfds * 4);
        wr32($ctl + 8, SOL_SOCKET);
        wr32($ctl + 12, SCM_RIGHTS);
        kmemcpy($ctl + 16, $fds, $nfds * 4);
        wr64($msg + 40, (16 + $nfds * 4 + 7) & ~7);
    } else {
        wr64($msg + 40, 0);
    }
    if ($ctrunc) {
        $mf |= MSG_CTRUNC;
    }
    wr32($msg + 48, $mf);
    wr32($msg + 8, 0);         // msg_namelen: connected, no address
    obj_free($fds);
    return $total;
}

function sys_sendto(int $fd, int $buf, int $len, int $flags, int $uaddr, int $alen): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    if (rd64($of + OF_KIND) == K_NETLINK) {
        return $len;
    }
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    if ($len < 0 || !user_ok($buf, $len)) {
        return -EFAULT;
    }
    return sock_write($s, $buf, $len, of_nonblock($of), $flags, 0, 0);
}

function sys_recvfrom(int $fd, int $buf, int $len, int $flags, int $uaddr, int $ulen): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    if (rd64($of + OF_KIND) == K_NETLINK) {
        return netlink_read($of, rd64($of + OF_OBJ), $buf, $len);
    }
    $s = sock_fd($fd);
    if (is_err($s)) {
        return $s;
    }
    if ($len < 0 || !user_ok($buf, $len)) {
        return -EFAULT;
    }
    $r = sock_read($s, $buf, $len, of_nonblock($of), $flags, 0, 0);
    if ($r >= 0 && $uaddr != 0 && $ulen != 0 && user_ok($ulen, 4)) {
        wr32($ulen, 0);
    }
    return $r;
}

// Netlink: nothing ever arrives (there is no udevd and no hotplug).
function netlink_read(int $of, int $o, int $buf, int $n): int
{
    while (true) {
        $r = kwait(of_nonblock($of));
        if ($r < 0) {
            return $r;
        }
    }
    return 0;
}
