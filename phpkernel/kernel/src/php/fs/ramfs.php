<?php
// Read-only root filesystem built from the initramfs (cpio "newc") that
// Limine loads as a module. File data stays where the bootloader put it;
// this only builds an inode table pointing into it.
//
// Inode record (64 bytes):
//   0 name ptr    8 name len   16 mode   24 data ptr
//  32 size       40 ino        48 mtime  56 rdev
// Names are full paths relative to "/", no leading or trailing slash; the
// root directory is inode 0 with an empty name.

const S_IFMT = 0xF000;
const S_IFDIR = 0x4000;
const S_IFREG = 0x8000;
const S_IFLNK = 0xA000;
const S_IFCHR = 0x2000;

const INODE_SIZE = 64;
const MAX_INODES = 16384;

final class Ramfs
{
    public static int $tab = 0;
    public static int $count = 0;
    public static int $names = 0;     // storage for synthesized names
    public static int $names_used = 0;
}

function ino_rec(int $i): int
{
    return Ramfs::$tab + $i * INODE_SIZE;
}
function ino_name(int $i): int { return rd64(ino_rec($i)); }
function ino_namelen(int $i): int { return rd64(ino_rec($i) + 8); }
function ino_mode(int $i): int { return rd64(ino_rec($i) + 16); }
function ino_data(int $i): int { return rd64(ino_rec($i) + 24); }
function ino_size(int $i): int { return rd64(ino_rec($i) + 32); }
function ino_num(int $i): int { return rd64(ino_rec($i) + 40); }
function ino_mtime(int $i): int { return rd64(ino_rec($i) + 48); }
function ino_rdev(int $i): int { return rd64(ino_rec($i) + 56); }
function ino_is(int $i, int $type): bool { return (ino_mode($i) & S_IFMT) == $type; }

function ino_add(int $name, int $len, int $mode, int $data, int $size, int $mtime, int $rdev): int
{
    if (Ramfs::$count >= MAX_INODES) {
        return -1;
    }
    $i = Ramfs::$count;
    $r = ino_rec($i);
    wr64($r, $name);
    wr64($r + 8, $len);
    wr64($r + 16, $mode);
    wr64($r + 24, $data);
    wr64($r + 32, $size);
    wr64($r + 40, $i + 1);
    wr64($r + 48, $mtime);
    wr64($r + 56, $rdev);
    Ramfs::$count = $i + 1;
    return $i;
}

function cpio_hex(int $p): int
{
    $v = 0;
    $i = 0;
    while ($i < 8) {
        $c = rd8($p + $i);
        $d = 0;
        if ($c >= 48 && $c <= 57) {
            $d = $c - 48;
        } else if ($c >= 97 && $c <= 102) {
            $d = $c - 87;
        } else if ($c >= 65 && $c <= 70) {
            $d = $c - 55;
        }
        $v = ($v << 4) | $d;
        $i++;
    }
    return $v;
}

function mem_eq(int $a, int $b, int $n): bool
{
    $i = 0;
    while ($i < $n) {
        if (rd8($a + $i) != rd8($b + $i)) {
            return false;
        }
        $i++;
    }
    return true;
}

function mem_eq_str(int $a, int $n, string $s): bool
{
    $p = cstr_ptr($s);
    if (kstrlen($p) != $n) {
        return false;
    }
    return mem_eq($a, $p, $n);
}

// Exact-name lookup; -1 if absent.
function ramfs_find(int $name, int $len): int
{
    $i = 0;
    $n = Ramfs::$count;
    while ($i < $n) {
        if (ino_namelen($i) == $len && mem_eq(ino_name($i), $name, $len)) {
            return $i;
        }
        $i++;
    }
    return -1;
}

function ramfs_find_str(string $s): int
{
    $p = cstr_ptr($s);
    return ramfs_find($p, kstrlen($p));
}

