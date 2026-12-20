<?php
// The console TTY (COM1 + framebuffer + PS/2 keyboard), with a real termios state so programs can switch
// between canonical (line-edited) and raw input the way they do on Linux.
//
// struct termios (kernel ABI, 36 bytes): c_iflag @0, c_oflag @4,
// c_cflag @8, c_lflag @12, c_line @16, c_cc[19] @17.

const TCGETS = 0x5401;
const TCSETS = 0x5402;
const TCSETSW = 0x5403;
const TCSETSF = 0x5404;
const TIOCGPGRP = 0x540F;
const TIOCSPGRP = 0x5410;
const TIOCGWINSZ = 0x5413;
const TIOCSWINSZ = 0x5414;
const FIONREAD = 0x541B;
// Virtual terminal ioctls. The console is VT 1 (framebuffer text console
// plus keyboard) and the only one: there is no /dev/ttyN to switch to.
const VT_OPENQRY = 0x5600;
const VT_GETSTATE = 0x5603;
// termios2 variants (glibc >= 2.42 uses these): struct termios + c_ispeed
// and c_ospeed, 44 bytes.
const TCGETS2 = 0x802C542A;
const TCSETS2 = 0x402C542B;
const TCSETSW2 = 0x402C542C;
const TCSETSF2 = 0x402C542D;

const ICRNL = 0x100;
const INLCR = 0x40;
const IGNCR = 0x80;
const OPOST = 0x1;
const ONLCR = 0x4;
const ISIG = 0x1;
const ICANON = 0x2;
const ECHO = 0x8;
const ECHOE = 0x10;

const VINTR = 0;
const VERASE = 2;
const VKILL = 3;
const VEOF = 4;
const VTIME = 5;
const VMIN = 6;

final class Tty
{
    public static int $termios = 0;
    public static int $ibuf = 0;     // input ring (PAGE bytes)
    public static int $ihead = 0;    // bytes received (total)
    public static int $itail = 0;    // bytes consumed (total)
    public static int $ilim = 0;     // canonical: end of the last complete line
    public static int $eofs = 0;     // pending ^D on an empty line
    public static int $rows = 25;
    public static int $cols = 80;
    public static int $sid = 0;      // session it is the controlling tty of
    public static int $pgrp = 0;     // foreground process group
}

const TCSBRK = 0x5409;
const TCXONC = 0x540A;
const TCFLSH = 0x540B;
const TIOCSCTTY = 0x540E;
const TIOCOUTQ = 0x5411;
const TIOCNOTTY = 0x5422;
const TIOCGSID = 0x5429;
const FIONBIO = 0x5421;
const NOFLSH = 0x80;
const ECHOCTL = 0x200;
const IXON = 0x400;
const VQUIT = 1;
const VSUSP = 10;
const VWERASE = 14;
const VEOL = 11;

function tty_init(): void
{
    $t = kpage_alloc(1);
    Tty::$termios = $t;
    Tty::$ibuf = kpage_alloc(1);
    wr32($t + 0, ICRNL | 0x400 | 0x2000);            // ICRNL IXON IMAXBEL
    wr32($t + 4, OPOST | ONLCR);
    wr32($t + 8, 0xBF);                              // B38400 CS8 CREAD HUPCL
    wr32($t + 12, ISIG | ICANON | ECHO | ECHOE | 0x20 | 0x200 | 0x800 | 0x8000); // +ECHOK ECHOCTL ECHOKE IEXTEN
    $cc = $t + 17;
    wr8($cc + VINTR, 3);
    wr8($cc + VQUIT, 28);
    wr8($cc + VERASE, 127);
    wr8($cc + VKILL, 21);
    wr8($cc + VEOF, 4);
    wr8($cc + VTIME, 0);
    wr8($cc + VMIN, 1);
    wr8($cc + 8, 17);    // VSTART
    wr8($cc + 9, 19);    // VSTOP
    wr8($cc + VSUSP, 26);
    wr8($cc + 12, 18);   // VREPRINT
    wr8($cc + 13, 15);   // VDISCARD
    wr8($cc + VWERASE, 23);
    wr8($cc + 15, 22);   // VLNEXT
}

function tty_flag(int $off, int $bit): bool
{
    return (rd32(Tty::$termios + $off) & $bit) != 0;
}

function tty_cc(int $i): int
{
    return rd8(Tty::$termios + 17 + $i);
}

function tty_canon(): bool
{
    return tty_flag(12, ICANON);
}

