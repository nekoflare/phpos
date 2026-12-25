<?php
// Terminals: the console (COM1 + framebuffer + PS/2 keyboard) and Unix98
// pseudo-terminals (/dev/ptmx + /dev/pts/N). Each is a tty record with
// its own termios, input ring and job-control state, and they all share
// one line discipline (canonical/raw input, echo, ^C/^Z/^\), like n_tty.
//
// struct termios (kernel ABI, 36 bytes): c_iflag @0, c_oflag @4,
// c_cflag @8, c_lflag @12, c_line @16, c_cc[19] @17.
//
// A pty is one record shared by both ends. The master writes into the
// input ring through the line discipline, so echo and signals happen as
// on Linux; the slave's output (after OPOST processing) goes to an output
// ring that the master reads. termios ioctls on the master act on the
// slave, as on Linux.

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

const TCSBRK = 0x5409;
const TCXONC = 0x540A;
const TCFLSH = 0x540B;
const TIOCSCTTY = 0x540E;
const TIOCOUTQ = 0x5411;
const TIOCPKT = 0x5420;
const FIONBIO = 0x5421;
const TIOCNOTTY = 0x5422;
const TIOCGSID = 0x5429;
const TIOCGPTN = 0x80045430;
const TIOCSPTLCK = 0x40045431;
const TIOCGDEV = 0x80045432;
const TIOCSIG = 0x40045436;
const TIOCVHANGUP = 0x5437;
const TIOCGPKT = 0x80045438;
const TIOCGPTLCK = 0x80045439;
const TIOCGPTPEER = 0x5441;

const ICRNL = 0x100;
const INLCR = 0x40;
const IGNCR = 0x80;
const IXON = 0x400;
const OPOST = 0x1;
const ONLCR = 0x4;
const ISIG = 0x1;
const ICANON = 0x2;
const ECHO = 0x8;
const ECHOE = 0x10;
const ECHONL = 0x40;
const NOFLSH = 0x80;
const ECHOCTL = 0x200;
const IEXTEN = 0x8000;

const VINTR = 0;
const VQUIT = 1;
const VERASE = 2;
const VKILL = 3;
const VEOF = 4;
const VTIME = 5;
const VMIN = 6;
const VSUSP = 10;
const VEOL = 11;
const VWERASE = 14;

const PTY_MAJOR = 136;
const NR_PTYS = 64;

// tty record (one page). Rings are a page each, indexed by running totals.
const TY_TERMIOS = 0;     // struct termios, 36 bytes
const TY_IBUF = 64;       // input ring (what the reader of the tty gets)
const TY_IHEAD = 72;      // bytes received (total)
const TY_ITAIL = 80;      // bytes consumed (total)
const TY_ILIM = 88;       // canonical: end of the last complete line
const TY_EOFS = 96;       // pending ^D on an empty line
const TY_ROWS = 104;      // struct winsize
const TY_COLS = 112;
const TY_XPIX = 120;
const TY_YPIX = 128;
const TY_SID = 136;       // session it is the controlling tty of
const TY_PGRP = 144;      // foreground process group
const TY_INDEX = 152;     // pty number, -1 for the console
const TY_OBUF = 160;      // pty: output ring (slave -> master)
const TY_OHEAD = 168;
const TY_OTAIL = 176;
const TY_MASTER = 184;    // pty: master is open
const TY_SLAVES = 192;    // pty: open slave files
const TY_LOCKED = 200;    // pty: TIOCSPTLCK
const TY_INO = 208;       // pty: the /dev/pts/N inode
const TY_PKT = 216;       // pty: TIOCPKT mode
const TY_HUP = 224;       // pty: the master went away (slave is hung up)
const TY_SCLOSED = 232;   // pty: the slave was opened and every slave closed since

final class Tty
{
    public static int $con = 0;      // the console's record
    public static int $ptys = 0;     // NR_PTYS record pointers (0 = free)
    public static int $rows = 25;    // console size (fbcon sets it before tty_init)
    public static int $cols = 80;
}

