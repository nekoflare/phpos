<?php
// Pipes, plus poll/ppoll/select/pselect6.
//
// Pipe header (one page): 0 buffer (kernel va)  8 bytes read (total)
//   16 bytes written (total)  24 readers  32 writers
//   40 FIFO inode + 1 (0 = anonymous pipe)  48/56 reader/writer opens so far
// The buffer is a 4 KiB ring; read/write positions only ever grow.
//
// A named FIFO is an S_IFIFO inode whose data field points at its pipe
// while any end is open; the pipe goes away with the last end.

const S_IFIFO = 0x1000;
const PIPE_SIZE = 4096;
const P_BUF = 0;
const P_RPOS = 8;
const P_WPOS = 16;
const P_READERS = 24;
const P_WRITERS = 32;
const P_INO = 40;
const P_RCOUNT = 48;
const P_WCOUNT = 56;

// Sleep channels that aren't addresses.
const CHAN_POLL = 1;
const CHAN_TTY = 2;

final class Pipe
{
    public static int $ino = -1;     // shared pseudo-inode for fstat
}

function pipe_init(): void
{
    // A name with a leading '/' can never be looked up or listed.
    Pipe::$ino = ino_add(ramfs_name_store("/pipe:"), 6, S_IFIFO | 0x180, 0, 0, Clock::$epoch0, 0);
}

function pipe_release(int $p, int $flags): void
{
    $acc = $flags & O_ACCMODE;
    if ($acc != 0) {
        wr64($p + P_WRITERS, rd64($p + P_WRITERS) - 1);
    }
    if ($acc != O_WRONLY) {
        wr64($p + P_READERS, rd64($p + P_READERS) - 1);
    }
    wake($p);
    wake(CHAN_POLL);
    if (rd64($p + P_READERS) <= 0 && rd64($p + P_WRITERS) <= 0) {
        pipe_free($p);
    }
}

function pipe_free(int $p): void
{
    $fi = rd64($p + P_INO) - 1;
    if ($fi >= 0 && ino_data($fi) == $p) {
        ino_set($fi, 24, 0);
    }
    pmm_free(rd64($p + P_BUF) - Pmm::$hhdm);
    pmm_free($p - Pmm::$hhdm);
}

// A new, empty pipe with no ends open, or 0.
function pipe_alloc(): int
{
    $hp = pmm_alloc();
    $bp = pmm_alloc();
    if ($hp == 0 || $bp == 0) {
        pmm_free($hp);
        pmm_free($bp);
        return 0;
    }
    $p = phys_to_virt($hp);
    kmemset($p, 0, 64);
    wr64($p + P_BUF, phys_to_virt($bp));
    return $p;
}

// open() of a FIFO inode, like Linux's fifo_open: a reader waits for a
// writer and a writer for a reader, unless O_NONBLOCK (then a writer with
// no reader gets ENXIO); O_RDWR never waits.
function fifo_open(int $ino, int $flags): int
{
    $p = ino_data($ino);
    if ($p == 0) {
        $p = pipe_alloc();
        if ($p == 0) {
            return -ENFILE;
        }
        wr64($p + P_INO, $ino + 1);
        ino_set($ino, 24, $p);
    }
    $acc = $flags & O_ACCMODE;
    $nb = ($flags & O_NONBLOCK) != 0;
    if ($acc == O_WRONLY && $nb && rd64($p + P_READERS) <= 0) {
        if (rd64($p + P_WRITERS) <= 0) {
            pipe_free($p);
        }
        return -ENXIO;
    }
    if ($acc != O_WRONLY) {
        wr64($p + P_READERS, rd64($p + P_READERS) + 1);
        wr64($p + P_RCOUNT, rd64($p + P_RCOUNT) + 1);
    }
    if ($acc != 0) {
        wr64($p + P_WRITERS, rd64($p + P_WRITERS) + 1);
        wr64($p + P_WCOUNT, rd64($p + P_WCOUNT) + 1);
    }
    wake($p);
    wake(CHAN_POLL);
    $of = of_alloc($ino, $flags, $p);
    if ($of == 0) {
        pipe_release($p, $flags);
        return -ENFILE;
    }
    // Wait for the other end (counted as opens, so one that came and went
    // still counts).
    if (!$nb && $acc != O_RDWR) {
        $field = P_WCOUNT;
        if ($acc == O_WRONLY) {
            $field = P_RCOUNT;
        }
        $seen = rd64($p + $field);
        if ($acc == 0) {
            $seen = $seen - rd64($p + P_WRITERS);
        } else {
            $seen = $seen - rd64($p + P_READERS);
        }
        while (rd64($p + $field) == $seen) {
            if (signal_pending()) {
                of_put($of);
                return -ERESTARTSYS;
            }
            sleep_on($p, 0);
        }
    }
    $fd = fd_install_file($of, ($flags & O_CLOEXEC) != 0, 0);
    if ($fd < 0) {
        of_put($of);
    }
    return $fd;
}

