<?php
// Writable ramfs, like Linux's initramfs root: files from the cpio archive
// are used in place until written, then copied into kernel-owned pages.
//
// Per-inode extras live beside the inode table:
//   RamW::$cap[i]   bytes of kernel-owned data (0 = data, if any, points
//                   into the boot module and is not ours). Kernel-owned
//                   data lives in a kernel window (mm/kwin.php): it grows
//                   in place and its pages can be mapped into processes.
//   RamW::$maps[i]  user mappings (VMAs) of the inode: like open files,
//                   they keep an unlinked inode alive
// An inode's name length doubles as its liveness:
//   >= 0  live      -1  unlinked but still open     -2  free slot

const INO_DEAD = -1;
const INO_FREE = -2;

final class RamW
{
    public static int $cap = 0;       // 8 bytes per inode
    public static int $maps = 0;      // 8 bytes per inode
    public static int $tgt = 0;       // symlink target scratch
    public static int $pool = 0;      // name storage, bump allocated
    public static int $pool_left = 0;
    public static int $a = 0;         // scratch path buffers
    public static int $alen = 0;
}

function ramw_init(): void
{
    RamW::$cap = kpage_alloc(intdiv(MAX_INODES * 8, PAGE));
    RamW::$maps = kpage_alloc(intdiv(MAX_INODES * 8, PAGE));
    RamW::$a = kpage_alloc(1);
    RamW::$tgt = kpage_alloc(1);
}

function ino_cap(int $i): int { return rd64(RamW::$cap + $i * 8); }
function ino_set_cap(int $i, int $c): void { wr64(RamW::$cap + $i * 8, $c); }
function ino_set(int $i, int $field, int $v): void { wr64(ino_rec($i) + $field, $v); }
function ino_live(int $i): bool { return ino_namelen($i) >= 0; }
function ino_maps(int $i): int { return rd64(RamW::$maps + $i * 8); }

function ino_map_get(int $i): void
{
    if ($i >= 0) {
        wr64(RamW::$maps + $i * 8, ino_maps($i) + 1);
    }
}

function ino_map_put(int $i): void
{
    if ($i < 0) {
        return;
    }
    wr64(RamW::$maps + $i * 8, ino_maps($i) - 1);
    ramw_last_close($i);
}

// Bytes for a name; names are never freed (renames just re-point).
function ramw_name_alloc(int $src, int $n): int
{
    if ($n > RamW::$pool_left) {
        $pages = 16;
        if ($n > $pages * PAGE) {
            $pages = intdiv($n + PAGE - 1, PAGE);
        }
        RamW::$pool = kpage_alloc($pages);
        if (RamW::$pool == 0) {
            return 0;
        }
        RamW::$pool_left = $pages * PAGE;
    }
    $p = RamW::$pool;
    kmemcpy($p, $src, $n);
    RamW::$pool = $p + $n;
    RamW::$pool_left = RamW::$pool_left - $n;
    return $p;
}

// New inode named [$name, $name+$len). Returns its index or -errno.
function ramw_create(int $name, int $len, int $mode, int $rdev): int
{
    $np = ramw_name_alloc($name, $len);
    if ($np == 0 && $len > 0) {
        return -ENOMEM;
    }
    $i = 0;
    while ($i < Ramfs::$count) {
        if (ino_namelen($i) == INO_FREE) {
            break;
        }
        $i++;
    }
    if ($i == Ramfs::$count) {
        if (Ramfs::$count >= MAX_INODES) {
            return -ENOSPC;
        }
        Ramfs::$count = Ramfs::$count + 1;
    }
    $r = ino_rec($i);
    wr64($r, $np);
    wr64($r + 8, $len);
    wr64($r + 16, $mode);
    wr64($r + 24, 0);
    wr64($r + 32, 0);
    wr64($r + 40, $i + 1);
    wr64($r + 48, time_real_sec());
    wr64($r + 56, $rdev);
    ino_set_cap($i, 0);
    wr64(RamW::$maps + $i * 8, 0);
    return $i;
}

