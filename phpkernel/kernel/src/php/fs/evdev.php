<?php
// evdev input devices: /dev/input/event0 (char 13:64) is the PS/2
// keyboard, /dev/input/event1 (13:65) the PS/2 mouse. While the keyboard
// device is open its keys go to the reader instead of the console (like
// a compositor's grab on Linux; the serial console keeps working).
//
// A file is one page: 0 device, 8 queue head, 16 queue count, then
// 24-byte struct input_event records from EV_Q.

const EV_SYN = 0;
const EV_KEY = 1;
const EV_REL = 2;
const EV_LED = 0x11;
const EV_REP = 0x14;
const SYN_REPORT = 0;
const REL_X = 0;
const REL_Y = 1;
const REL_WHEEL = 8;
const BTN_LEFT = 0x110;
const BTN_RIGHT = 0x111;
const BTN_MIDDLE = 0x112;
const EV_Q = 64;
const EV_QMAX = 168;

final class Ev
{
    public static int $files = 0;
    public static int $nfiles = 0;
    public static int $keys = 0;        // key state bitmap (96 bytes)
    public static int $kbd_open = 0;    // open keyboard files
    public static bool $e0 = false;
    public static int $skip = 0;
    public static bool $mouse = false;  // mouse present
    public static int $mbytes = 0;      // packet bytes collected
    public static int $m0 = 0;
    public static int $m1 = 0;
    public static int $m2 = 0;
    public static int $mbtn = 0;
    public static bool $wheel = false;  // IntelliMouse: 4-byte packets
}

function evdev_init(): void
{
    Ev::$files = kpage_alloc(1);
    Ev::$keys = kpage_alloc(1);
}

function evdev_open(int $ino, int $flags): int
{
    $min = ino_rdev($ino) & 0xFF;
    $dev = $min - 64;
    if ($dev < 0 || $dev > 1 || ($dev == 0 && !Kbd::$present) || ($dev == 1 && !Ev::$mouse)) {
        return -ENODEV;
    }
    if (Ev::$nfiles >= 64) {
        return -EMFILE;
    }
    $o = obj_alloc();
    if ($o == 0) {
        return -ENOMEM;
    }
    wr64($o, $dev);
    $fd = kobj_install(K_EVDEV, $o, $ino, $flags & O_NONBLOCK, ($flags & O_CLOEXEC) != 0);
    if ($fd < 0) {
        obj_free($o);
        return $fd;
    }
    wr64(Ev::$files + Ev::$nfiles * 8, $o);
    Ev::$nfiles = Ev::$nfiles + 1;
    if ($dev == 0) {
        Ev::$kbd_open = Ev::$kbd_open + 1;
    }
    return $fd;
}

function evdev_release(int $o): void
{
    $i = 0;
    while ($i < Ev::$nfiles) {
        if (rd64(Ev::$files + $i * 8) == $o) {
            Ev::$nfiles = Ev::$nfiles - 1;
            wr64(Ev::$files + $i * 8, rd64(Ev::$files + Ev::$nfiles * 8));
            break;
        }
        $i++;
    }
    if (rd64($o) == 0) {
        Ev::$kbd_open = Ev::$kbd_open - 1;
        if (Ev::$kbd_open == 0) {
            // Back to the console: forget modifiers held meanwhile.
            Kbd::$shift = false;
            Kbd::$ctrl = false;
            Kbd::$alt = false;
            kmemset(Ev::$keys, 0, 96);
        }
    }
    obj_free($o);
}

function evdev_emit(int $dev, int $type, int $code, int $value): void
{
    $now = time_boot_ns();
    $i = 0;
    while ($i < Ev::$nfiles) {
        $o = rd64(Ev::$files + $i * 8);
        if (rd64($o) == $dev && rd64($o + 16) < EV_QMAX) {
            $slot = (rd64($o + 8) + rd64($o + 16)) % EV_QMAX;
            $e = $o + EV_Q + $slot * 24;
            wr64($e, intdiv($now, 1000000000));
            wr64($e + 8, intdiv($now % 1000000000, 1000));
            wr16($e + 16, $type);
            wr16($e + 18, $code);
            wr32($e + 20, $value);
            wr64($o + 16, rd64($o + 16) + 1);
        }
        $i++;
    }
    if ($type == EV_SYN) {
        wake(CHAN_POLL);
    }
}

function evdev_read(int $of, int $o, int $buf, int $n): int
{
    if ($n < 24) {
        return -EINVAL;
    }
    while (rd64($o + 16) == 0) {
        $r = kwait(of_nonblock($of));
        if ($r < 0) {
            return $r;
        }
    }
    $got = 0;
    while (rd64($o + 16) > 0 && $got + 24 <= $n) {
        $h = rd64($o + 8);
        kmemcpy($buf + $got, $o + EV_Q + $h * 24, 24);
        wr64($o + 8, ($h + 1) % EV_QMAX);
        wr64($o + 16, rd64($o + 16) - 1);
        $got += 24;
    }
    return $got;
}