function sys_pipe2(int $ufds, int $flags): int
{
    if (($flags & ~(O_CLOEXEC | O_NONBLOCK)) != 0) {
        return -EINVAL;
    }
    if (!user_ok($ufds, 8)) {
        return -EFAULT;
    }
    $p = pipe_alloc();
    if ($p == 0) {
        return -ENFILE;
    }
    wr64($p + P_READERS, 1);
    wr64($p + P_WRITERS, 1);
    $nb = $flags & O_NONBLOCK;
    $cloexec = ($flags & O_CLOEXEC) != 0;
    $rf = of_alloc(Pipe::$ino, 0 | $nb, $p);
    $wf = of_alloc(Pipe::$ino, O_WRONLY | $nb, $p);
    if ($rf == 0 || $wf == 0) {
        if ($rf != 0) {
            of_put($rf);
        } else {
            wr64($p + P_READERS, 0);
        }
        if ($wf != 0) {
            of_put($wf);
        } else {
            wr64($p + P_WRITERS, 0);
            if ($rf == 0) {
                pipe_release($p, 0);
            }
        }
        return -ENFILE;
    }
    $r = fd_install_file($rf, $cloexec, 0);
    if ($r < 0) {
        of_put($rf);
        of_put($wf);
        return $r;
    }
    $w = fd_install_file($wf, $cloexec, 0);
    if ($w < 0) {
        fd_close($r);
        of_put($wf);
        return $w;
    }
    wr32($ufds, $r);
    wr32($ufds + 4, $w);
    return 0;
}

function pipe_read(int $p, int $buf, int $n, int $flags): int
{
    if ($n == 0) {
        return 0;
    }
    while (rd64($p + P_WPOS) == rd64($p + P_RPOS)) {
        if (rd64($p + P_WRITERS) <= 0) {
            return 0;
        }
        if (($flags & O_NONBLOCK) != 0) {
            return -EAGAIN;
        }
        if (signal_pending()) {
            return -ERESTARTSYS;
        }
        sleep_on($p, 0);
    }
    $rpos = rd64($p + P_RPOS);
    $avail = rd64($p + P_WPOS) - $rpos;
    if ($n > $avail) {
        $n = $avail;
    }
    $o = $rpos % PIPE_SIZE;
    $first = PIPE_SIZE - $o;
    if ($first > $n) {
        $first = $n;
    }
    $b = rd64($p + P_BUF);
    kmemcpy($buf, $b + $o, $first);
    kmemcpy($buf + $first, $b, $n - $first);
    wr64($p + P_RPOS, $rpos + $n);
    wake($p);
    wake(CHAN_POLL);
    return $n;
}

function pipe_write(int $p, int $buf, int $n, int $flags): int
{
    $done = 0;
    while ($done < $n) {
        if (rd64($p + P_READERS) <= 0) {
            if ($done > 0) {
                return $done;
            }
            send_signal(Sched::$cur, SIGPIPE);
            return -EPIPE;
        }
        $wpos = rd64($p + P_WPOS);
        $space = PIPE_SIZE - ($wpos - rd64($p + P_RPOS));
        if ($space == 0) {
            if (($flags & O_NONBLOCK) != 0) {
                if ($done > 0) {
                    return $done;
                }
                return -EAGAIN;
            }
            if (signal_pending()) {
                if ($done > 0) {
                    return $done;
                }
                return -ERESTARTSYS;
            }
            sleep_on($p, 0);
            continue;
        }
        $k = $n - $done;
        if ($k > $space) {
            $k = $space;
        }
        $o = $wpos % PIPE_SIZE;
        $first = PIPE_SIZE - $o;
        if ($first > $k) {
            $first = $k;
        }
        $b = rd64($p + P_BUF);
        kmemcpy($b + $o, $buf + $done, $first);
        kmemcpy($b, $buf + $done + $first, $k - $first);
        wr64($p + P_WPOS, $wpos + $k);
        $done += $k;
        wake($p);
        wake(CHAN_POLL);
    }
    return $done;
}

function pipe_readable(int $p): int
{
    return rd64($p + P_WPOS) - rd64($p + P_RPOS);
}

// ---- poll ----------------------------------------------------------------