function ramw_free_data(int $i): void
{
    $cap = ino_cap($i);
    if ($cap > 0) {
        kwin_free(ino_data($i), $cap);
    }
    ino_set_cap($i, 0);
    ino_set($i, 24, 0);
    ino_set($i, 32, 0);
}

function ramw_release_slot(int $i): void
{
    ramw_free_data($i);
    ino_set($i, 8, INO_FREE);
    ino_set($i, 16, 0);
}

function ino_open_count(int $i): int
{
    $n = 0;
    $k = 0;
    while ($k < NR_OFILES) {
        $of = Fd::$files + $k * OFILE_SIZE;
        if (rd64($of + OF_REF) != 0 && rd64($of + OF_INO) == $i) {
            $n++;
        }
        $k++;
    }
    return $n;
}

// Called as an open file description goes away.
function ramw_last_close(int $i): void
{
    if ($i >= 0 && $i < Ramfs::$count && ino_namelen($i) == INO_DEAD && ino_maps($i) <= 0 && ino_open_count($i) == 0) {
        ramw_release_slot($i);
    }
}

// Make $size bytes of kernel-owned data available (keeping the contents).
// The first time, boot-module data is copied into a fresh window.
function ramw_reserve(int $i, int $size): int
{
    $cap = ino_cap($i);
    if ($cap > 0 && $size <= $cap) {
        return 0;
    }
    if ($size > KWIN_SIZE) {
        return -27; // EFBIG
    }
    $win = ino_data($i);
    if ($cap == 0) {
        $win = kwin_alloc();
        if ($win == 0) {
            return -ENOSPC;
        }
        $old = ino_size($i);
        $need = $size;
        if ($old > $need) {
            $need = $old;
        }
        if ($need < PAGE) {
            $need = PAGE;
        }
        if (!kwin_grow($win, 0, $need)) {
            kwin_free($win, $need);
            return -ENOSPC;
        }
        if ($old > 0) {
            kmemcpy($win, ino_data($i), $old);
        }
        ino_set($i, 24, $win);
        ino_set_cap($i, page_up($need));
        return 0;
    }
    if (!kwin_grow($win, $cap, $size)) {
        return -ENOSPC;
    }
    ino_set_cap($i, page_up($size));
    return 0;
}

// The inode's data as window-backed pages (for mmap). -errno on failure.
function ramw_own(int $i): int
{
    if (ino_cap($i) > 0) {
        return 0;
    }
    return ramw_reserve($i, ino_size($i));
}

function ramw_truncate(int $i, int $len): int
{
    if (ino_is($i, S_IFDIR)) {
        return -EISDIR;
    }
    if (!ino_is($i, S_IFREG) || proc_kind($i) != 0) {
        return -EINVAL;
    }
    if ($len < 0) {
        return -EINVAL;
    }
    $old = ino_size($i);
    if ($len > $old) {
        $r = ramw_reserve($i, $len);
        if ($r < 0) {
            return $r;
        }
        kmemset(ino_data($i) + $old, 0, $len - $old);
    } else if ($len < $old && ino_cap($i) == 0) {
        // Shrinking a boot-module file: just shorten the view.
        if ($len == 0) {
            ino_set($i, 24, 0);
        }
    } else if ($len < $old) {
        // Drop whole pages past the end; zero the tail of the last one so
        // a later extension (or a mapping) reads zeros there.
        $cap = ino_cap($i);
        $keep = page_up($len);
        if ($keep < PAGE) {
            $keep = PAGE;
        }
        if ($keep < $cap) {
            kwin_shrink(ino_data($i), $keep, $cap);
            ino_set_cap($i, $keep);
        }
        kmemset(ino_data($i) + $len, 0, page_up($len) - $len);
    }
    ino_set($i, 32, $len);
    ino_set($i, 48, time_real_sec());
    return 0;
}

