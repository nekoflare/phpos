<?php
// PS/2 keyboard (i8042, scancode set 1 via controller translation), IRQ 1.
// Keys become the bytes a Linux VT sends: ASCII, ^X for Ctrl, ESC-prefix
// for Alt, and ESC [ A.. sequences for the cursor/editing keys. Bytes land
// in the console input queue, which the TTY reads alongside COM1.

const KBC_DATA = 0x60;
const KBC_STAT = 0x64;

final class Kbd
{
    public static bool $present = false;
    public static bool $shift = false;
    public static bool $ctrl = false;
    public static bool $alt = false;
    public static bool $caps = false;
    public static bool $e0 = false;
    public static int $q = 0;
    public static int $head = 0;
    public static int $tail = 0;
}

function con_inject(int $c): void
{
    $next = (Kbd::$head + 1) & 255;
    if ($next == Kbd::$tail) {
        return;     // full: drop
    }
    wr8(Kbd::$q + Kbd::$head, $c);
    Kbd::$head = $next;
}

function con_inject_dec(int $n): void
{
    if ($n >= 10) {
        con_inject_dec(intdiv($n, 10));
    }
    con_inject(48 + $n % 10);
}

function con_inject_csi(int $c): void
{
    con_inject(27);
    con_inject(91);
    con_inject($c);
}

function con_inject_tilde(int $n): void
{
    con_inject(27);
    con_inject(91);
    con_inject_dec($n);
    con_inject(126);
}

function kbc_wait_write(): bool
{
    $i = 0;
    while ((inb(KBC_STAT) & 2) != 0) {
        if (++$i > 100000) {
            return false;
        }
    }
    return true;
}

function kbc_wait_read(): bool
{
    $i = 0;
    while ((inb(KBC_STAT) & 1) == 0) {
        if (++$i > 100000) {
            return false;
        }
    }
    return true;
}

function kbc_flush(): void
{
    $i = 0;
    while ((inb(KBC_STAT) & 1) != 0 && $i < 64) {
        inb(KBC_DATA);
        $i++;
    }
}

function kbd_init(): void
{
    Kbd::$q = con_inq_addr();
    if (inb(KBC_STAT) == 0xFF) {
        return;         // no controller
    }
    kbc_flush();
    // Config byte: port 1 IRQ on, translation to set 1 on, port 1 clock on.
    if (!kbc_wait_write()) {
        return;
    }
    outb(KBC_STAT, 0x20);
    if (!kbc_wait_read()) {
        return;
    }
    $cfg = inb(KBC_DATA);
    $cfg = ($cfg | 0x41) & ~0x12;
    kbc_wait_write();
    outb(KBC_STAT, 0x60);
    kbc_wait_write();
    outb(KBC_DATA, $cfg);
    kbc_wait_write();
    outb(KBC_STAT, 0xAE);        // enable port 1
    kbc_wait_write();
    outb(KBC_DATA, 0xF4);        // keyboard: enable scanning
    kbc_wait_read();
    kbc_flush();
    Kbd::$present = true;
    klog("input: AT Translated Set 2 keyboard\n");
}

function kbd_extended(int $code, bool $rel): void
{
    if ($code == 0x1D) {
        Kbd::$ctrl = !$rel;
        return;
    }
    if ($code == 0x38) {
        Kbd::$alt = !$rel;
        return;
    }
    if ($rel) {
        return;
    }
    switch ($code) {
        case 0x48: con_inject_csi(65); return;      // up
        case 0x50: con_inject_csi(66); return;      // down
        case 0x4D: con_inject_csi(67); return;      // right
        case 0x4B: con_inject_csi(68); return;      // left
        case 0x47: con_inject_tilde(1); return;     // home
        case 0x4F: con_inject_tilde(4); return;     // end
        case 0x52: con_inject_tilde(2); return;     // insert
        case 0x53: con_inject_tilde(3); return;     // delete
        case 0x49: con_inject_tilde(5); return;     // page up
        case 0x51: con_inject_tilde(6); return;     // page down
        case 0x1C: con_inject(13); return;          // keypad enter
        case 0x35: con_inject(47); return;          // keypad /
        default: return;
    }
}

function kbd_scancode(int $sc): void
{
    if (evdev_kbd_scancode($sc)) {
        return;
    }
    if ($sc == 0xE0) {
        Kbd::$e0 = true;
        return;
    }
    $rel = ($sc & 0x80) != 0;
    $code = $sc & 0x7F;
    if (Kbd::$e0) {
        Kbd::$e0 = false;
        kbd_extended($code, $rel);
        return;
    }
    switch ($code) {
        case 0x2A:
        case 0x36: Kbd::$shift = !$rel; return;
        case 0x1D: Kbd::$ctrl = !$rel; return;
        case 0x38: Kbd::$alt = !$rel; return;
        case 0x3A:
            if (!$rel) {
                Kbd::$caps = !Kbd::$caps;
            }
            return;
        default:
            break;
    }
    if ($rel) {
        return;
    }
    $c = kbd_map($code, Kbd::$shift ? 1 : 0);
    if ($c == 0) {
        return;
    }
    if (Kbd::$caps) {
        if ($c >= 97 && $c <= 122) {
            $c -= 32;
        } else if ($c >= 65 && $c <= 90) {
            $c += 32;
        }
    }
    if (Kbd::$ctrl) {
        if ($c >= 64 && $c < 127) {
            $c &= 0x1F;
        } else if ($c == 32 || $c == 50) {
            $c = 0;             // ^@
        } else {
            return;
        }
    }
    if (Kbd::$alt) {
        con_inject(27);
    }
    con_inject($c);
}

function kbd_poll(): void
{
    if (!Kbd::$present) {
        return;
    }
    $i = 0;
    while ($i < 32) {
        $s = inb(KBC_STAT);
        if (($s & 1) == 0) {
            return;
        }
        $b = inb(KBC_DATA);
        if (($s & 0x20) == 0) {     // not from the mouse port
            kbd_scancode($b);
        } else if (Ev::$mouse) {
            mouse_byte($b);
        }
        $i++;
    }
}