function evdev_write(int $o, int $buf, int $n): int
{
    return $n;          // LED updates: there are no LEDs to light
}

function evdev_poll(int $o): int
{
    if (rd64($o + 16) > 0) {
        return POLLIN | POLLRDNORM | POLLOUT | POLLWRNORM;
    }
    return POLLOUT | POLLWRNORM;
}

// Copy $len bytes of a kernel buffer to user $arg, return the count
// (what bitmask ioctls return).
function ev_copy(int $arg, int $len, int $src, int $have): int
{
    $k = $len < $have ? $len : $have;
    kmemset($arg, 0, $len);
    if ($k > 0) {
        kmemcpy($arg, $src, $k);
    }
    return $k;
}

function ev_str(int $arg, int $len, string $s): int
{
    $p = cstr_ptr($s);
    $n = kstrlen($p) + 1;
    $k = $len < $n ? $len : $n;
    if ($k > 0) {
        kmemcpy($arg, $p, $k);
        if ($k < $n) {
            wr8($arg + $k - 1, 0);
        }
    }
    return $k;
}

function ev_bit(int $b, int $n): void
{
    wr8($b + ($n >> 3), rd8($b + ($n >> 3)) | (1 << ($n & 7)));
}

function evdev_ioctl(int $o, int $req, int $arg): int
{
    if ((($req >> 8) & 0xFF) != 0x45) {
        return -ENOTTY;
    }
    $dev = rd64($o);
    $nr = $req & 0xFF;
    $len = ($req >> 16) & 0x3FFF;
    $dir = ($req >> 30) & 3;
    if ($len > 0 && !user_ok($arg, $len)) {
        return -EFAULT;
    }
    $t = Sig::$tmp + 3584;
    kmemset($t, 0, 128);
    if ($nr == 0x01) {                          // EVIOCGVERSION
        wr32($arg, 0x010001);
        return 0;
    }
    if ($nr == 0x02) {                          // EVIOCGID
        wr16($arg, 0x11);                       // BUS_I8042
        wr16($arg + 2, 1);
        wr16($arg + 4, $dev == 0 ? 1 : 2);
        wr16($arg + 6, $dev == 0 ? 0xAB41 : 0);
        return 0;
    }
    if ($nr == 0x03) {                          // EVIOCGREP / EVIOCSREP
        if ($dev != 0) {
            return -EINVAL;
        }
        if ($dir == 2) {
            wr32($arg, 250);
            wr32($arg + 4, 33);
        }
        return 0;
    }
    if ($nr == 0x06) {                          // EVIOCGNAME
        return ev_str($arg, $len, $dev == 0 ? "AT Translated Set 2 keyboard" : "ImPS/2 Generic Wheel Mouse");
    }
    if ($nr == 0x07) {                          // EVIOCGPHYS
        return ev_str($arg, $len, $dev == 0 ? "isa0060/serio0/input0" : "isa0060/serio1/input0");
    }
    if ($nr == 0x08) {                          // EVIOCGUNIQ
        return -ENOENT;
    }
    if ($nr == 0x09) {                          // EVIOCGPROP
        if ($dev == 1) {
            ev_bit($t, 0);                      // INPUT_PROP_POINTER
        }
        return ev_copy($arg, $len, $t, 4);
    }
    if ($nr == 0x18) {                          // EVIOCGKEY
        if ($dev == 0) {
            return ev_copy($arg, $len, Ev::$keys, 96);
        }
        if ((Ev::$mbtn & 1) != 0) {
            ev_bit($t, BTN_LEFT);
        }
        if ((Ev::$mbtn & 2) != 0) {
            ev_bit($t, BTN_RIGHT);
        }
        if ((Ev::$mbtn & 4) != 0) {
            ev_bit($t, BTN_MIDDLE);
        }
        return ev_copy($arg, $len, $t, 96);
    }
    if ($nr == 0x19 || $nr == 0x1A) {           // EVIOCGLED / EVIOCGSND
        return ev_copy($arg, $len, $t, $nr == 0x19 ? 2 : 1);
    }
    if ($nr == 0x1B) {                          // EVIOCGSW
        return ev_copy($arg, $len, $t, 3);
    }
    if ($nr >= 0x20 && $nr < 0x40) {            // EVIOCGBIT
        $ev = $nr - 0x20;
        if ($ev == 0) {
            ev_bit($t, EV_SYN);
            ev_bit($t, EV_KEY);
            if ($dev == 0) {
                ev_bit($t, EV_LED);
                ev_bit($t, EV_REP);
            } else {
                ev_bit($t, EV_REL);
            }
            return ev_copy($arg, $len, $t, 4);
        }
        if ($ev == EV_KEY) {
            if ($dev == 0) {
                $k = 1;
                while ($k < 128) {
                    if ($k != 84 && $k != 85 && $k != 89 && $k != 90 && $k != 91 && $k != 92 && $k != 93 && $k != 94 && $k != 95 && $k != 99 && $k != 101 && $k != 112 && $k != 113 && $k != 114 && $k != 115 && $k != 116 && $k != 117 && $k != 118 && $k != 120 && $k != 121 && $k != 122 && $k != 123 && $k != 124) {
                        ev_bit($t, $k);
                    }
                    $k++;
                }
            } else {
                ev_bit($t, BTN_LEFT);
                ev_bit($t, BTN_RIGHT);
                ev_bit($t, BTN_MIDDLE);
            }
            return ev_copy($arg, $len, $t, 96);
        }
        if ($ev == EV_REL) {
            if ($dev == 1) {
                ev_bit($t, REL_X);
                ev_bit($t, REL_Y);
                if (Ev::$wheel) {
                    ev_bit($t, REL_WHEEL);
                }
            }
            return ev_copy($arg, $len, $t, 2);
        }
        if ($ev == EV_LED) {
            if ($dev == 0) {
                ev_bit($t, 0);
                ev_bit($t, 1);
                ev_bit($t, 2);
            }
            return ev_copy($arg, $len, $t, 2);
        }
        if ($ev == 3) {                          // EV_ABS
            return ev_copy($arg, $len, $t, 8);
        }
        if ($ev == 5) {                          // EV_SW
            return ev_copy($arg, $len, $t, 3);
        }
        if ($ev == 0x15) {                       // EV_FF
            return ev_copy($arg, $len, $t, 16);
        }
        return ev_copy($arg, $len, $t, 1);
    }
    if ($nr >= 0x40 && $nr < 0x80) {            // EVIOCGABS: no axes
        return -EINVAL;
    }
    if ($nr == 0x90 || $nr == 0x91 || $nr == 0xA0) {   // GRAB REVOKE SCLOCKID
        return 0;
    }
    if ($nr == 0x92 || $nr == 0x93) {
        return -EINVAL;
    }
    return -EINVAL;
}