// Write user bytes at $off. Returns bytes written or -errno.
function ramw_write(int $i, int $off, int $buf, int $n): int
{
    if ($n == 0) {
        return 0;
    }
    $size = ino_size($i);
    $end = $off + $n;
    if ($end > $size || ino_cap($i) == 0) {
        $need = $end;
        if ($size > $need) {
            $need = $size;
        }
        $r = ramw_reserve($i, $need);
        if ($r < 0) {
            return $r;
        }
    }
    if ($off > $size) {
        kmemset(ino_data($i) + $size, 0, $off - $size);
    }
    kmemcpy(ino_data($i) + $off, $buf, $n);
    if ($end > $size) {
        ino_set($i, 32, $end);
    }
    ino_set($i, 48, time_real_sec());
    return $n;
}

// ---- name operations -----------------------------------------------------

// Can this name be created / removed? (procfs is synthesized, "/" fixed,
// a mountpoint is busy, and nothing changes on a read-only mount.)
function ramw_name_ok(int $name, int $len): int
{
    if ($len == 0) {
        return -EBUSY;
    }
    if ($len >= 4 && mem_eq_str($name, 4, "proc") && ($len == 4 || rd8($name + 4) == 47)) {
        return -EACCES;
    }
    if (mnt_at($name, $len) != 0) {
        return -EBUSY;
    }
    if (mnt_ro($name, $len)) {
        return -EROFS;
    }
    return 0;
}

// Parent directory of a normalized name (no leading slash).
function ramw_parent(int $name, int $len): int
{
    $k = $len - 1;
    while ($k >= 0 && rd8($name + $k) != 47) {
        $k--;
    }
    if ($k < 0) {
        return 0;   // the root
    }
    return ramfs_find($name, $k);
}

// Resolve a user path whose last component must not exist yet; leaves the
// normalized name in RamW::$a / RamW::$alen.
function ramw_resolve_new(int $dirfd, int $upath): int
{
    $ino = resolve_user($dirfd, $upath, false);
    if ($ino >= 0) {
        return -EEXIST;
    }
    if ($ino != -ENOENT || !Path::$miss_last) {
        return $ino;
    }
    $r = ramw_name_ok(Path::$out, Path::$outlen);
    if ($r < 0) {
        return $r;
    }
    $p = ramw_parent(Path::$out, Path::$outlen);
    if ($p < 0) {
        return -ENOENT;
    }
    if (!ino_is($p, S_IFDIR)) {
        return -ENOTDIR;
    }
    kmemcpy(RamW::$a, Path::$out, Path::$outlen);
    RamW::$alen = Path::$outlen;
    return 0;
}

// Does directory $d have any live children?
function ramw_dir_empty(int $d): bool
{
    $dn = ino_name($d);
    $dl = ino_namelen($d);
    $i = 1;
    while ($i < Ramfs::$count) {
        $l = ino_namelen($i);
        if ($i != $d && $l > $dl && mem_eq(ino_name($i), $dn, $dl) && rd8(ino_name($i) + $dl) == 47) {
            return false;
        }
        $i++;
    }
    return true;
}

function ramw_remove(int $i): void
{
    if (ino_open_count($i) > 0 || ino_maps($i) > 0) {
        ino_set($i, 8, INO_DEAD);
    } else {
        ramw_release_slot($i);
    }
}

function sys_mkdirat(int $dirfd, int $upath, int $mode): int
{
    $r = ramw_resolve_new($dirfd, $upath);
    if ($r < 0) {
        return $r;
    }
    $i = ramw_create(RamW::$a, RamW::$alen, S_IFDIR | ($mode & ~Proc::$umask & 0xFFF), 0);
    if ($i < 0) {
        return $i;
    }
    return 0;
}

function sys_mknodat(int $dirfd, int $upath, int $mode, int $dev): int
{
    $type = $mode & S_IFMT;
    if ($type == 0) {
        $type = S_IFREG;
    }
    if ($type != S_IFREG && $type != S_IFCHR && $type != S_IFIFO) {
        return -EPERM;
    }
    if ($type == S_IFIFO) {
        $dev = 0;
    }
    $r = ramw_resolve_new($dirfd, $upath);
    if ($r < 0) {
        return $r;
    }
    $i = ramw_create(RamW::$a, RamW::$alen, $type | ($mode & ~Proc::$umask & 0xFFF), $dev & 0xFFFF);
    if ($i < 0) {
        return $i;
    }
    return 0;
}

