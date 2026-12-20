<?php
// Clocks. CLOCK_MONOTONIC comes from the TSC (calibrated against PIT
// channel 2); CLOCK_REALTIME adds the CMOS RTC reading taken at boot.

final class Clock
{
    public static int $tsc0 = 0;      // TSC at boot
    public static int $hz = 0;        // TSC ticks per second
    public static int $khz = 1;
    public static int $epoch0 = 0;    // Unix time (s) at boot
}

function tsc_calibrate(): void
{
    Clock::$tsc0 = rdtsc();
    // PIT channel 2, mode 0, one-shot 10 ms (11932 ticks of 1.193182 MHz).
    $gate = inb(0x61);
    outb(0x61, ($gate & 0xFD) | 0x01);
    outb(0x43, 0xB0);
    outb(0x42, 11932 & 0xFF);
    outb(0x42, 11932 >> 8);
    $g = inb(0x61) & 0xFE;
    outb(0x61, $g);
    outb(0x61, $g | 1);
    $t0 = rdtsc();
    $spins = 0;
    while ((inb(0x61) & 0x20) == 0 && $spins < 100000000) {
        $spins++;
    }
    $t1 = rdtsc();
    $hz = intdiv(($t1 - $t0) * 1193182, 11932);
    if ($hz < 1000000) {
        $hz = 1000000000; // PIT unusable: assume 1 GHz rather than divide by ~0
    }
    Clock::$hz = $hz;
    Clock::$khz = intdiv($hz, 1000);
    outb(0x61, $gate);
}

function time_boot_ns(): int
{
    if (Clock::$hz == 0) {
        return 0;
    }
    $t = rdtsc() - Clock::$tsc0;
    $sec = intdiv($t, Clock::$hz);
    $rem = $t % Clock::$hz;
    return $sec * 1000000000 + intdiv($rem * 1000000, Clock::$khz);
}

// Unix time in whole seconds. (Nanoseconds since 1970 don't fit in an
// aphp int: they need ~61 bits; ints are 61-bit signed.)
function time_real_sec(): int
{
    return Clock::$epoch0 + intdiv(time_boot_ns(), 1000000000);
}

// Is $clk one of the wall-clock (CLOCK_REALTIME-based) clocks?
function clock_is_real(int $clk): bool
{
    return $clk == 0 || $clk == 5 || $clk == 8 || $clk == 11;
}

// Write a struct timespec for $clk at kernel/user address $ts.
function clock_write_timespec(int $clk, int $ts): void
{
    $b = time_boot_ns();
    $sec = intdiv($b, 1000000000);
    if (clock_is_real($clk)) {
        $sec += Clock::$epoch0;
    }
    wr64($ts, $sec);
    wr64($ts + 8, $b % 1000000000);
}

function cmos_read(int $reg): int
{
    outb(0x70, $reg);
    return inb(0x71);
}

function bcd(int $v): int
{
    return ($v & 0x0F) + intdiv($v, 16) * 10;
}

// Days since 1970-01-01 for a proleptic Gregorian date (H. Hinnant).
function days_from_civil(int $y, int $m, int $d): int
{
    if ($m <= 2) {
        $y -= 1;
    }
    $era = intdiv($y, 400);
    $yoe = $y - $era * 400;
    $mp = $m + 9;
    if ($m > 2) {
        $mp = $m - 3;
    }
    $doy = intdiv(153 * $mp + 2, 5) + $d - 1;
    $doe = $yoe * 365 + intdiv($yoe, 4) - intdiv($yoe, 100) + $doy;
    return $era * 146097 + $doe - 719468;
}

function rtc_init(): void
{
    $spins = 0;
    while ((cmos_read(0x0A) & 0x80) != 0 && $spins < 1000000) {
        $spins++;
    }
    $sec = cmos_read(0x00);
    $min = cmos_read(0x02);
    $hour = cmos_read(0x04);
    $day = cmos_read(0x07);
    $mon = cmos_read(0x08);
    $year = cmos_read(0x09);
    $b = cmos_read(0x0B);
    $pm = ($hour & 0x80) != 0;
    $hour &= 0x7F;
    if (($b & 0x04) == 0) {
        $sec = bcd($sec);
        $min = bcd($min);
        $hour = bcd($hour);
        $day = bcd($day);
        $mon = bcd($mon);
        $year = bcd($year);
    }
    if (($b & 0x02) == 0) {
        // 12-hour mode
        if ($hour == 12) {
            $hour = 0;
        }
        if ($pm) {
            $hour += 12;
        }
    }
    $year += 2000;
    Clock::$epoch0 = days_from_civil($year, $mon, $day) * 86400 + $hour * 3600 + $min * 60 + $sec
        - intdiv(time_boot_ns(), 1000000000);
}