function tty_out(int $c): void
{
    if ($c == 10 && tty_flag(4, OPOST) && tty_flag(4, ONLCR)) {
        con_raw(13);
    }
    con_raw($c);
}

function tty_write(int $buf, int $n): int
{
    $i = 0;
    while ($i < $n) {
        tty_out(rd8($buf + $i));
        $i++;
    }
    return $n;
}

// ---- receive side (the line discipline) ------------------------------------
// Runs as input arrives (from the keyboard/serial interrupts, the timer, or
// a reader): echo, line editing and ^C/^Z/^\ happen here, like n_tty.

function tty_echo(int $c): void
{
    if (!tty_flag(12, ECHO)) {
        if ($c == 10 && tty_flag(12, 0x40)) {   // ECHONL
            tty_out(10);
        }
        return;
    }
    if ($c < 32 && $c != 10 && $c != 9 && tty_flag(12, ECHOCTL)) {
        tty_out(94);      // ^X
        tty_out($c + 64);
        return;
    }
    tty_out($c);
}

function tty_rub(): void
{
    if (Tty::$ihead <= Tty::$ilim) {
        return;
    }
    Tty::$ihead = Tty::$ihead - 1;
    $c = rd8(Tty::$ibuf + (Tty::$ihead & (PAGE - 1)));
    if (tty_flag(12, ECHO) && tty_flag(12, ECHOE)) {
        $w = 1;
        if ($c < 32 && $c != 9 && tty_flag(12, ECHOCTL)) {
            $w = 2;
        }
        while ($w > 0) {
            tty_out(8);
            tty_out(32);
            tty_out(8);
            $w--;
        }
    }
}

function tty_put(int $c): void
{
    if (Tty::$ihead - Tty::$itail >= PAGE - 1) {
        return;   // full: drop (IMAXBEL would beep)
    }
    wr8(Tty::$ibuf + (Tty::$ihead & (PAGE - 1)), $c);
    Tty::$ihead = Tty::$ihead + 1;
}

function tty_flush_input(): void
{
    Tty::$ihead = Tty::$itail;
    Tty::$ilim = Tty::$itail;
    Tty::$eofs = 0;
}

function tty_isig(int $c, int $sig): void
{
    if (!tty_flag(12, NOFLSH)) {
        tty_flush_input();
    }
    tty_echo($c);
    if (Tty::$pgrp > 0) {
        kill_pgrp(Tty::$pgrp, $sig);
    }
}

function tty_receive(int $c): void
{
    if ($c == 13) {
        if (tty_flag(0, IGNCR)) {
            return;
        }
        if (tty_flag(0, ICRNL)) {
            $c = 10;
        }
    } else if ($c == 10 && tty_flag(0, INLCR)) {
        $c = 13;
    }
    if ($c != 0 && tty_flag(12, ISIG)) {
        if ($c == tty_cc(VINTR)) {
            tty_isig($c, SIGINT);
            return;
        }
        if ($c == tty_cc(VQUIT)) {
            tty_isig($c, SIGQUIT);
            return;
        }
        if ($c == tty_cc(VSUSP)) {
            tty_isig($c, SIGTSTP);
            return;
        }
    }
    if (tty_flag(0, IXON) && ($c == 17 || $c == 19)) {
        return;   // XON/XOFF: output is never actually stopped
    }
    if (!tty_canon()) {
        tty_put($c);
        Tty::$ilim = Tty::$ihead;
        tty_echo($c);
        return;
    }
    if ($c != 0 && ($c == tty_cc(VERASE) || $c == 8)) {
        tty_rub();
        return;
    }
    if ($c != 0 && $c == tty_cc(VKILL)) {
        while (Tty::$ihead > Tty::$ilim) {
            tty_rub();
        }
        return;
    }
    if ($c != 0 && $c == tty_cc(VWERASE) && tty_flag(12, 0x8000)) {
        while (Tty::$ihead > Tty::$ilim && rd8(Tty::$ibuf + ((Tty::$ihead - 1) & (PAGE - 1))) == 32) {
            tty_rub();
        }
        while (Tty::$ihead > Tty::$ilim && rd8(Tty::$ibuf + ((Tty::$ihead - 1) & (PAGE - 1))) != 32) {
            tty_rub();
        }
        return;
    }
    if ($c != 0 && $c == tty_cc(VEOF)) {
        if (Tty::$ihead == Tty::$ilim) {
            Tty::$eofs = Tty::$eofs + 1;
        }
        Tty::$ilim = Tty::$ihead;
        return;
    }
    tty_put($c);
    tty_echo($c);
    if ($c == 10 || ($c != 0 && $c == tty_cc(VEOL))) {
        Tty::$ilim = Tty::$ihead;
    }
}