function tty_std_termios(int $ty): void
{
    $t = $ty + TY_TERMIOS;
    wr32($t + 0, ICRNL | IXON | 0x2000);            // ICRNL IXON IMAXBEL
    wr32($t + 4, OPOST | ONLCR);
    wr32($t + 8, 0xBF);                              // B38400 CS8 CREAD HUPCL
    wr32($t + 12, ISIG | ICANON | ECHO | ECHOE | 0x20 | ECHOCTL | 0x800 | IEXTEN); // +ECHOK ECHOKE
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

function tty_init(): void
{
    $ty = kpage_alloc(1);
    kmemset($ty, 0, PAGE);
    wr64($ty + TY_IBUF, kpage_alloc(1));
    wr64($ty + TY_ROWS, Tty::$rows);
    wr64($ty + TY_COLS, Tty::$cols);
    wr64($ty + TY_INDEX, -1);
    tty_std_termios($ty);
    Tty::$con = $ty;
    Tty::$ptys = kpage_alloc(1);
    kmemset(Tty::$ptys, 0, PAGE);
}

function tty_is_pty(int $ty): bool
{
    return $ty != Tty::$con;
}

function tty_flag(int $ty, int $off, int $bit): bool
{
    return (rd32($ty + TY_TERMIOS + $off) & $bit) != 0;
}

function tty_cc(int $ty, int $i): int
{
    return rd8($ty + TY_TERMIOS + 17 + $i);
}

function tty_canon(int $ty): bool
{
    return tty_flag($ty, 12, ICANON);
}

// ---- output --------------------------------------------------------------

function pty_ospace(int $ty): int
{
    return PAGE - (rd64($ty + TY_OHEAD) - rd64($ty + TY_OTAIL));
}

function tty_emit(int $ty, int $c): void
{
    if (!tty_is_pty($ty)) {
        con_raw($c);
        return;
    }
    if (pty_ospace($ty) <= 0) {
        return;   // full: echo is dropped (writers wait for room first)
    }
    $h = rd64($ty + TY_OHEAD);
    wr8(rd64($ty + TY_OBUF) + ($h & (PAGE - 1)), $c);
    wr64($ty + TY_OHEAD, $h + 1);
}

function tty_out(int $ty, int $c): void
{
    if ($c == 10 && tty_flag($ty, 4, OPOST) && tty_flag($ty, 4, ONLCR)) {
        tty_emit($ty, 13);
    }
    tty_emit($ty, $c);
}

function tty_write(int $ty, int $buf, int $n, bool $nonblock): int
{
    if (!tty_is_pty($ty)) {
        $i = 0;
        while ($i < $n) {
            tty_out($ty, rd8($buf + $i));
            $i++;
        }
        return $n;
    }
    $i = 0;
    while ($i < $n) {
        if (rd64($ty + TY_HUP) != 0) {
            return $i > 0 ? $i : -EIO;
        }
        if (pty_ospace($ty) < 2) {     // room for a byte plus an ONLCR CR
            wake(CHAN_POLL);
            $r = kwait($nonblock);
            if ($r < 0) {
                return $i > 0 ? $i : $r;
            }
            continue;
        }
        tty_out($ty, rd8($buf + $i));
        $i++;
    }
    wake(CHAN_POLL);
    return $n;
}

// ---- receive side (the line discipline) ------------------------------------
// Runs as input arrives (from the keyboard/serial interrupts, the timer, a
// reader, or a pty master's write): echo, line editing and signals.

function tty_echo(int $ty, int $c): void
{
    if (!tty_flag($ty, 12, ECHO)) {
        if ($c == 10 && tty_flag($ty, 12, ECHONL)) {
            tty_out($ty, 10);
        }
        return;
    }
    if ($c < 32 && $c != 10 && $c != 9 && tty_flag($ty, 12, ECHOCTL)) {
        tty_out($ty, 94);      // ^X
        tty_out($ty, $c + 64);
        return;
    }
    tty_out($ty, $c);
}

function tty_ibyte(int $ty, int $pos): int
{
    return rd8(rd64($ty + TY_IBUF) + ($pos & (PAGE - 1)));
}

function tty_rub(int $ty): void
{
    $h = rd64($ty + TY_IHEAD);
    if ($h <= rd64($ty + TY_ILIM)) {
        return;
    }
    $h--;
    wr64($ty + TY_IHEAD, $h);
    $c = tty_ibyte($ty, $h);
    if (tty_flag($ty, 12, ECHO) && tty_flag($ty, 12, ECHOE)) {
        $w = 1;
        if ($c < 32 && $c != 9 && tty_flag($ty, 12, ECHOCTL)) {
            $w = 2;
        }
        while ($w > 0) {
            tty_out($ty, 8);
            tty_out($ty, 32);
            tty_out($ty, 8);
            $w--;
        }
    }
}

function tty_ifull(int $ty): bool
{
    return rd64($ty + TY_IHEAD) - rd64($ty + TY_ITAIL) >= PAGE - 1;
}

function tty_put(int $ty, int $c): void
{
    if (tty_ifull($ty)) {
        return;   // full: drop (IMAXBEL would beep)
    }
    $h = rd64($ty + TY_IHEAD);
    wr8(rd64($ty + TY_IBUF) + ($h & (PAGE - 1)), $c);
    wr64($ty + TY_IHEAD, $h + 1);
}

function tty_flush_input(int $ty): void
{
    $t = rd64($ty + TY_ITAIL);
    wr64($ty + TY_IHEAD, $t);
    wr64($ty + TY_ILIM, $t);
    wr64($ty + TY_EOFS, 0);
}

function tty_flush_output(int $ty): void
{
    if (tty_is_pty($ty)) {
        wr64($ty + TY_OTAIL, rd64($ty + TY_OHEAD));
    }
}

function tty_isig(int $ty, int $c, int $sig): void
{
    if (!tty_flag($ty, 12, NOFLSH)) {
        tty_flush_input($ty);
    }
    tty_echo($ty, $c);
    $pg = rd64($ty + TY_PGRP);
    if ($pg > 0) {
        kill_pgrp($pg, $sig);
    }
}

function tty_receive(int $ty, int $c): void
{
    if ($c == 13) {
        if (tty_flag($ty, 0, IGNCR)) {
            return;
        }
        if (tty_flag($ty, 0, ICRNL)) {
            $c = 10;
        }
    } else if ($c == 10 && tty_flag($ty, 0, INLCR)) {
        $c = 13;
    }
    if ($c != 0 && tty_flag($ty, 12, ISIG)) {
        if ($c == tty_cc($ty, VINTR)) {
            tty_isig($ty, $c, SIGINT);
            return;
        }
        if ($c == tty_cc($ty, VQUIT)) {
            tty_isig($ty, $c, SIGQUIT);
            return;
        }
        if ($c == tty_cc($ty, VSUSP)) {
            tty_isig($ty, $c, SIGTSTP);
            return;
        }
    }
    if (tty_flag($ty, 0, IXON) && ($c == 17 || $c == 19)) {
        return;   // XON/XOFF: output is never actually stopped
    }
    if (!tty_canon($ty)) {
        tty_put($ty, $c);
        wr64($ty + TY_ILIM, rd64($ty + TY_IHEAD));
        tty_echo($ty, $c);
        return;
    }
    if ($c != 0 && ($c == tty_cc($ty, VERASE) || $c == 8)) {
        tty_rub($ty);
        return;
    }
    if ($c != 0 && $c == tty_cc($ty, VKILL)) {
        while (rd64($ty + TY_IHEAD) > rd64($ty + TY_ILIM)) {
            tty_rub($ty);
        }
        return;
    }
    if ($c != 0 && $c == tty_cc($ty, VWERASE) && tty_flag($ty, 12, IEXTEN)) {
        while (rd64($ty + TY_IHEAD) > rd64($ty + TY_ILIM) && tty_ibyte($ty, rd64($ty + TY_IHEAD) - 1) == 32) {
            tty_rub($ty);
        }
        while (rd64($ty + TY_IHEAD) > rd64($ty + TY_ILIM) && tty_ibyte($ty, rd64($ty + TY_IHEAD) - 1) != 32) {
            tty_rub($ty);
        }
        return;
    }
    if ($c != 0 && $c == tty_cc($ty, VEOF)) {
        if (rd64($ty + TY_IHEAD) == rd64($ty + TY_ILIM)) {
            wr64($ty + TY_EOFS, rd64($ty + TY_EOFS) + 1);
        }
        wr64($ty + TY_ILIM, rd64($ty + TY_IHEAD));
        return;
    }
    tty_put($ty, $c);
    tty_echo($ty, $c);
    if ($c == 10 || ($c != 0 && $c == tty_cc($ty, VEOL))) {
        wr64($ty + TY_ILIM, rd64($ty + TY_IHEAD));
    }
}

// Pull everything the keyboard and COM1 have into the console's line
// discipline.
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
        tty_receive(Tty::$con, $c);
    }
    wake(CHAN_TTY);
    wake(CHAN_POLL);
}