// Parse one cpio archive. Returns the number of entries added.
function ramfs_load_cpio(int $base, int $size): int
{
    $off = 0;
    $added = 0;
    while ($off + 110 <= $size) {
        $h = $base + $off;
        if (!mem_eq_str($h, 6, "070701") && !mem_eq_str($h, 6, "070702")) {
            klog("initramfs: bad cpio magic at offset ");
            kput_dec($off);
            kputs("\n");
            return $added;
        }
        $mode = cpio_hex($h + 14);
        $mtime = cpio_hex($h + 46);
        $fsize = cpio_hex($h + 54);
        $rmaj = cpio_hex($h + 78);
        $rmin = cpio_hex($h + 86);
        $nsize = cpio_hex($h + 94);
        $name = $h + 110;
        $nlen = $nsize - 1;
        $data = $base + ((($off + 110 + $nsize) + 3) & ~3);
        $next = ((($data - $base) + $fsize) + 3) & ~3;
        if (mem_eq_str($name, $nlen, "TRAILER!!!")) {
            return $added;
        }
        // Normalize "./x", "/x", "x/" to "x"; "." is the root.
        while ($nlen > 0 && (rd8($name) == 47 || ($nlen >= 2 && rd8($name) == 46 && rd8($name + 1) == 47))) {
            if (rd8($name) == 47) {
                $name++;
                $nlen--;
            } else {
                $name += 2;
                $nlen -= 2;
            }
        }
        while ($nlen > 0 && rd8($name + $nlen - 1) == 47) {
            $nlen--;
        }
        if ($nlen == 1 && rd8($name) == 46) {
            $nlen = 0;
        }
        if ($nlen == 0) {
            wr64(ino_rec(0) + 16, $mode); // root dir permissions
        } else {
            $old = ramfs_find($name, $nlen);
            if ($old >= 0) {
                // Later archives override earlier entries, like Linux.
                $r = ino_rec($old);
                wr64($r + 16, $mode);
                wr64($r + 24, $data);
                wr64($r + 32, $fsize);
                wr64($r + 48, $mtime);
                wr64($r + 56, ($rmaj << 8) | $rmin);
            } else if (ino_add($name, $nlen, $mode, $data, $fsize, $mtime, ($rmaj << 8) | $rmin) >= 0) {
                $added++;
            }
        }
        $off = $next;
    }
    return $added;
}

function ramfs_name_store(string $s): int
{
    $p = cstr_ptr($s);
    $n = kstrlen($p);
    $dst = Ramfs::$names + Ramfs::$names_used;
    kmemcpy($dst, $p, $n);
    Ramfs::$names_used = Ramfs::$names_used + $n;
    return $dst;
}

// Add a node for a path given as a literal unless the archive provided it.
function ramfs_ensure(string $path, int $mode, int $rdev): int
{
    $i = ramfs_find_str($path);
    if ($i >= 0) {
        return $i;
    }
    $p = cstr_ptr($path);
    $n = kstrlen($p);
    return ino_add(ramfs_name_store($path), $n, $mode, 0, 0, Clock::$epoch0, $rdev);
}

function ramfs_init(): void
{
    Ramfs::$tab = kpage_alloc(intdiv(MAX_INODES * INODE_SIZE, PAGE));
    Ramfs::$names = kpage_alloc(1);
    ramw_init();
    ino_add(Ramfs::$names, 0, S_IFDIR | 0x1ED, 0, 0, Clock::$epoch0, 0); // "/", 0755

    $m = boot_module_count();
    $i = 0;
    while ($i < $m) {
        $n = ramfs_load_cpio(boot_module_addr($i), boot_module_size($i));
        klog("Unpacking initramfs ");
        kputz(boot_module_path($i));
        kputs(": ");
        kput_dec($n);
        kputs(" entries, ");
        kput_dec(intdiv(boot_module_size($i), 1024));
        kputs("K\n");
        $i++;
    }

    // Devices and procfs bits every program expects.
    ramfs_ensure("dev", S_IFDIR | 0x1ED, 0);
    ramfs_ensure("dev/console", S_IFCHR | 0x180, (5 << 8) | 1);
    ramfs_ensure("dev/tty", S_IFCHR | 0x1B6, (5 << 8) | 0);
    ramfs_ensure("dev/ptmx", S_IFCHR | 0x1B6, (5 << 8) | 2);
    ramfs_ensure("dev/pts", S_IFDIR | 0x1ED, 0);
    ramfs_ensure("dev/pts/ptmx", S_IFCHR, (5 << 8) | 2);
    ramfs_ensure("dev/null", S_IFCHR | 0x1B6, (1 << 8) | 3);
    ramfs_ensure("dev/zero", S_IFCHR | 0x1B6, (1 << 8) | 5);
    ramfs_ensure("dev/random", S_IFCHR | 0x1B6, (1 << 8) | 8);
    ramfs_ensure("dev/urandom", S_IFCHR | 0x1B6, (1 << 8) | 9);
    ramfs_ensure("dev/shm", S_IFDIR | 0x3FF, 0);     // 1777
    ramfs_ensure("dev/dri", S_IFDIR | 0x1ED, 0);
    ramfs_ensure("dev/dri/card0", S_IFCHR | 0x1B6, 226 << 8);
    ramfs_ensure("dev/input", S_IFDIR | 0x1ED, 0);
    ramfs_ensure("dev/input/event0", S_IFCHR | 0x1B0, (13 << 8) | 64);
    ramfs_ensure("dev/input/event1", S_IFCHR | 0x1B0, (13 << 8) | 65);
    ramfs_ensure("tmp", S_IFDIR | 0x3FF, 0);         // 1777
    ramfs_ensure("proc", S_IFDIR | 0x16D, 0);
    ramfs_ensure("sys", S_IFDIR | 0x16D, 0);
    ramfs_ensure("proc/self", S_IFDIR | 0x16D, 0);
    ramfs_ensure("proc/self/exe", S_IFLNK | 0x1FF, 0);
    ramfs_ensure("proc/self/fd", S_IFDIR | 0x16D, 0);
    procfs_init();
}