function sys_symlinkat(int $utarget, int $dirfd, int $upath): int
{
    // The target is copied first: resolving the link path reuses Path::$src.
    $tlen = copy_user_path($utarget, Path::$tmp);
    if ($tlen < 0) {
        return $tlen;
    }
    if ($tlen == 0) {
        return -ENOENT;
    }
    kmemcpy(RamW::$tgt, Path::$tmp, $tlen);  // resolve_user reuses Path::$tmp
    $r = ramw_resolve_new($dirfd, $upath);
    if ($r < 0) {
        return $r;
    }
    $i = ramw_create(RamW::$a, RamW::$alen, S_IFLNK | 0x1FF, 0);
    if ($i < 0) {
        return $i;
    }
    $r = ramw_reserve($i, $tlen);
    if ($r < 0) {
        ramw_release_slot($i);
        return $r;
    }
    kmemcpy(ino_data($i), RamW::$tgt, $tlen);
    ino_set($i, 32, $tlen);
    return 0;
}

const AT_REMOVEDIR = 0x200;

function sys_unlinkat(int $dirfd, int $upath, int $flags): int
{
    $ino = resolve_user($dirfd, $upath, false);
    if ($ino < 0) {
        return $ino;
    }
    $r = ramw_name_ok(ino_name($ino), ino_namelen($ino));
    if ($r < 0) {
        return $r;
    }
    if (($flags & AT_REMOVEDIR) != 0) {
        if (!ino_is($ino, S_IFDIR)) {
            return -ENOTDIR;
        }
        if (!ramw_dir_empty($ino)) {
            return -ENOTEMPTY;
        }
    } else if (ino_is($ino, S_IFDIR)) {
        return -EISDIR;
    }
    ramw_remove($ino);
    return 0;
}

// Point inode $i (and, for a directory, everything below it) at the name
// [$new, $new+$nlen).
function ramw_rename_tree(int $i, int $new, int $nlen): int
{
    $on = ino_name($i);
    $ol = ino_namelen($i);
    if (ino_is($i, S_IFDIR)) {
        $k = 1;
        while ($k < Ramfs::$count) {
            $l = ino_namelen($k);
            if ($k != $i && $l > $ol && mem_eq(ino_name($k), $on, $ol) && rd8(ino_name($k) + $ol) == 47) {
                // new prefix + old suffix, assembled in Path::$tmp
                if ($nlen + $l - $ol >= PATH_MAX) {
                    return -ENAMETOOLONG;
                }
                kmemcpy(Path::$tmp, $new, $nlen);
                kmemcpy(Path::$tmp + $nlen, ino_name($k) + $ol, $l - $ol);
                $p = ramw_name_alloc(Path::$tmp, $nlen + $l - $ol);
                if ($p == 0) {
                    return -ENOMEM;
                }
                ino_set($k, 0, $p);
                ino_set($k, 8, $nlen + $l - $ol);
            }
            $k++;
        }
    }
    $p = ramw_name_alloc($new, $nlen);
    if ($p == 0) {
        return -ENOMEM;
    }
    ino_set($i, 0, $p);
    ino_set($i, 8, $nlen);
    return 0;
}