// Pull everything the keyboard and COM1 have into the line discipline.
function tty_rx_poll(): void
{
    kbd_poll();
    $n = 0;
    while (serial_has_data() && $n < 256) {
        con_inject(inb(COM1));
        $n++;
    }
    if (Kbd::$head == Kbd::$tail) {
        return;
    }
    while (Kbd::$head != Kbd::$tail) {
        $c = rd8(Kbd::$q + Kbd::$tail);
        Kbd::$tail = (Kbd::$tail + 1) & 255;
        tty_receive($c);
    }
    wake(CHAN_TTY);
    wake(CHAN_POLL);
}

function tty_readable(): bool
{
    if (tty_canon()) {
        return Tty::$ilim > Tty::$itail || Tty::$eofs > 0;
    }
    return Tty::$ihead > Tty::$itail;
}

// ---- controlling terminal and job control ------------------------------------

function tty_is_ctty(int $t): bool
{
    return rd64($t + T_CTTY) != 0 && Tty::$sid != 0 && rd64($t + T_SID) == Tty::$sid;
}

// Attach the console as controlling tty of the caller's session, if the
// caller is a session leader without one and the console is free.
function tty_open_ctty(): void
{
    $t = Sched::$cur;
    if ($t == 0 || rd64($t + T_SID) != rd64($t + T_PID) || rd64($t + T_CTTY) != 0 || Tty::$sid != 0) {
        return;
    }
    tty_attach($t);
}

function tty_attach(int $t): void
{
    Tty::$sid = rd64($t + T_SID);
    Tty::$pgrp = rd64($t + T_PGID);
    wr64($t + T_CTTY, 1);
}

// The session leader went away (or gave up the tty): hang up.
function tty_session_end(int $sid): void
{
    if (Tty::$sid != $sid) {
        return;
    }
    if (Tty::$pgrp > 0) {
        kill_pgrp(Tty::$pgrp, SIGHUP);
        kill_pgrp(Tty::$pgrp, SIGCONT);
    }
    Tty::$sid = 0;
    Tty::$pgrp = 0;
    $i = 0;
    while ($i < NR_TASKS) {
        $t = task_rec($i);
        if (rd64($t + T_STATE) != TASK_FREE && rd64($t + T_SID) == $sid) {
            wr64($t + T_CTTY, 0);
        }
        $i++;
    }
}

function sig_blocked_or_ignored(int $t, int $sig): bool
{
    return sigbit($t + T_MASK, $sig) || rd64(sigact($t, $sig)) == SIG_IGN;
}

// Background reads from the controlling tty get SIGTTIN.
function tty_check_bg(int $sig): int
{
    $t = Sched::$cur;
    if (!tty_is_ctty($t) || rd64($t + T_PGID) == Tty::$pgrp) {
        return 0;
    }
    if (sig_blocked_or_ignored($t, $sig)) {
        if ($sig == SIGTTIN) {
            return -EIO;
        }
        return 0;
    }
    kill_pgrp(rd64($t + T_PGID), $sig);
    return -ERESTARTSYS;
}

// ---- reading -----------------------------------------------------------------