function tty_readable(int $ty): bool
{
    if (rd64($ty + TY_HUP) != 0) {
        return true;
    }
    if (tty_canon($ty)) {
        return rd64($ty + TY_ILIM) > rd64($ty + TY_ITAIL) || rd64($ty + TY_EOFS) > 0;
    }
    return rd64($ty + TY_IHEAD) > rd64($ty + TY_ITAIL);
}

// ---- controlling terminal and job control ------------------------------------
// T_CTTY holds the record of a task's controlling tty (0 = none).

function tty_ctty(int $t): int
{
    $ty = rd64($t + T_CTTY);
    if ($ty == 0 || rd64($ty + TY_SID) == 0 || rd64($t + T_SID) != rd64($ty + TY_SID)) {
        return 0;
    }
    return $ty;
}

function tty_is_ctty(int $t, int $ty): bool
{
    return $ty != 0 && tty_ctty($t) == $ty;
}

// Attach $ty as controlling tty of the caller's session, if the caller is
// a session leader without one and the tty is free.
function tty_open_ctty(int $ty): void
{
    $t = Sched::$cur;
    if ($t == 0 || rd64($t + T_SID) != rd64($t + T_PID) || rd64($t + T_CTTY) != 0 || rd64($ty + TY_SID) != 0) {
        return;
    }
    if (rd64($ty + TY_HUP) != 0) {
        return;
    }
    tty_attach($t, $ty);
}