function sys_renameat2(int $odir, int $opath, int $ndir, int $npath, int $flags): int
{
    if (($flags & ~1) != 0) {
        return -EINVAL;     // only RENAME_NOREPLACE
    }
    $src = resolve_user($odir, $opath, false);
    if ($src < 0) {
        return $src;
    }
    $r = ramw_name_ok(ino_name($src), ino_namelen($src));
    if ($r < 0) {
        return $r;
    }
    $dst = resolve_user($ndir, $npath, false);
    if ($dst < 0) {
        if ($dst != -ENOENT || !Path::$miss_last) {
            return $dst;
        }
        $p = ramw_parent(Path::$out, Path::$outlen);
        if ($p < 0) {
            return -ENOENT;
        }
        if (!ino_is($p, S_IFDIR)) {
            return -ENOTDIR;
        }
    } else {
        if ($dst == $src) {
            return 0;
        }
        if (($flags & 1) != 0) {
            return -EEXIST;
        }
        if (ino_is($src, S_IFDIR)) {
            if (!ino_is($dst, S_IFDIR)) {
                return -ENOTDIR;
            }
            if (!ramw_dir_empty($dst)) {
                return -ENOTEMPTY;
            }
        } else if (ino_is($dst, S_IFDIR)) {
            return -EISDIR;
        }
    }
    $r = ramw_name_ok(Path::$out, Path::$outlen);
    if ($r < 0) {
        return $r;
    }
    kmemcpy(RamW::$a, Path::$out, Path::$outlen);
    RamW::$alen = Path::$outlen;
    // Renames stay within one mount, and don't carry mounts along.
    if (mnt_of_ino($src) != mnt_of(RamW::$a, RamW::$alen)) {
        return -EXDEV;
    }
    if (ino_is($src, S_IFDIR) && mnt_below(ino_name($src), ino_namelen($src))) {
        return -EBUSY;
    }
    // A directory can't move inside itself.
    $sl = ino_namelen($src);
    if (ino_is($src, S_IFDIR) && RamW::$alen > $sl && mem_eq(RamW::$a, ino_name($src), $sl)
        && rd8(RamW::$a + $sl) == 47) {
        return -EINVAL;
    }
    if ($dst >= 0) {
        ramw_remove($dst);
    }
    return ramw_rename_tree($src, RamW::$a, RamW::$alen);
}

function sys_fchmodat(int $dirfd, int $upath, int $mode): int
{
    $ino = resolve_user($dirfd, $upath, true);
    if ($ino < 0) {
        return $ino;
    }
    return ramw_chmod($ino, $mode);
}

function ramw_chmod(int $ino, int $mode): int
{
    if (proc_kind($ino) != 0) {
        return -EPERM;
    }
    if (ino_ro($ino)) {
        return -EROFS;
    }
    ino_set($ino, 16, (ino_mode($ino) & S_IFMT) | ($mode & 0xFFF));
    return 0;
}

function sys_fchmod(int $fd, int $mode): int
{
    $ino = fd_ino($fd);
    if ($ino < 0) {
        return -EBADF;
    }
    return ramw_chmod($ino, $mode);
}

function sys_truncate(int $upath, int $len): int
{
    $ino = resolve_user(AT_FDCWD, $upath, true);
    if ($ino < 0) {
        return $ino;
    }
    if (ino_is($ino, S_IFREG) && ino_ro($ino)) {
        return -EROFS;
    }
    return ramw_truncate($ino, $len);
}

function sys_ftruncate(int $fd, int $len): int
{
    $of = fd_file($fd);
    if ($of == 0 || rd64($of + OF_PIPE) != 0) {
        return -EBADF;
    }
    if ((rd64($of + OF_FLAGS) & O_ACCMODE) == 0) {
        return -EINVAL;
    }
    return ramw_truncate(rd64($of + OF_INO), $len);
}

const FALLOC_FL_KEEP_SIZE = 1;
const FALLOC_FL_PUNCH_HOLE = 2;
const FALLOC_FL_ZERO_RANGE = 16;

