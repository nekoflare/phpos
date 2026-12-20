<?php
// Kernel console output: COM1 serial and the framebuffer console. Kernel messages use Linux's
// "[    1.234567] " timestamp prefix.

const COM1 = 0x3F8;

function serial_init(): void
{
    outb(COM1 + 1, 0x00);   // no interrupts
    outb(COM1 + 3, 0x80);   // DLAB
    outb(COM1 + 0, 0x01);   // 115200 baud
    outb(COM1 + 1, 0x00);
    outb(COM1 + 3, 0x03);   // 8N1
    outb(COM1 + 2, 0xC7);   // FIFO on, cleared, 14-byte threshold
    outb(COM1 + 4, 0x0B);   // DTR, RTS, OUT2 (OUT2 gates the IRQ line)
}

function serial_irq_enable(): void
{
    outb(COM1 + 1, 0x01);   // interrupt on received data
}

function serial_raw(int $c): void
{
    while ((inb(COM1 + 5) & 0x20) == 0) {
        cpu_pause();
    }
    outb(COM1, $c);
}

function serial_has_data(): bool
{
    return (inb(COM1 + 5) & 0x01) != 0;
}

function serial_getc(): int
{
    while (!serial_has_data()) {
        cpu_pause();
    }
    return inb(COM1);
}

// One byte to every console: COM1 and the framebuffer.
function con_raw(int $c): void
{
    serial_raw($c);
    fbcon_putc($c);
}

// Console byte output with ONLCR (\n -> \r\n).
const KLOG_SIZE = 65536;

final class Klog
{
    public static int $total = 0;     // bytes ever logged
    public static int $cleared = 0;   // position of the last SYSLOG_ACTION_CLEAR
}

function kputc(int $c): void
{
    wr8(klog_ring_addr() + (Klog::$total & (KLOG_SIZE - 1)), $c);
    Klog::$total = Klog::$total + 1;
    if ($c == 10) {
        con_raw(13);
    }
    con_raw($c);
}

function kstrlen(int $p): int
{
    $n = 0;
    while (rd8($p + $n) != 0) {
        $n++;
    }
    return $n;
}

function kputmem(int $p, int $n): void
{
    $i = 0;
    while ($i < $n) {
        kputc(rd8($p + $i));
        $i++;
    }
}

function kputz(int $p): void
{
    while (true) {
        $c = rd8($p);
        if ($c == 0) {
            return;
        }
        kputc($c);
        $p++;
    }
}

function kputs(string $s): void
{
    kputz(cstr_ptr($s));
}

function kput_dec(int $n): void
{
    if ($n < 0) {
        kputc(45); // '-'
        $n = 0 - $n;
    }
    $div = 1;
    while (intdiv($n, $div) >= 10) {
        $div *= 10;
    }
    while ($div > 0) {
        kputc(48 + intdiv($n, $div) % 10);
        $div = intdiv($div, 10);
    }
}

// Zero-padded decimal, at least $width digits.
function kput_dec_w(int $n, int $width, int $pad): void
{
    $digits = 1;
    $t = $n;
    while ($t >= 10) {
        $t = intdiv($t, 10);
        $digits++;
    }
    while ($digits < $width) {
        kputc($pad);
        $digits++;
    }
    kput_dec($n);
}

// Hex, as a 64-bit two's-complement value, at least $width digits.
function kput_hex_w(int $n, int $width): void
{
    $shift = 60;
    $started = false;
    while ($shift >= 0) {
        $nib = ($n >> $shift) & 15;
        if ($nib != 0 || $started || $shift < $width * 4) {
            $started = true;
            if ($nib < 10) {
                kputc(48 + $nib);
            } else {
                kputc(87 + $nib);
            }
        }
        $shift -= 4;
    }
}

function kput_hex(int $n): void
{
    kputs("0x");
    kput_hex_w($n, 1);
}

// "[    S.UUUUUU] " — seconds since boot, microsecond resolution.
function klog_prefix(): void
{
    $ns = time_boot_ns();
    $sec = intdiv($ns, 1000000000);
    $usec = intdiv($ns % 1000000000, 1000);
    kputc(91);
    kput_dec_w($sec, 5, 32);
    kputc(46);
    kput_dec_w($usec, 6, 48);
    kputs("] ");
}

// Start a log line; the caller finishes it (ending with "\n").
function klog(string $s): void
{
    klog_prefix();
    kputs($s);
}

function kpanic(string $s): void
{
    cpu_cli();
    klog("Kernel panic - not syncing: ");
    kputs($s);
    kputs("\n");
    while (true) {
        cpu_halt();
    }
}

// syslog(2), the klogctl interface dmesg uses.
function sys_syslog(int $type, int $buf, int $len): int
{
    $start = Klog::$cleared;
    if (Klog::$total - $start > KLOG_SIZE) {
        $start = Klog::$total - KLOG_SIZE;
    }
    if ($type == 10) {
        return KLOG_SIZE;                       // SIZE_BUFFER
    }
    if ($type == 9) {
        return Klog::$total - $start;           // SIZE_UNREAD
    }
    if ($type == 5) {
        Klog::$cleared = Klog::$total;          // CLEAR
        return 0;
    }
    if ($type == 3 || $type == 4 || $type == 2) {
        if ($len < 0) {
            return -EINVAL;
        }
        if (!user_ok($buf, $len)) {
            return -EFAULT;
        }
        $n = Klog::$total - $start;
        if ($n > $len) {
            $start = Klog::$total - $len;
            $n = $len;
        }
        $i = 0;
        while ($i < $n) {
            wr8($buf + $i, rd8(klog_ring_addr() + (($start + $i) & (KLOG_SIZE - 1))));
            $i++;
        }
        if ($type != 3) {
            Klog::$cleared = Klog::$total;
        }
        return $n;
    }
    if ($type >= 0 && $type <= 8) {
        return 0;                               // open/close/console level
    }
    return -EINVAL;
}