// ---- keyboard ----------------------------------------------------------------

// Linux keycode of an E0-prefixed set 1 code, or 0.
function ev_e0_key(int $c): int
{
    switch ($c) {
        case 0x1C: return 96;    // KPENTER
        case 0x1D: return 97;    // RIGHTCTRL
        case 0x35: return 98;    // KPSLASH
        case 0x37: return 99;    // SYSRQ
        case 0x38: return 100;   // RIGHTALT
        case 0x47: return 102;   // HOME
        case 0x48: return 103;   // UP
        case 0x49: return 104;   // PAGEUP
        case 0x4B: return 105;   // LEFT
        case 0x4D: return 106;   // RIGHT
        case 0x4F: return 107;   // END
        case 0x50: return 108;   // DOWN
        case 0x51: return 109;   // PAGEDOWN
        case 0x52: return 110;   // INSERT
        case 0x53: return 111;   // DELETE
        case 0x5B: return 125;   // LEFTMETA
        case 0x5C: return 126;   // RIGHTMETA
        case 0x5D: return 127;   // COMPOSE
    }
    return 0;
}

// A scancode from the keyboard. True if an evdev reader took it.
function evdev_kbd_scancode(int $sc): bool
{
    if (Ev::$kbd_open <= 0) {
        return false;
    }
    if (Ev::$skip > 0) {
        Ev::$skip = Ev::$skip - 1;
        return true;
    }
    if ($sc == 0xE1) {
        Ev::$skip = 5;           // Pause: E1 1D 45 E1 9D C5
        return true;
    }
    if ($sc == 0xE0) {
        Ev::$e0 = true;
        return true;
    }
    $rel = ($sc & 0x80) != 0;
    $c = $sc & 0x7F;
    $key = $c;
    if (Ev::$e0) {
        Ev::$e0 = false;
        if ($c == 0x2A || $c == 0x36) {
            return true;         // fake shifts around E0 keys
        }
        $key = ev_e0_key($c);
    } else if ($c > 88) {
        $key = 0;
    }
    if ($key == 0) {
        return true;
    }
    $byte = Ev::$keys + ($key >> 3);
    $bit = 1 << ($key & 7);
    $down = (rd8($byte) & $bit) != 0;
    $val = 0;
    if ($rel) {
        if (!$down) {
            return true;
        }
        wr8($byte, rd8($byte) & ~$bit);
    } else {
        $val = $down ? 2 : 1;
        wr8($byte, rd8($byte) | $bit);
    }
    evdev_emit(0, EV_KEY, $key, $val);
    evdev_emit(0, EV_SYN, SYN_REPORT, 0);
    return true;
}