function tty_attach(int $t, int $ty): void
{
    wr64($ty + TY_SID, rd64($t + T_SID));
    wr64($ty + TY_PGRP, rd64($t + T_PGID));
    wr64($t + T_CTTY, $ty);
}

// Detach $ty from its session. With $leader (a hangup), the session
// leader gets SIGHUP too, as on Linux.
function tty_disassoc(int $ty, bool $leader): void
{
    $sid = rd64($ty + TY_SID);
    $pg = rd64($ty + TY_PGRP);
    if ($sid != 0) {
        if ($leader) {
            $l = task_by_pid($sid);
            if ($l != 0 && rd64($l + T_STATE) != TASK_ZOMBIE && rd64($l + T_PGID) != $pg) {
                send_signal($l, SIGHUP);
                send_signal($l, SIGCONT);
            }
        }
        if ($pg > 0) {
            kill_pgrp($pg, SIGHUP);
            kill_pgrp($pg, SIGCONT);
        }
    }
    wr64($ty + TY_SID, 0);
    wr64($ty + TY_PGRP, 0);
    $i = 0;
    while ($i < NR_TASKS) {
        $t = task_rec($i);
        if (rd64($t + T_STATE) != TASK_FREE && rd64($t + T_CTTY) == $ty) {
            wr64($t + T_CTTY, 0);
        }
        $i++;
    }
}

// The session leader went away: hang up its terminal.
function tty_session_end(int $sid): void
{
    if (rd64(Tty::$con + TY_SID) == $sid) {
        tty_disassoc(Tty::$con, false);
    }
    $i = 0;
    while ($i < NR_PTYS) {
        $ty = rd64(Tty::$ptys + $i * 8);
        if ($ty != 0 && rd64($ty + TY_SID) == $sid) {
            tty_disassoc($ty, false);
        }
        $i++;
    }
}

function sig_blocked_or_ignored(int $t, int $sig): bool
{
    return sigbit($t + T_MASK, $sig) || rd64(sigact($t, $sig)) == SIG_IGN;
}