const POLLIN = 0x1;
const POLLPRI = 0x2;
const POLLOUT = 0x4;
const POLLERR = 0x8;
const POLLHUP = 0x10;
const POLLNVAL = 0x20;
const POLLRDNORM = 0x40;
const POLLWRNORM = 0x100;

// Current readiness of $fd as poll revents bits (before masking).
function fd_poll(int $fd): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return POLLNVAL;
    }
    return of_poll($of);
}

function of_poll(int $of): int
{
    if (rd64($of + OF_KIND) != 0) {
        return kobj_poll($of);
    }
    $p = rd64($of + OF_PIPE);
    if ($p != 0) {
        $acc = rd64($of + OF_FLAGS) & O_ACCMODE;
        $r = 0;
        if ($acc != 0) {
            if (rd64($p + P_READERS) <= 0) {
                $r |= POLLERR;
            }
            if (rd64($p + P_READERS) <= 0 || pipe_readable($p) < PIPE_SIZE) {
                $r |= POLLOUT | POLLWRNORM;
            }
        }
        if ($acc != O_WRONLY) {
            if (pipe_readable($p) > 0) {
                $r |= POLLIN | POLLRDNORM;
            }
            if (rd64($p + P_WRITERS) <= 0) {
                $r |= POLLHUP;
            }
        }
        return $r;
    }
    $ino = rd64($of + OF_INO);
    if (ino_dev($ino) == DEV_TTY) {
        $r = POLLOUT | POLLWRNORM;
        if (tty_readable(Tty::$con)) {
            $r |= POLLIN | POLLRDNORM;
        }
        return $r;
    }
    return POLLIN | POLLRDNORM | POLLOUT | POLLWRNORM;
}

// $timeout_ns < 0 waits forever.
function do_poll(int $fds, int $nfds, int $timeout_ns): int
{
    if ($nfds < 0 || $nfds > NR_FDS * 4) {
        return -EINVAL;
    }
    if (!user_ok($fds, $nfds * 8)) {
        return -EFAULT;
    }
    $deadline = 0;
    if ($timeout_ns > 0) {
        $deadline = time_boot_ns() + $timeout_ns;
    }
    while (true) {
        tty_rx_poll();
        $ready = 0;
        $i = 0;
        while ($i < $nfds) {
            $e = $fds + $i * 8;
            $fd = rd32($e);
            $rev = 0;
            if ($fd < 0x80000000) {
                $want = rd16($e + 4) | POLLERR | POLLHUP | POLLNVAL;
                $rev = fd_poll($fd) & $want;
            }
            wr16($e + 6, $rev);
            if ($rev != 0) {
                $ready++;
            }
            $i++;
        }
        if ($ready > 0 || $timeout_ns == 0) {
            return $ready;
        }
        if ($deadline != 0 && time_boot_ns() >= $deadline) {
            return 0;
        }
        if (signal_pending()) {
            return -ERESTARTNOHAND;
        }
        fbcon_cursor_show();
        sleep_on(CHAN_POLL, $deadline);
    }
    return 0;
}

function sys_poll(int $fds, int $nfds, int $timeout_ms): int
{
    $t = -1;
    if ($timeout_ms >= 0 && $timeout_ms < 0x80000000) {
        $t = $timeout_ms * 1000000;
    }
    return do_poll($fds, $nfds, $t);
}

function sys_ppoll(int $fds, int $nfds, int $tsp, int $sigmask, int $size): int
{
    $t = -1;
    if ($tsp != 0) {
        if (!user_ok($tsp, 16)) {
            return -EFAULT;
        }
        $t = read_timespec($tsp);
        if ($t < 0) {
            return -EINVAL;
        }
    }
    if ($sigmask != 0) {
        if ($size != 8) {
            return -EINVAL;
        }
        $r = sigmask_swap($sigmask);
        if ($r < 0) {
            return $r;
        }
    }
    $r = do_poll($fds, $nfds, $t);
    if ($r == -ERESTARTNOHAND) {
        return -EINTR;    // the saved mask is restored after the handler
    }
    $c = Sched::$cur;
    if ($sigmask != 0 && rd64($c + T_HAVESAVED) != 0) {
        kmemcpy($c + T_MASK, $c + T_SAVEDMASK, 8);
        wr64($c + T_HAVESAVED, 0);
    }
    return $r;
}

// ---- select --------------------------------------------------------------

function fdset_test(int $set, int $fd): bool
{
    return $set != 0 && ((rd8($set + ($fd >> 3)) >> ($fd & 7)) & 1) != 0;
}