function tty_read(int $buf, int $n, int $flags): int
{
    if ($n == 0) {
        return 0;
    }
    $r = tty_check_bg(SIGTTIN);
    if ($r < 0) {
        return $r;
    }
    $deadline = 0;
    while (true) {
        tty_rx_poll();
        if (tty_canon()) {
            if (Tty::$ilim > Tty::$itail) {
                // At most one line per read.
                $got = 0;
                while ($got < $n && Tty::$itail < Tty::$ilim) {
                    $c = rd8(Tty::$ibuf + (Tty::$itail & (PAGE - 1)));
                    Tty::$itail = Tty::$itail + 1;
                    wr8($buf + $got, $c);
                    $got++;
                    if ($c == 10) {
                        break;
                    }
                }
                return $got;
            }
            if (Tty::$eofs > 0) {
                Tty::$eofs = Tty::$eofs - 1;
                return 0;
            }
        } else {
            $vmin = tty_cc(VMIN);
            $vtime = tty_cc(VTIME);
            $avail = Tty::$ihead - Tty::$itail;
            $need = $vmin;
            if ($need > $n) {
                $need = $n;
            }
            if ($avail > 0 && ($avail >= $need || $vtime > 0)) {
                if ($avail > $n) {
                    $avail = $n;
                }
                $i = 0;
                while ($i < $avail) {
                    wr8($buf + $i, rd8(Tty::$ibuf + (Tty::$itail & (PAGE - 1))));
                    Tty::$itail = Tty::$itail + 1;
                    $i++;
                }
                Tty::$ilim = Tty::$ihead;
                return $avail;
            }
            if ($vmin == 0) {
                if ($vtime == 0) {
                    return 0;
                }
                if ($deadline == 0) {
                    $deadline = time_boot_ns() + $vtime * 100000000;
                } else if (time_boot_ns() >= $deadline) {
                    return 0;
                }
            }
        }
        if (($flags & O_NONBLOCK) != 0) {
            return -EAGAIN;
        }
        if (signal_pending()) {
            return -ERESTARTSYS;
        }
        fbcon_cursor_show();
        sleep_on(CHAN_TTY, $deadline);
    }
    return 0;
}

function tty_set_termios(int $src, int $req_flush): void
{
    $was = tty_canon();
    kmemcpy(Tty::$termios, $src, 36);
    if ($req_flush) {
        tty_flush_input();
    }
    if ($was && !tty_canon()) {
        Tty::$ilim = Tty::$ihead;   // a partial line becomes readable
    }
}

function tty_ioctl(int $req, int $arg): int
{
    $t = Sched::$cur;
    if ($req == TCGETS2) {
        if (!user_ok($arg, 44)) {
            return -EFAULT;
        }
        kmemcpy($arg, Tty::$termios, 36);
        wr32($arg + 36, 38400);
        wr32($arg + 40, 38400);
        return 0;
    }
    if ($req == TCGETS) {
        if (!user_ok($arg, 36)) {
            return -EFAULT;
        }
        kmemcpy($arg, Tty::$termios, 36);
        return 0;
    }
    if ($req == TCSETS || $req == TCSETSW || $req == TCSETSF || $req == TCSETS2 || $req == TCSETSW2 || $req == TCSETSF2) {
        if (!user_ok($arg, 36)) {
            return -EFAULT;
        }
        $r = tty_check_bg(SIGTTOU);
        if ($r < 0) {
            return $r;
        }
        tty_set_termios($arg, $req == TCSETSF || $req == TCSETSF2 ? 1 : 0);
        return 0;
    }
    if ($req == VT_OPENQRY) {
        // First free VT: none, as on Linux once every console is in use.
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr32($arg, 0xFFFFFFFF);
        return 0;
    }
    if ($req == VT_GETSTATE) {
        // struct vt_stat { u16 v_active, v_signal, v_state }
        if (!user_ok($arg, 6)) {
            return -EFAULT;
        }
        wr16($arg, 1);
        wr16($arg + 2, 0);
        wr16($arg + 4, 2);
        return 0;
    }
    if ($req == TIOCGWINSZ) {
        if (!user_ok($arg, 8)) {
            return -EFAULT;
        }
        wr16($arg, Tty::$rows);
        wr16($arg + 2, Tty::$cols);
        wr16($arg + 4, 0);
        wr16($arg + 6, 0);
        return 0;
    }
    if ($req == TIOCSWINSZ) {
        if (!user_ok($arg, 8)) {
            return -EFAULT;
        }
        if (rd16($arg) != Tty::$rows || rd16($arg + 2) != Tty::$cols) {
            Tty::$rows = rd16($arg);
            Tty::$cols = rd16($arg + 2);
            if (Tty::$pgrp > 0) {
                kill_pgrp(Tty::$pgrp, SIGWINCH);
            }
        }
        return 0;
    }
    if ($req == TIOCGPGRP) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        if (!tty_is_ctty($t)) {
            return -ENOTTY;
        }
        wr32($arg, Tty::$pgrp);
        return 0;
    }
    if ($req == TIOCSPGRP) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        if (!tty_is_ctty($t)) {
            return -ENOTTY;
        }
        $pg = rd32($arg);
        if ($pg <= 0 || $pg >= 0x80000000) {
            return -EINVAL;
        }
        $r = tty_check_bg(SIGTTOU);
        if ($r < 0) {
            return $r;
        }
        Tty::$pgrp = $pg;
        return 0;
    }
    if ($req == TIOCGSID) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        if (!tty_is_ctty($t)) {
            return -ENOTTY;
        }
        wr32($arg, Tty::$sid);
        return 0;
    }
    if ($req == TIOCSCTTY) {
        if (tty_is_ctty($t)) {
            return 0;
        }
        if (rd64($t + T_SID) != rd64($t + T_PID) || rd64($t + T_CTTY) != 0) {
            return -EPERM;
        }
        if (Tty::$sid != 0) {
            if ($arg != 1) {
                return -EPERM;
            }
            tty_session_end(Tty::$sid);   // steal (we're root)
        }
        tty_attach($t);
        return 0;
    }
    if ($req == TIOCNOTTY) {
        if (!tty_is_ctty($t)) {
            return -ENOTTY;
        }
        if (rd64($t + T_SID) == rd64($t + T_PID)) {
            tty_session_end(Tty::$sid);
        } else {
            wr64($t + T_CTTY, 0);
        }
        return 0;
    }
    if ($req == FIONREAD) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        tty_rx_poll();
        $n = Tty::$ihead - Tty::$itail;
        if (tty_canon()) {
            $n = Tty::$ilim - Tty::$itail;
        }
        wr32($arg, $n);
        return 0;
    }
    if ($req == TCFLSH) {
        if ($arg == 0 || $arg == 2) {
            tty_flush_input();
        }
        return 0;
    }
    if ($req == TIOCOUTQ) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr32($arg, 0);
        return 0;
    }
    if ($req == TCSBRK || $req == TCXONC || $req == 0x5427 || $req == 0x5428) {
        return 0;      // drain / flow control / break: nothing buffered
    }
    return -ENOTTY;
}