// Background reads from the controlling tty get SIGTTIN.
function tty_check_bg(int $ty, int $sig): int
{
    $t = Sched::$cur;
    if (!tty_is_ctty($t, $ty) || rd64($t + T_PGID) == rd64($ty + TY_PGRP)) {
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

function tty_take(int $ty): int
{
    $p = rd64($ty + TY_ITAIL);
    wr64($ty + TY_ITAIL, $p + 1);
    return tty_ibyte($ty, $p);
}

function tty_read(int $ty, int $buf, int $n, int $flags): int
{
    if ($n == 0) {
        return 0;
    }
    $r = tty_check_bg($ty, SIGTTIN);
    if ($r < 0) {
        return $r;
    }
    $pty = tty_is_pty($ty);
    $chan = $pty ? CHAN_POLL : CHAN_TTY;
    $deadline = 0;
    while (true) {
        if (!$pty) {
            tty_rx_poll();
        }
        $got = 0;
        if (tty_canon($ty)) {
            if (rd64($ty + TY_ILIM) > rd64($ty + TY_ITAIL)) {
                // At most one line per read.
                while ($got < $n && rd64($ty + TY_ITAIL) < rd64($ty + TY_ILIM)) {
                    $c = tty_take($ty);
                    wr8($buf + $got, $c);
                    $got++;
                    if ($c == 10) {
                        break;
                    }
                }
            } else if (rd64($ty + TY_EOFS) > 0) {
                wr64($ty + TY_EOFS, rd64($ty + TY_EOFS) - 1);
                return 0;
            }
        } else {
            $vmin = tty_cc($ty, VMIN);
            $vtime = tty_cc($ty, VTIME);
            $avail = rd64($ty + TY_IHEAD) - rd64($ty + TY_ITAIL);
            $need = $vmin;
            if ($need > $n) {
                $need = $n;
            }
            if ($avail > 0 && ($avail >= $need || $vtime > 0 || rd64($ty + TY_HUP) != 0)) {
                if ($avail > $n) {
                    $avail = $n;
                }
                while ($got < $avail) {
                    wr8($buf + $got, tty_take($ty));
                    $got++;
                }
                wr64($ty + TY_ILIM, rd64($ty + TY_IHEAD));
            } else if ($vmin == 0) {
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
        if ($got > 0) {
            if ($pty) {
                wake(CHAN_POLL);   // room for the master's writes
            }
            return $got;
        }
        if (rd64($ty + TY_HUP) != 0) {
            return 0;
        }
        if (($flags & O_NONBLOCK) != 0) {
            return -EAGAIN;
        }
        if (signal_pending()) {
            return -ERESTARTSYS;
        }
        if (!$pty) {
            fbcon_cursor_show();
        }
        sleep_on($chan, $deadline);
    }
    return 0;
}

function tty_set_termios(int $ty, int $src, int $req_flush): void
{
    $was = tty_canon($ty);
    kmemcpy($ty + TY_TERMIOS, $src, 36);
    if ($req_flush) {
        tty_flush_input($ty);
    }
    if ($was && !tty_canon($ty)) {
        wr64($ty + TY_ILIM, rd64($ty + TY_IHEAD));   // a partial line becomes readable
    }
    wake(CHAN_POLL);
}

// Linux's new_encode_dev for a u32 dev_t.
function dev_encode(int $maj, int $min): int
{
    return ($min & 0xFF) | ($maj << 8) | (($min & ~0xFF) << 12);
}

function tty_devnum(int $ty): int
{
    if (!tty_is_pty($ty)) {
        return dev_encode(5, 1);
    }
    return dev_encode(PTY_MAJOR, rd64($ty + TY_INDEX));
}

// ioctls on a tty. $master: the request came through a pty master.
function tty_ioctl(int $ty, int $req, int $arg, bool $master): int
{
    $t = Sched::$cur;
    $pty = tty_is_pty($ty);
    if ($req == TCGETS2) {
        if (!user_ok($arg, 44)) {
            return -EFAULT;
        }
        kmemcpy($arg, $ty + TY_TERMIOS, 36);
        wr32($arg + 36, 38400);
        wr32($arg + 40, 38400);
        return 0;
    }
    if ($req == TCGETS) {
        if (!user_ok($arg, 36)) {
            return -EFAULT;
        }
        kmemcpy($arg, $ty + TY_TERMIOS, 36);
        return 0;
    }
    if ($req == TCSETS || $req == TCSETSW || $req == TCSETSF || $req == TCSETS2 || $req == TCSETSW2 || $req == TCSETSF2) {
        if (!user_ok($arg, 36)) {
            return -EFAULT;
        }
        if (!$master) {
            $r = tty_check_bg($ty, SIGTTOU);
            if ($r < 0) {
                return $r;
            }
        }
        tty_set_termios($ty, $arg, $req == TCSETSF || $req == TCSETSF2 ? 1 : 0);
        return 0;
    }
    if (!$pty && $req == VT_OPENQRY) {
        // First free VT: none, as on Linux once every console is in use.
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr32($arg, 0xFFFFFFFF);
        return 0;
    }
    if (!$pty && $req == VT_GETSTATE) {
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
        wr16($arg, rd64($ty + TY_ROWS));
        wr16($arg + 2, rd64($ty + TY_COLS));
        wr16($arg + 4, rd64($ty + TY_XPIX));
        wr16($arg + 6, rd64($ty + TY_YPIX));
        return 0;
    }
    if ($req == TIOCSWINSZ) {
        if (!user_ok($arg, 8)) {
            return -EFAULT;
        }
        $changed = rd16($arg) != rd64($ty + TY_ROWS) || rd16($arg + 2) != rd64($ty + TY_COLS)
            || rd16($arg + 4) != rd64($ty + TY_XPIX) || rd16($arg + 6) != rd64($ty + TY_YPIX);
        if ($changed) {
            wr64($ty + TY_ROWS, rd16($arg));
            wr64($ty + TY_COLS, rd16($arg + 2));
            wr64($ty + TY_XPIX, rd16($arg + 4));
            wr64($ty + TY_YPIX, rd16($arg + 6));
            if (!$pty) {
                Tty::$rows = rd16($arg);
                Tty::$cols = rd16($arg + 2);
            }
            if (rd64($ty + TY_PGRP) > 0) {
                kill_pgrp(rd64($ty + TY_PGRP), SIGWINCH);
            }
        }
        return 0;
    }
    if ($req == TIOCGPGRP) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        if (!$master && !tty_is_ctty($t, $ty)) {
            return -ENOTTY;
        }
        wr32($arg, rd64($ty + TY_PGRP));
        return 0;
    }
    if ($req == TIOCSPGRP) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        if (!tty_is_ctty($t, $ty)) {
            return -ENOTTY;
        }
        $pg = rd32($arg);
        if ($pg <= 0 || $pg >= 0x80000000) {
            return -EINVAL;
        }
        if (!$master) {
            $r = tty_check_bg($ty, SIGTTOU);
            if ($r < 0) {
                return $r;
            }
        }
        wr64($ty + TY_PGRP, $pg);
        return 0;
    }
    if ($req == TIOCGSID) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        if (!$master && !tty_is_ctty($t, $ty)) {
            return -ENOTTY;
        }
        if (rd64($ty + TY_SID) == 0) {
            return -ENOTTY;
        }
        wr32($arg, rd64($ty + TY_SID));
        return 0;
    }
    if ($req == TIOCSCTTY) {
        if ($master) {
            return -EINVAL;
        }
        if (tty_is_ctty($t, $ty)) {
            return 0;
        }
        if (rd64($t + T_SID) != rd64($t + T_PID) || rd64($t + T_CTTY) != 0) {
            return -EPERM;
        }
        if (rd64($ty + TY_HUP) != 0) {
            return -EIO;
        }
        if (rd64($ty + TY_SID) != 0) {
            if ($arg != 1) {
                return -EPERM;
            }
            tty_disassoc($ty, false);   // steal (we're root)
        }
        tty_attach($t, $ty);
        return 0;
    }
    if ($req == TIOCNOTTY) {
        if ($master || !tty_is_ctty($t, $ty)) {
            return -ENOTTY;
        }
        if (rd64($t + T_SID) == rd64($t + T_PID)) {
            tty_disassoc($ty, false);
        } else {
            wr64($t + T_CTTY, 0);
        }
        return 0;
    }
    if ($req == FIONREAD) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        $n = 0;
        if ($master) {
            $n = rd64($ty + TY_OHEAD) - rd64($ty + TY_OTAIL);
        } else {
            if (!$pty) {
                tty_rx_poll();
            }
            $n = rd64($ty + TY_IHEAD) - rd64($ty + TY_ITAIL);
            if (tty_canon($ty)) {
                $n = rd64($ty + TY_ILIM) - rd64($ty + TY_ITAIL);
            }
        }
        wr32($arg, $n);
        return 0;
    }
    if ($req == TCFLSH) {
        if ($arg < 0 || $arg > 2) {
            return -EINVAL;
        }
        // Through the master the directions swap: its input is the
        // slave's output.
        $in = $arg == 0 || $arg == 2;
        $out = $arg == 1 || $arg == 2;
        if ($master) {
            $x = $in;
            $in = $out;
            $out = $x;
        }
        if ($in) {
            tty_flush_input($ty);
        }
        if ($out) {
            tty_flush_output($ty);
        }
        wake(CHAN_POLL);
        return 0;
    }
    if ($req == TIOCOUTQ) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        $n = 0;
        if ($pty && !$master) {
            $n = rd64($ty + TY_OHEAD) - rd64($ty + TY_OTAIL);
        }
        wr32($arg, $n);
        return 0;
    }
    if ($req == TIOCGDEV) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr32($arg, tty_devnum($ty));
        return 0;
    }
    if ($req == TCSBRK || $req == TCXONC || $req == 0x5427 || $req == 0x5428) {
        return 0;      // drain / flow control / break: nothing to wait for
    }
    if ($pty && $master) {
        return ptm_ioctl($ty, $req, $arg);
    }
    return -ENOTTY;
}

