<?php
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