// ---- randomness ------------------------------------------------------
// Not cryptographic: a xorshift generator seeded from the TSC (and RDRAND
// when the CPU has it).

final class Rng
{
    public static int $s = 0x0545F4914F6CDD1D;
}

function random_init(): void
{
    $seed = rdtsc() ^ (Clock::$epoch0 << 20);
    Rng::$s = Rng::$s ^ $seed;
    if (Rng::$s == 0) {
        Rng::$s = 1;
    }
}

function random_next(): int
{
    $x = Rng::$s ^ (rdtsc() & 0xFF);
    $x ^= $x << 13;
    $x ^= $x >> 7;
    $x ^= $x << 17;
    if ($x == 0) {
        $x = 1;
    }
    Rng::$s = $x;
    return $x;
}

function random_fill(int $buf, int $n): void
{
    $i = 0;
    while ($i < $n) {
        $x = random_next();
        $k = 0;
        while ($k < 7 && $i < $n) {
            wr8($buf + $i, ($x >> ($k * 8)) & 0xFF);
            $k++;
            $i++;
        }
    }
}

// Stir bytes into the generator state (writes to /dev/random, seeds).
function random_mix(int $buf, int $n): void
{
    $i = 0;
    while ($i < $n) {
        Rng::$s = Rng::$s ^ (rd8($buf + $i) << (($i % 7) * 8));
        random_next();
        $i++;
    }
}

// The <linux/random.h> ioctls. The pool is always reported full: there is
// one generator, and it never blocks.
const RNDGETENTCNT = 0x80045200;
const RNDADDTOENTCNT = 0x40045201;
const RNDADDENTROPY = 0x40085203;
const RNDZAPENTCNT = 0x5204;
const RNDCLEARPOOL = 0x5206;
const RNDRESEEDCRNG = 0x5207;

function random_ioctl(int $req, int $arg): int
{
    if ($req == RNDGETENTCNT) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr32($arg, 256);
        return 0;
    }
    if ($req == RNDADDENTROPY) {
        // struct rand_pool_info { int entropy_count; int buf_size; __u32 buf[]; }
        if (!user_ok($arg, 8)) {
            return -EFAULT;
        }
        $size = s32(rd32($arg + 4));
        if (s32(rd32($arg)) < 0 || $size < 0) {
            return -EINVAL;
        }
        if (!user_ok($arg + 8, $size)) {
            return -EFAULT;
        }
        random_mix($arg + 8, $size);
        return 0;
    }
    if ($req == RNDADDTOENTCNT) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        return 0;
    }
    if ($req == RNDZAPENTCNT || $req == RNDCLEARPOOL || $req == RNDRESEEDCRNG) {
        return 0;
    }
    return -ENOTTY;
}