function do_select(int $nfds, int $rset, int $wset, int $eset, int $timeout_ns): int
{
    if ($nfds < 0 || $nfds > 1024) {
        return -EINVAL;
    }
    $bytes = intdiv($nfds + 63, 64) * 8;
    if (($rset != 0 && !user_ok($rset, $bytes)) || ($wset != 0 && !user_ok($wset, $bytes))
        || ($eset != 0 && !user_ok($eset, $bytes))) {
        return -EFAULT;
    }
    // Inputs are kept in a scratch page while outputs are rebuilt.
    $in = Sig::$tmp + 64;
    $z = $in + 3 * 128;
    kmemset($z, 0, 128);
    kmemcpy($in, $rset != 0 ? $rset : $z, $bytes);
    kmemcpy($in + 128, $wset != 0 ? $wset : $z, $bytes);
    kmemcpy($in + 256, $eset != 0 ? $eset : $z, $bytes);
    $deadline = 0;
    if ($timeout_ns > 0) {
        $deadline = time_boot_ns() + $timeout_ns;
    }
    while (true) {
        tty_rx_poll();
        $ready = 0;
        if ($rset != 0) {
            kmemset($rset, 0, $bytes);
        }
        if ($wset != 0) {
            kmemset($wset, 0, $bytes);
        }
        if ($eset != 0) {
            kmemset($eset, 0, $bytes);
        }
        $fd = 0;
        while ($fd < $nfds) {
            $r = fdset_test($in, $fd);
            $w = fdset_test($in + 128, $fd);
            if ($r || $w || fdset_test($in + 256, $fd)) {
                $ev = fd_poll($fd);
                if (($ev & POLLNVAL) != 0) {
                    return -EBADF;
                }
                if ($r && ($ev & (POLLIN | POLLHUP | POLLERR)) != 0) {
                    wr8($rset + ($fd >> 3), rd8($rset + ($fd >> 3)) | (1 << ($fd & 7)));
                    $ready++;
                }
                if ($w && ($ev & (POLLOUT | POLLERR)) != 0) {
                    wr8($wset + ($fd >> 3), rd8($wset + ($fd >> 3)) | (1 << ($fd & 7)));
                    $ready++;
                }
            }
            $fd++;
        }
        if ($ready > 0 || $timeout_ns == 0) {
            return $ready;
        }
        if ($deadline != 0 && time_boot_ns() >= $deadline) {
            return 0;
        }
        if (signal_pending()) {
            // Leave the caller's sets as they were.
            if ($rset != 0) {
                kmemcpy($rset, $in, $bytes);
            }
            if ($wset != 0) {
                kmemcpy($wset, $in + 128, $bytes);
            }
            if ($eset != 0) {
                kmemcpy($eset, $in + 256, $bytes);
            }
            return -ERESTARTNOHAND;
        }
        fbcon_cursor_show();
        sleep_on(CHAN_POLL, $deadline);
    }
    return 0;
}

function sys_select(int $nfds, int $r, int $w, int $e, int $tv): int
{
    $t = -1;
    if ($tv != 0) {
        if (!user_ok($tv, 16)) {
            return -EFAULT;
        }
        if (rd64($tv) < 0 || rd64($tv + 8) < 0) {
            return -EINVAL;
        }
        $t = timeval_ns($tv);
    }
    return do_select($nfds, $r, $w, $e, $t);
}

// pselect6's last argument points at { const sigset_t *ss; size_t len; }.
function sys_pselect6(int $nfds, int $r, int $w, int $e, int $tsp, int $sig): int
{
    $t = -1;
    if ($tsp != 0) {
        if (!user_ok($tsp, 16)) {
            return -EFAULT;
        }
        $t = read_timespec($tsp);
        if ($t < 0) {
            return -EINVAL;
        }
    }
    $masked = false;
    if ($sig != 0) {
        if (!user_ok($sig, 16)) {
            return -EFAULT;
        }
        $ss = rd64($sig);
        if ($ss != 0) {
            if (rd64($sig + 8) != 8) {
                return -EINVAL;
            }
            $rr = sigmask_swap($ss);
            if ($rr < 0) {
                return $rr;
            }
            $masked = true;
        }
    }
    $res = do_select($nfds, $r, $w, $e, $t);
    if ($res == -ERESTARTNOHAND) {
        return -EINTR;
    }
    $c = Sched::$cur;
    if ($masked && rd64($c + T_HAVESAVED) != 0) {
        kmemcpy($c + T_MASK, $c + T_SAVEDMASK, 8);
        wr64($c + T_HAVESAVED, 0);
    }
    return $res;
}