// ---- pseudo-terminals ----------------------------------------------------------

function pty_at(int $i): int
{
    return rd64(Tty::$ptys + $i * 8);
}

// Decimal digits of $v at $p; returns the count.
function put_dec(int $p, int $v): int
{
    $n = 1;
    $x = $v;
    while ($x >= 10) {
        $x = intdiv($x, 10);
        $n++;
    }
    $i = $n;
    while ($i > 0) {
        $i--;
        wr8($p + $i, 48 + $v % 10);
        $v = intdiv($v, 10);
    }
    return $n;
}

// A new pty with its /dev/pts/N node; the record, or -errno.
function pty_alloc(): int
{
    $idx = 0;
    while ($idx < NR_PTYS && pty_at($idx) != 0) {
        $idx++;
    }
    if ($idx == NR_PTYS) {
        return -ENOSPC;
    }
    $ty = obj_alloc();
    if ($ty == 0) {
        return -ENOMEM;
    }
    $ib = obj_alloc();
    $ob = obj_alloc();
    if ($ib == 0 || $ob == 0) {
        if ($ib != 0) {
            obj_free($ib);
        }
        if ($ob != 0) {
            obj_free($ob);
        }
        obj_free($ty);
        return -ENOMEM;
    }
    // The node's name is built in the (still unused) output ring.
    kmemcpy($ob, cstr_ptr("dev/pts/"), 8);
    $len = 8 + put_dec($ob + 8, $idx);
    if (ramfs_find($ob, $len) >= 0) {
        obj_free($ib);
        obj_free($ob);
        obj_free($ty);
        return -EEXIST;
    }
    $ino = ramw_create($ob, $len, S_IFCHR | 0x190, (PTY_MAJOR << 8) | $idx);   // 0620
    if ($ino < 0) {
        obj_free($ib);
        obj_free($ob);
        obj_free($ty);
        return $ino;
    }
    tty_std_termios($ty);
    wr64($ty + TY_IBUF, $ib);
    wr64($ty + TY_OBUF, $ob);
    wr64($ty + TY_INDEX, $idx);
    wr64($ty + TY_INO, $ino);
    wr64($ty + TY_MASTER, 1);
    wr64($ty + TY_LOCKED, 1);
    wr64(Tty::$ptys + $idx * 8, $ty);
    return $ty;
}