// fallocate: ramfs files are backed by RAM as soon as they have a size,
// so allocating just extends the file. Punching or zeroing a hole zeroes
// the bytes (reads see zeros, as on Linux) but doesn't give memory back.
function sys_fallocate(int $fd, int $mode, int $off, int $len): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    if ((rd64($of + OF_FLAGS) & O_ACCMODE) == 0) {
        return -EBADF;
    }
    if ($off < 0 || $len <= 0) {
        return -EINVAL;
    }
    $ino = rd64($of + OF_INO);
    if (rd64($of + OF_PIPE) != 0 || rd64($of + OF_KIND) != 0) {
        return -ESPIPE;
    }
    if (ino_is($ino, S_IFDIR)) {
        return -EISDIR;
    }
    if (!ino_is($ino, S_IFREG) || proc_kind($ino) != 0) {
        return -ENODEV;
    }
    $end = $off + $len;
    $size = ino_size($ino);
    if ($mode == 0) {
        if ($end > $size) {
            return ramw_truncate($ino, $end);
        }
        return 0;
    }
    if ($mode == FALLOC_FL_KEEP_SIZE) {
        return 0;
    }
    $punch = $mode == (FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE);
    $zero = ($mode & ~FALLOC_FL_KEEP_SIZE) == FALLOC_FL_ZERO_RANGE;
    if (!$punch && !$zero) {
        return -EOPNOTSUPP;
    }
    if ($zero && ($mode & FALLOC_FL_KEEP_SIZE) == 0 && $end > $size) {
        $r = ramw_truncate($ino, $end);
        if ($r < 0) {
            return $r;
        }
        $size = $end;
    }
    if ($end > $size) {
        $end = $size;
    }
    if ($off < $end) {
        $r = ramw_own($ino);
        if ($r < 0) {
            return $r;
        }
        kmemset(ino_data($ino) + $off, 0, $end - $off);
    }
    return 0;
}

// utimensat: only the modification time is kept.
function sys_utimensat(int $dirfd, int $upath, int $times, int $flags): int
{
    $ino = 0;
    if ($upath == 0) {
        $ino = fd_ino($dirfd);
        if ($ino < 0) {
            return -EBADF;
        }
    } else {
        $ino = resolve_user($dirfd, $upath, ($flags & AT_SYMLINK_NOFOLLOW) == 0);
        if ($ino < 0) {
            return $ino;
        }
    }
    if (ino_ro($ino)) {
        return -EROFS;
    }
    $t = time_real_sec();
    if ($times != 0) {
        if (!user_ok($times, 32)) {
            return -EFAULT;
        }
        $ns = rd64($times + 24);
        if ($ns == 0x3FFFFFFE) {        // UTIME_OMIT
            return 0;
        }
        if ($ns != 0x3FFFFFFF) {        // not UTIME_NOW
            $t = rd64($times + 16);
        }
    }
    ino_set($ino, 48, $t);
    return 0;
}

function sys_utimes(int $upath, int $tv): int
{
    $ino = resolve_user(AT_FDCWD, $upath, true);
    if ($ino < 0) {
        return $ino;
    }
    $t = time_real_sec();
    if ($tv != 0) {
        if (!user_ok($tv, 32)) {
            return -EFAULT;
        }
        $t = rd64($tv + 16);
    }
    ino_set($ino, 48, $t);
    return 0;
}

// Open with O_CREAT of a name that doesn't exist yet.
function ramw_open_create(int $mode): int
{
    if (!Path::$miss_last) {
        return -ENOENT;
    }
    $r = ramw_name_ok(Path::$out, Path::$outlen);
    if ($r < 0) {
        return $r;
    }
    $p = ramw_parent(Path::$out, Path::$outlen);
    if ($p < 0) {
        return -ENOENT;
    }
    if (!ino_is($p, S_IFDIR)) {
        return -ENOTDIR;
    }
    return ramw_create(Path::$out, Path::$outlen, S_IFREG | ($mode & ~Proc::$umask & 0xFFF), 0);
}

// An anonymous, already-unlinked regular file (memfd, MAP_SHARED|MAP_ANON
// memory, DRM buffers). It lives while open or mapped.
function ramw_create_anon(int $mode): int
{
    $i = ramw_create(0, 0, S_IFREG | ($mode & 0xFFF), 0);
    if ($i >= 0) {
        ino_set($i, 8, INO_DEAD);
    }
    return $i;
}