// ---- mouse -------------------------------------------------------------------

function kbc_aux_cmd(int $b): bool
{
    kbc_wait_write();
    outb(KBC_STAT, 0xD4);
    kbc_wait_write();
    outb(KBC_DATA, $b);
    if (!kbc_wait_read()) {
        return false;
    }
    return inb(KBC_DATA) == 0xFA;
}

// Enable the 8042's second port and a PS/2 mouse on it (IRQ 12).
function mouse_init(): void
{
    if (!Kbd::$present) {
        return;
    }
    kbc_wait_write();
    outb(KBC_STAT, 0xA8);        // enable port 2
    kbc_wait_write();
    outb(KBC_STAT, 0x20);
    if (!kbc_wait_read()) {
        return;
    }
    $cfg = inb(KBC_DATA);
    if (($cfg & 0x20) != 0) {
        return;                  // port 2 clock still off: no mouse
    }
    $cfg = ($cfg | 0x02) & ~0x20;
    kbc_wait_write();
    outb(KBC_STAT, 0x60);
    kbc_wait_write();
    outb(KBC_DATA, $cfg);
    if (!kbc_aux_cmd(0xF6)) {    // defaults
        kbc_flush();
        return;
    }
    // The IntelliMouse knock: sample rates 200, 100, 80, after which a
    // wheel mouse reports device ID 3 and sends 4-byte packets.
    if (mouse_rate(200) && mouse_rate(100) && mouse_rate(80) && kbc_aux_cmd(0xF2) && kbc_wait_read()) {
        Ev::$wheel = inb(KBC_DATA) == 3;
    }
    mouse_rate(100);
    if (!kbc_aux_cmd(0xF4)) {    // stream mode on
        kbc_flush();
        return;
    }
    kbc_flush();
    Ev::$mouse = true;
    if (Ev::$wheel) {
        klog("input: ImPS/2 Generic Wheel Mouse\n");
    } else {
        klog("input: PS/2 Generic Mouse (no wheel)\n");
    }
}

function mouse_rate(int $r): bool
{
    return kbc_aux_cmd(0xF3) && kbc_aux_cmd($r);
}

function mouse_byte(int $b): void
{
    if (Ev::$mbytes == 0) {
        if (($b & 0x08) == 0) {
            return;              // out of sync: wait for a first byte
        }
        Ev::$m0 = $b;
        Ev::$mbytes = 1;
        return;
    }
    if (Ev::$mbytes == 1) {
        Ev::$m1 = $b;
        Ev::$mbytes = 2;
        return;
    }
    if (Ev::$mbytes == 2 && Ev::$wheel) {
        Ev::$m2 = $b;
        Ev::$mbytes = 3;
        return;
    }
    $dz = 0;
    $last = $b;
    if (Ev::$wheel) {
        $dz = $b & 0xFF;
        if ($dz >= 0x80) {
            $dz -= 0x100;
        }
        $last = Ev::$m2;
    }
    Ev::$mbytes = 0;
    $s = Ev::$m0;
    if (($s & 0xC0) != 0) {
        return;                  // overflow
    }
    $dx = Ev::$m1 - (($s << 4) & 0x100);
    $dy = $last - (($s << 3) & 0x100);
    if (Ev::$nfiles == 0) {
        Ev::$mbtn = $s & 7;
        return;
    }
    $any = false;
    if ($dx != 0) {
        evdev_emit(1, EV_REL, REL_X, $dx);
        $any = true;
    }
    if ($dy != 0) {
        evdev_emit(1, EV_REL, REL_Y, -$dy);
        $any = true;
    }
    if ($dz != 0) {
        evdev_emit(1, EV_REL, REL_WHEEL, -$dz);
        $any = true;
    }
    $chg = ($s & 7) ^ Ev::$mbtn;
    if (($chg & 1) != 0) {
        evdev_emit(1, EV_KEY, BTN_LEFT, $s & 1);
        $any = true;
    }
    if (($chg & 2) != 0) {
        evdev_emit(1, EV_KEY, BTN_RIGHT, ($s >> 1) & 1);
        $any = true;
    }
    if (($chg & 4) != 0) {
        evdev_emit(1, EV_KEY, BTN_MIDDLE, ($s >> 2) & 1);
        $any = true;
    }
    Ev::$mbtn = $s & 7;
    if ($any) {
        evdev_emit(1, EV_SYN, SYN_REPORT, 0);
    }
}