function pty_maybe_free(int $ty): void
{
    if (rd64($ty + TY_MASTER) != 0 || rd64($ty + TY_SLAVES) != 0) {
        return;
    }
    tty_disassoc($ty, false);
    wr64(Tty::$ptys + rd64($ty + TY_INDEX) * 8, 0);
    obj_free(rd64($ty + TY_IBUF));
    obj_free(rd64($ty + TY_OBUF));
    obj_free($ty);
}

// open("/dev/ptmx")
function ptmx_open(int $ino, int $flags): int
{
    $ty = pty_alloc();
    if (is_err($ty)) {
        return $ty;
    }
    $fd = kobj_install(K_PTM, $ty, $ino, $flags & O_NONBLOCK, ($flags & O_CLOEXEC) != 0);
    if ($fd < 0) {
        wr64($ty + TY_MASTER, 0);
        ramw_remove(rd64($ty + TY_INO));
        pty_maybe_free($ty);
    }
    return $fd;
}

// A new open file on the slave of $ty.
function pts_install(int $ty, int $ino, int $flags): int
{
    if (rd64($ty + TY_HUP) != 0) {
        return -EIO;
    }
    $fd = kobj_install(K_PTS, $ty, $ino, $flags & O_NONBLOCK, ($flags & O_CLOEXEC) != 0);
    if ($fd < 0) {
        return $fd;
    }
    wr64($ty + TY_SLAVES, rd64($ty + TY_SLAVES) + 1);
    wr64($ty + TY_SCLOSED, 0);
    if (($flags & O_NOCTTY) == 0) {
        tty_open_ctty($ty);
    }
    wake(CHAN_POLL);
    return $fd;
}

// open("/dev/pts/N")
function pts_open(int $ino, int $flags): int
{
    $idx = ino_rdev($ino) & 0xFF;
    $ty = 0;
    if ($idx < NR_PTYS) {
        $ty = pty_at($idx);
    }
    if ($ty == 0 || rd64($ty + TY_INO) != $ino) {
        return -EIO;      // a stale node: its pty is gone
    }
    if (rd64($ty + TY_LOCKED) != 0) {
        return -EIO;
    }
    return pts_install($ty, $ino, $flags);
}

// open("/dev/tty"): the caller's controlling terminal. -1 means the console.
function devtty_open(int $flags): int
{
    $ty = tty_ctty(Sched::$cur);
    if ($ty == 0) {
        return -ENXIO;
    }
    if (!tty_is_pty($ty)) {
        return -1;
    }
    return pts_install($ty, rd64($ty + TY_INO), $flags | O_NOCTTY);
}

function ptm_release(int $ty): void
{
    wr64($ty + TY_MASTER, 0);
    wr64($ty + TY_HUP, 1);
    ramw_remove(rd64($ty + TY_INO));
    tty_disassoc($ty, true);
    pty_maybe_free($ty);
}

function pts_release(int $ty): void
{
    $n = rd64($ty + TY_SLAVES) - 1;
    wr64($ty + TY_SLAVES, $n);
    if ($n == 0) {
        wr64($ty + TY_SCLOSED, 1);
    }
    pty_maybe_free($ty);
}

// The master reads what the slave wrote.
function ptm_read(int $of, int $ty, int $buf, int $n): int
{
    if ($n == 0) {
        return 0;
    }
    while (rd64($ty + TY_OHEAD) == rd64($ty + TY_OTAIL)) {
        if (rd64($ty + TY_SCLOSED) != 0) {
            return -EIO;
        }
        $r = kwait(of_nonblock($of));
        if ($r < 0) {
            return $r;
        }
    }
    $got = 0;
    if (rd64($ty + TY_PKT) != 0) {
        wr8($buf, 0);          // TIOCPKT_DATA
        $got = 1;
    }
    $ob = rd64($ty + TY_OBUF);
    while ($got < $n && rd64($ty + TY_OTAIL) < rd64($ty + TY_OHEAD)) {
        $p = rd64($ty + TY_OTAIL);
        wr8($buf + $got, rd8($ob + ($p & (PAGE - 1))));
        wr64($ty + TY_OTAIL, $p + 1);
        $got++;
    }
    wake(CHAN_POLL);
    return $got;
}

// The master's writes are the slave's input.
function ptm_write(int $of, int $ty, int $buf, int $n): int
{
    $i = 0;
    while ($i < $n) {
        // Wait for room, unless a canonical reader could never make any
        // (a full buffer without a complete line): then input is dropped.
        if (tty_ifull($ty) && (!tty_canon($ty) || rd64($ty + TY_ILIM) > rd64($ty + TY_ITAIL))) {
            wake(CHAN_POLL);
            $r = kwait(of_nonblock($of));
            if ($r < 0) {
                return $i > 0 ? $i : $r;
            }
            continue;
        }
        tty_receive($ty, rd8($buf + $i));
        $i++;
    }
    wake(CHAN_POLL);
    return $n;
}

function ptm_poll(int $ty): int
{
    $r = 0;
    if (rd64($ty + TY_OHEAD) > rd64($ty + TY_OTAIL)) {
        $r |= POLLIN | POLLRDNORM;
    }
    if (rd64($ty + TY_SCLOSED) != 0) {
        $r |= POLLHUP;
    } else if (!tty_ifull($ty)) {
        $r |= POLLOUT | POLLWRNORM;
    }
    return $r;
}

function pts_poll(int $ty): int
{
    if (rd64($ty + TY_HUP) != 0) {
        return POLLIN | POLLRDNORM | POLLOUT | POLLWRNORM | POLLHUP;
    }
    $r = 0;
    if (tty_readable($ty)) {
        $r |= POLLIN | POLLRDNORM;
    }
    if (pty_ospace($ty) >= 2) {
        $r |= POLLOUT | POLLWRNORM;
    }
    return $r;
}

function ptm_ioctl(int $ty, int $req, int $arg): int
{
    if ($req == TIOCGPTN) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr32($arg, rd64($ty + TY_INDEX));
        return 0;
    }
    if ($req == TIOCSPTLCK) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr64($ty + TY_LOCKED, rd32($arg) != 0 ? 1 : 0);
        return 0;
    }
    if ($req == TIOCGPTLCK) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr32($arg, rd64($ty + TY_LOCKED));
        return 0;
    }
    if ($req == TIOCPKT) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr64($ty + TY_PKT, rd32($arg) != 0 ? 1 : 0);
        return 0;
    }
    if ($req == TIOCGPKT) {
        if (!user_ok($arg, 4)) {
            return -EFAULT;
        }
        wr32($arg, rd64($ty + TY_PKT));
        return 0;
    }
    if ($req == TIOCSIG) {
        if ($arg <= 0 || $arg > 64) {
            return -EINVAL;
        }
        if (rd64($ty + TY_PGRP) > 0) {
            kill_pgrp(rd64($ty + TY_PGRP), $arg);
        }
        return 0;
    }
    if ($req == TIOCGPTPEER) {
        if (($arg & ~(O_ACCMODE | O_NOCTTY | O_NONBLOCK | O_CLOEXEC)) != 0) {
            return -EINVAL;
        }
        return pts_install($ty, rd64($ty + TY_INO), $arg | O_NOCTTY);
    }
    return -ENOTTY;
}
