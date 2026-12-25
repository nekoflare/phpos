<?php
// Mount table: mount(2), umount2(2), /proc/mounts, /proc/<pid>/mountinfo.
//
// The namespace is a single path-keyed inode table, so a mount is
// bookkeeping laid over a directory of it rather than a separate tree:
//  - Mounting tmpfs or ramfs on a directory hides what was there. Its
//    descendants are renamed into a stash, "\0<slot>/<relative name>",
//    which no user path can reach (user paths can't contain NUL), and the
//    directory takes the new filesystem's root mode. Open files on hidden
//    inodes keep working, as on Linux. Unmounting deletes what the mount
//    held and moves the stash back.
//  - proc and devtmpfs are synthesized at /proc and /dev. Mounting them
//    again there stacks another entry over the same contents.
//  - A name belongs to the mount with the longest target that prefixes it
//    (the most recent one when mounts are stacked). That mount gives the
//    name its st_dev and statfs, and decides MS_RDONLY, MS_NODEV and
//    MS_NOEXEC.
//
// Entry (64 bytes):
//   0 id (0 = free)  8 parent id  16 fs type  24 MS_* flags
//  32 st_dev        40 the directory's mode before the mount
//  48 root mode given with mode= (-1 = default)
//  56 strings page: target length at 0, source length at 8, target name
//     (no leading '/') at 16, source at MNT_SRC

const MS_RDONLY = 1;
const MS_NOSUID = 2;
const MS_NODEV = 4;
const MS_NOEXEC = 8;
const MS_SYNCHRONOUS = 16;
const MS_REMOUNT = 32;
const MS_MANDLOCK = 64;
const MS_DIRSYNC = 128;
const MS_NOSYMFOLLOW = 256;
const MS_NOATIME = 1024;
const MS_NODIRATIME = 2048;
const MS_BIND = 4096;
const MS_MOVE = 8192;
const MS_REC = 16384;
const MS_SILENT = 32768;
const MS_UNBINDABLE = 0x20000;
const MS_PRIVATE = 0x40000;
const MS_SLAVE = 0x80000;
const MS_SHARED = 0x100000;
const MS_RELATIME = 0x200000;
const MS_STRICTATIME = 0x1000000;
const MS_LAZYTIME = 0x2000000;
const MS_MGC_MSK = 0xFFFF0000;
const MS_MGC_VAL = 0xC0ED0000;
// Flags a mount keeps (and a remount may change).
// RDONLY, NOSUID, NODEV, NOEXEC, SYNCHRONOUS, DIRSYNC, NOSYMFOLLOW, NOATIME,
// NODIRATIME, RELATIME, STRICTATIME, LAZYTIME.
const MS_PERMNT = 0x3200D9F;
const MS_ATIME_MASK = 0x1200400;    // NOATIME | RELATIME | STRICTATIME

const MNT_FORCE = 1;
const MNT_DETACH = 2;
const MNT_EXPIRE = 4;
const UMOUNT_NOFOLLOW = 8;

const FS_ROOTFS = 1;
const FS_TMPFS = 2;
const FS_RAMFS = 3;
const FS_PROC = 4;
const FS_DEVTMPFS = 5;
const FS_SYSFS = 6;
const FS_DEVPTS = 7;
const DEVPTS_SUPER_MAGIC = 0x1CD1;
const SYSFS_MAGIC = 0x62656572;

const NR_MOUNTS = 32;
const MNT_SIZE = 64;
const MNT_ID = 0;
const MNT_PARENT = 8;
const MNT_FS = 16;
const MNT_FLAGS = 24;
const MNT_DEV = 32;
const MNT_OLDMODE = 40;
const MNT_MODE = 48;
const MNT_STR = 56;
const MNT_TNAME = 16;
const MNT_SRC = 3072;
const MNT_SRC_MAX = 1023;

const PROC_SUPER_MAGIC = 0x9FA0;
const TMPFS_MAGIC = 0x01021994;
const RAMFS_MAGIC = 0x858458F6;

final class Mnt
{
    public static int $tab = 0;
    public static int $nextid = 1;
    public static int $type = 0;    // scratch: fs type string from userspace
    public static int $data = 0;    // scratch: option string
    public static int $src = 0;     // scratch: source string
    public static int $srclen = 0;
    public static int $tname = 0;   // scratch: target name
    public static int $tlen = 0;
    public static int $mode = -1;   // mode= parsed by mnt_parse_opts
}

function mnt_rec(int $s): int { return Mnt::$tab + $s * MNT_SIZE; }
function mnt_id(int $m): int { return rd64($m + MNT_ID); }
function mnt_fs(int $m): int { return rd64($m + MNT_FS); }
function mnt_flags(int $m): int { return rd64($m + MNT_FLAGS); }
function mnt_dev(int $m): int { return rd64($m + MNT_DEV); }
function mnt_tlen(int $m): int { return rd64(rd64($m + MNT_STR)); }
function mnt_tname(int $m): int { return rd64($m + MNT_STR) + MNT_TNAME; }
function mnt_srclen(int $m): int { return rd64(rd64($m + MNT_STR) + 8); }
function mnt_src(int $m): int { return rd64($m + MNT_STR) + MNT_SRC; }
function mnt_slot(int $m): int { return intdiv($m - Mnt::$tab, MNT_SIZE); }

// Add an entry; the strings come from kernel memory. Returns it, or 0.
function mnt_add(int $fs, int $tname, int $tlen, int $src, int $slen, int $flags, int $parent): int
{
    $s = 0;
    while ($s < NR_MOUNTS && mnt_id(mnt_rec($s)) != 0) {
        $s++;
    }
    if ($s == NR_MOUNTS) {
        return 0;
    }
    $page = kpage_alloc(1);
    if ($page == 0) {
        return 0;
    }
    $m = mnt_rec($s);
    $id = Mnt::$nextid;
    Mnt::$nextid = $id + 1;
    if ($parent == 0) {
        $parent = $id;
    }
    wr64($m + MNT_ID, $id);
    wr64($m + MNT_PARENT, $parent);
    wr64($m + MNT_FS, $fs);
    wr64($m + MNT_FLAGS, $flags);
    wr64($m + MNT_DEV, 0x15 + $id);     // anonymous device 0:(21 + id)
    wr64($m + MNT_OLDMODE, 0);
    wr64($m + MNT_MODE, -1);
    wr64($m + MNT_STR, $page);
    wr64($page, $tlen);
    wr64($page + 8, $slen);
    kmemcpy($page + MNT_TNAME, $tname, $tlen);
    kmemcpy($page + MNT_SRC, $src, $slen);
    return $m;
}

function mnt_add_lit(int $fs, string $target, string $src, int $flags): void
{
    $t = cstr_ptr($target);
    $s = cstr_ptr($src);
    $parent = 0;
    if (Mnt::$nextid > 1) {
        $parent = 1;
    }
    mnt_add($fs, $t, kstrlen($t), $s, kstrlen($s), $flags, $parent);
}

function mount_init(): void
{
    Mnt::$tab = kpage_alloc(1);
    Mnt::$type = kpage_alloc(1);
    Mnt::$data = kpage_alloc(1);
    Mnt::$src = kpage_alloc(1);
    Mnt::$tname = kpage_alloc(1);
    mnt_add_lit(FS_ROOTFS, "", "rootfs", MS_RELATIME);
    mnt_add_lit(FS_DEVTMPFS, "dev", "devtmpfs", MS_NOSUID | MS_RELATIME);
    mnt_add_lit(FS_PROC, "proc", "proc", MS_NOSUID | MS_NODEV | MS_NOEXEC | MS_RELATIME);
    mnt_add_lit(FS_SYSFS, "sys", "sysfs", MS_NOSUID | MS_NODEV | MS_NOEXEC | MS_RELATIME);
    mnt_add_lit(FS_DEVPTS, "dev/pts", "devpts", MS_NOSUID | MS_NOEXEC | MS_RELATIME);
}

// Is [$name, $name+$len) the directory $tname or below it?
function name_under(int $name, int $len, int $tname, int $tlen): bool
{
    if ($tlen == 0) {
        return $len == 0 || rd8($name) != 0;
    }
    return $len >= $tlen && mem_eq($name, $tname, $tlen) && ($len == $tlen || rd8($name + $tlen) == 47);
}

// The mount a name belongs to, considering only ids below $maxid.
function mnt_of_below(int $name, int $len, int $maxid): int
{
    $best = 0;
    $bestlen = -1;
    $s = 0;
    while ($s < NR_MOUNTS) {
        $m = mnt_rec($s);
        $id = mnt_id($m);
        if ($id != 0 && $id < $maxid) {
            $tl = mnt_tlen($m);
            if (name_under($name, $len, mnt_tname($m), $tl)
                && ($tl > $bestlen || ($tl == $bestlen && $id > mnt_id($best)))) {
                $best = $m;
                $bestlen = $tl;
            }
        }
        $s++;
    }
    return $best;
}

// The mount a name belongs to. A stashed (hidden) name belongs to the
// mount that was there before the one hiding it.
function mnt_of(int $name, int $len): int
{
    if ($len >= 2 && rd8($name) == 0) {
        $m = mnt_rec(rd8($name + 1));
        return mnt_of_below(mnt_tname($m), mnt_tlen($m), mnt_id($m));
    }
    return mnt_of_below($name, $len, Mnt::$nextid);
}

function mnt_of_ino(int $ino): int
{
    return mnt_of(ino_name($ino), ino_namelen($ino));
}

// The topmost mount whose target is exactly this name, or 0.
function mnt_at(int $name, int $len): int
{
    $best = 0;
    $s = 0;
    while ($s < NR_MOUNTS) {
        $m = mnt_rec($s);
        if (mnt_id($m) != 0 && mnt_tlen($m) == $len && mem_eq(mnt_tname($m), $name, $len)
            && ($best == 0 || mnt_id($m) > mnt_id($best))) {
            $best = $m;
        }
        $s++;
    }
    return $best;
}

// Is any mount's target strictly below this directory?
function mnt_below(int $name, int $len): bool
{
    $s = 0;
    while ($s < NR_MOUNTS) {
        $m = mnt_rec($s);
        if (mnt_id($m) != 0 && mnt_tlen($m) > $len && name_under(mnt_tname($m), mnt_tlen($m), $name, $len)) {
            return true;
        }
        $s++;
    }
    return false;
}

function mnt_ro(int $name, int $len): bool
{
    return (mnt_flags(mnt_of($name, $len)) & MS_RDONLY) != 0;
}

function ino_ro(int $ino): bool
{
    return mnt_ro(ino_name($ino), ino_namelen($ino));
}

function ino_nodev(int $ino): bool
{
    return (mnt_flags(mnt_of_ino($ino)) & MS_NODEV) != 0;
}

function ino_noexec(int $ino): bool
{
    return (mnt_flags(mnt_of_ino($ino)) & MS_NOEXEC) != 0;
}

function ino_dev_num(int $ino): int
{
    return mnt_dev(mnt_of_ino($ino));
}

// ---- mount(2) ------------------------------------------------------------

function mnt_fs_by_name(int $p, int $n): int
{
    if (mem_eq_str($p, $n, "tmpfs")) {
        return FS_TMPFS;
    }
    if (mem_eq_str($p, $n, "ramfs")) {
        return FS_RAMFS;
    }
    if (mem_eq_str($p, $n, "proc")) {
        return FS_PROC;
    }
    if (mem_eq_str($p, $n, "devtmpfs")) {
        return FS_DEVTMPFS;
    }
    if (mem_eq_str($p, $n, "sysfs")) {
        return FS_SYSFS;
    }
    if (mem_eq_str($p, $n, "devpts")) {
        return FS_DEVPTS;
    }
    return 0;
}

function mnt_parse_octal(int $p, int $n): int
{
    if ($n == 0 || $n > 6) {
        return -1;
    }
    $v = 0;
    $i = 0;
    while ($i < $n) {
        $c = rd8($p + $i);
        if ($c < 48 || $c > 55) {
            return -1;
        }
        $v = $v * 8 + $c - 48;
        $i++;
    }
    return $v & 0xFFF;
}

// One "key[=value]" option of a tmpfs, ramfs or devtmpfs mount. Sizes and
// limits are accepted but not enforced (all files share RAM); mode= sets
// the root directory's mode.
function mnt_opt(int $fs, int $k, int $klen, int $v, int $vlen): int
{
    if (mem_eq_str($k, $klen, "mode")) {
        $mode = mnt_parse_octal($v, $vlen);
        if ($mode < 0) {
            return -EINVAL;
        }
        Mnt::$mode = $mode;
        return 0;
    }
    if ($fs == FS_RAMFS) {
        return 0;       // ramfs ignores options it doesn't know
    }
    if ($fs == FS_SYSFS || $fs == FS_DEVPTS) {
        return 0;       // gid=, mode=, ptmxmode=, newinstance: no uids, one instance
    }
    if ($fs == FS_PROC) {
        if (mem_eq_str($k, $klen, "hidepid") || mem_eq_str($k, $klen, "gid")
            || mem_eq_str($k, $klen, "subset")) {
            return 0;   // everyone is root: nothing to hide
        }
        return -EINVAL;
    }
    if (mem_eq_str($k, $klen, "size") || mem_eq_str($k, $klen, "nr_blocks")
        || mem_eq_str($k, $klen, "nr_inodes") || mem_eq_str($k, $klen, "uid")
        || mem_eq_str($k, $klen, "gid") || mem_eq_str($k, $klen, "huge")
        || mem_eq_str($k, $klen, "mpol") || mem_eq_str($k, $klen, "inode32")
        || mem_eq_str($k, $klen, "inode64") || mem_eq_str($k, $klen, "noswap")) {
        return 0;
    }
    return -EINVAL;
}

// Parse the comma-separated option string in Mnt::$data (length $n).
function mnt_parse_opts(int $fs, int $n): int
{
    Mnt::$mode = -1;
    $p = Mnt::$data;
    $i = 0;
    while ($i < $n) {
        $s = $i;
        while ($i < $n && rd8($p + $i) != 44) {
            $i++;
        }
        $e = $i;
        $i++;
        if ($e == $s) {
            continue;
        }
        $eq = $s;
        while ($eq < $e && rd8($p + $eq) != 61) {
            $eq++;
        }
        $vlen = 0;
        if ($eq < $e) {
            $vlen = $e - $eq - 1;
        }
        $r = mnt_opt($fs, $p + $s, $eq - $s, $p + $eq + 1, $vlen);
        if ($r < 0) {
            return $r;
        }
    }
    return 0;
}

function mnt_copy_data(int $udata): int
{
    if ($udata == 0) {
        return 0;
    }
    $n = copy_user_path($udata, Mnt::$data);
    if ($n == -ENAMETOOLONG) {
        return -EINVAL;
    }
    return $n;
}

// Default atime behaviour is relatime, as on Linux.
function mnt_norm_flags(int $flags): int
{
    $f = $flags & MS_PERMNT;
    if (($f & MS_ATIME_MASK) == 0) {
        $f |= MS_RELATIME;
    }
    return $f;
}

// Any open file under the mount with write access?
function mnt_writers(int $m): bool
{
    $k = 0;
    while ($k < NR_OFILES) {
        $of = Fd::$files + $k * OFILE_SIZE;
        if (rd64($of + OF_REF) != 0 && rd64($of + OF_INO) != Pipe::$ino && (rd64($of + OF_FLAGS) & O_ACCMODE) != 0) {
            $ino = rd64($of + OF_INO);
            if (ino_live($ino) && mnt_of_ino($ino) == $m) {
                return true;
            }
        }
        $k++;
    }
    return false;
}

function sys_mount(int $usrc, int $utarget, int $utype, int $flags, int $udata): int
{
    if (($flags & MS_MGC_MSK) == MS_MGC_VAL) {
        $flags &= 0xFFFF;
    }
    $t = resolve_user(AT_FDCWD, $utarget, true);
    if ($t < 0) {
        return $t;
    }
    Mnt::$tlen = ino_namelen($t);
    kmemcpy(Mnt::$tname, ino_name($t), Mnt::$tlen);

    $prop = $flags & (MS_SHARED | MS_PRIVATE | MS_SLAVE | MS_UNBINDABLE);
    if ($prop != 0) {
        // Change propagation. There is one namespace and no peers, so this
        // only records whether the mount is marked shared.
        if (($flags & ~($prop | MS_REC | MS_SILENT)) != 0
            || ($prop != MS_SHARED && $prop != MS_PRIVATE && $prop != MS_SLAVE && $prop != MS_UNBINDABLE)) {
            return -EINVAL;
        }
        $m = mnt_at(Mnt::$tname, Mnt::$tlen);
        if ($m == 0) {
            return -EINVAL;
        }
        $s = 0;
        while ($s < NR_MOUNTS) {
            $o = mnt_rec($s);
            if (mnt_id($o) != 0 && ($o == $m || (($flags & MS_REC) != 0
                && name_under(mnt_tname($o), mnt_tlen($o), Mnt::$tname, Mnt::$tlen)))) {
                $f = mnt_flags($o) & ~MS_SHARED;
                if ($prop == MS_SHARED) {
                    $f |= MS_SHARED;
                }
                wr64($o + MNT_FLAGS, $f);
            }
            $s++;
        }
        return 0;
    }

    if (($flags & MS_REMOUNT) != 0) {
        $m = mnt_at(Mnt::$tname, Mnt::$tlen);
        if ($m == 0) {
            return -EINVAL;
        }
        $fs = mnt_fs($m);
        if (($flags & MS_BIND) == 0) {
            $n = mnt_copy_data($udata);
            if ($n < 0) {
                return $n;
            }
            if ($fs != FS_ROOTFS) {
                $r = mnt_parse_opts($fs, $n);
                if ($r < 0) {
                    return $r;
                }
            } else {
                Mnt::$mode = -1;
            }
        } else {
            Mnt::$mode = -1;
        }
        if (($flags & MS_RDONLY) != 0 && (mnt_flags($m) & MS_RDONLY) == 0 && mnt_writers($m)) {
            return -EBUSY;
        }
        wr64($m + MNT_FLAGS, mnt_norm_flags($flags) | (mnt_flags($m) & MS_SHARED));
        if (Mnt::$mode >= 0 && ($fs == FS_TMPFS || $fs == FS_RAMFS)) {
            wr64($m + MNT_MODE, Mnt::$mode);
            ino_set($t, 16, S_IFDIR | Mnt::$mode);
        }
        return 0;
    }

    if (($flags & (MS_BIND | MS_MOVE)) != 0) {
        return -EINVAL;     // bind and move mounts aren't supported
    }
    if ($utype == 0) {
        return -EINVAL;
    }
    $tn = copy_user_path($utype, Mnt::$type);
    if ($tn < 0) {
        return $tn == -ENAMETOOLONG ? -ENODEV : $tn;
    }
    $fs = mnt_fs_by_name(Mnt::$type, $tn);
    if ($fs == 0) {
        return -ENODEV;
    }
    if (!ino_is($t, S_IFDIR)) {
        return -ENOTDIR;
    }
    $n = mnt_copy_data($udata);
    if ($n < 0) {
        return $n;
    }
    $r = mnt_parse_opts($fs, $n);
    if ($r < 0) {
        return $r;
    }
    Mnt::$srclen = 0;
    if ($usrc != 0) {
        $sn = copy_user_path($usrc, Mnt::$src);
        if ($sn < 0) {
            return $sn;
        }
        if ($sn > MNT_SRC_MAX) {
            return -EINVAL;
        }
        Mnt::$srclen = $sn;
    }
    if (Mnt::$srclen == 0) {
        kmemcpy(Mnt::$src, cstr_ptr("none"), 4);
        Mnt::$srclen = 4;
    }
    if (Mnt::$tlen > MNT_SRC - MNT_TNAME) {
        return -ENAMETOOLONG;
    }
    // proc and devtmpfs only exist where they are synthesized.
    if ($fs == FS_PROC && !mem_eq_str(Mnt::$tname, Mnt::$tlen, "proc")) {
        return -EINVAL;
    }
    if ($fs == FS_DEVTMPFS && !mem_eq_str(Mnt::$tname, Mnt::$tlen, "dev")) {
        return -EINVAL;
    }
    if ($fs == FS_SYSFS && !mem_eq_str(Mnt::$tname, Mnt::$tlen, "sys")) {
        return -EINVAL;
    }
    if ($fs == FS_DEVPTS && !mem_eq_str(Mnt::$tname, Mnt::$tlen, "dev/pts")) {
        return -EINVAL;
    }
    $parent = mnt_of(Mnt::$tname, Mnt::$tlen);
    if ($fs == FS_TMPFS || $fs == FS_RAMFS) {
        if (mnt_fs($parent) == FS_PROC) {
            return -EACCES;
        }
        if (mnt_below(Mnt::$tname, Mnt::$tlen)) {
            return -EBUSY;  // would have to hide other mounts
        }
    }
    $m = mnt_add($fs, Mnt::$tname, Mnt::$tlen, Mnt::$src, Mnt::$srclen,
        mnt_norm_flags($flags), mnt_id($parent));
    if ($m == 0) {
        return -ENOMEM;
    }
    if ($fs == FS_TMPFS || $fs == FS_RAMFS) {
        $r = mnt_stash($m, $t);
        if ($r < 0) {
            mnt_unstash($m, $t);
            mnt_free($m);
            return $r;
        }
        $mode = Mnt::$mode;
        wr64($m + MNT_MODE, $mode);
        if ($mode < 0) {
            $mode = $fs == FS_TMPFS ? 0x3FF : 0x1ED;   // 1777, 0755
        }
        wr64($m + MNT_OLDMODE, ino_mode($t));
        ino_set($t, 16, S_IFDIR | $mode);
    }
    return 0;
}

// Hide everything below the mountpoint $t in the mount's stash.
function mnt_stash(int $m, int $t): int
{
    $dn = ino_name($t);
    $dl = ino_namelen($t);
    $tag = mnt_slot($m);
    $i = 1;
    while ($i < Ramfs::$count) {
        $l = ino_namelen($i);
        if ($i != $t && $l > $dl && name_under(ino_name($i), $l, $dn, $dl)) {
            $rel = $dl + 1;
            if ($dl == 0) {
                $rel = 0;
            }
            if ($l - $rel + 3 >= PATH_MAX) {
                return -ENAMETOOLONG;
            }
            wr8(Path::$tmp, 0);
            wr8(Path::$tmp + 1, $tag);
            wr8(Path::$tmp + 2, 47);
            kmemcpy(Path::$tmp + 3, ino_name($i) + $rel, $l - $rel);
            $p = ramw_name_alloc(Path::$tmp, $l - $rel + 3);
            if ($p == 0) {
                return -ENOMEM;
            }
            ino_set($i, 0, $p);
            ino_set($i, 8, $l - $rel + 3);
        }
        $i++;
    }
    return 0;
}

// Move the stash back below the mountpoint $t.
function mnt_unstash(int $m, int $t): int
{
    $dn = ino_name($t);
    $dl = ino_namelen($t);
    $tag = mnt_slot($m);
    $i = 1;
    while ($i < Ramfs::$count) {
        $l = ino_namelen($i);
        $n = ino_name($i);
        if ($l >= 3 && rd8($n) == 0 && rd8($n + 1) == $tag) {
            $k = 0;
            if ($dl > 0) {
                kmemcpy(Path::$tmp, $dn, $dl);
                wr8(Path::$tmp + $dl, 47);
                $k = $dl + 1;
            }
            kmemcpy(Path::$tmp + $k, $n + 3, $l - 3);
            $p = ramw_name_alloc(Path::$tmp, $k + $l - 3);
            if ($p == 0) {
                return -ENOMEM;
            }
            ino_set($i, 0, $p);
            ino_set($i, 8, $k + $l - 3);
        }
        $i++;
    }
    return 0;
}

function mnt_free(int $m): void
{
    pmm_free(rd64($m + MNT_STR) - Pmm::$hhdm);
    kmemset($m, 0, MNT_SIZE);
}

// Is a process working in the directory, or a file open, below $name?
function mnt_busy(int $name, int $len): bool
{
    $k = 0;
    while ($k < NR_OFILES) {
        $of = Fd::$files + $k * OFILE_SIZE;
        if (rd64($of + OF_REF) != 0 && rd64($of + OF_INO) != Pipe::$ino) {
            $ino = rd64($of + OF_INO);
            if (ino_live($ino) && name_under(ino_name($ino), ino_namelen($ino), $name, $len)) {
                return true;
            }
        }
        $k++;
    }
    if (name_under(Proc::$cwd, Proc::$cwdlen, $name, $len)) {
        return true;
    }
    $i = 0;
    while ($i < NR_TASKS) {
        $tk = task_rec($i);
        if ($tk != Sched::$cur && rd64($tk + T_STATE) != TASK_FREE && rd64($tk + T_STATE) != TASK_ZOMBIE
            && name_under(rd64($tk + T_CWDBUF), rd64($tk + T_CWDLEN), $name, $len)) {
            return true;
        }
        $i++;
    }
    return false;
}

function sys_umount2(int $utarget, int $flags): int
{
    if (($flags & ~(MNT_FORCE | MNT_DETACH | MNT_EXPIRE | UMOUNT_NOFOLLOW)) != 0) {
        return -EINVAL;
    }
    if (($flags & MNT_EXPIRE) != 0) {
        return -EINVAL;     // expiry marks aren't supported
    }
    $t = resolve_user(AT_FDCWD, $utarget, ($flags & UMOUNT_NOFOLLOW) == 0);
    if ($t < 0) {
        return $t;
    }
    $dn = ino_name($t);
    $dl = ino_namelen($t);
    $m = mnt_at($dn, $dl);
    if ($m == 0) {
        return -EINVAL;
    }
    $fs = mnt_fs($m);
    // The root and the synthesized /proc and /dev can't go away; another
    // proc or devtmpfs stacked over them can.
    if ($fs == FS_ROOTFS || mnt_id($m) <= 3 || ($fs == FS_DEVPTS && mnt_id($m) == 5)) {
        return -EBUSY;
    }
    if (mnt_below($dn, $dl)) {
        return -EBUSY;
    }
    if (($flags & MNT_DETACH) == 0 && ($fs == FS_TMPFS || $fs == FS_RAMFS) && mnt_busy($dn, $dl)) {
        return -EBUSY;
    }
    if ($fs == FS_TMPFS || $fs == FS_RAMFS) {
        // Drop what the mount held (still-open files linger until closed),
        // then bring back what it hid.
        $i = 1;
        while ($i < Ramfs::$count) {
            $l = ino_namelen($i);
            if ($i != $t && $l > $dl && name_under(ino_name($i), $l, $dn, $dl)) {
                ramw_remove($i);
            }
            $i++;
        }
        $r = mnt_unstash($m, $t);
        if ($r < 0) {
            return $r;
        }
        ino_set($t, 16, rd64($m + MNT_OLDMODE));
    }
    mnt_free($m);
    return 0;
}

// ---- reporting -------------------------------------------------------------

function mnt_fs_name(int $fs): void
{
    if ($fs == FS_ROOTFS) {
        g_lit("rootfs");
    } else if ($fs == FS_TMPFS) {
        g_lit("tmpfs");
    } else if ($fs == FS_RAMFS) {
        g_lit("ramfs");
    } else if ($fs == FS_PROC) {
        g_lit("proc");
    } else if ($fs == FS_DEVTMPFS) {
        g_lit("devtmpfs");
    } else if ($fs == FS_SYSFS) {
        g_lit("sysfs");
    } else if ($fs == FS_DEVPTS) {
        g_lit("devpts");
    }
}

// Path or source text with space, tab, newline and backslash escaped as
// \ooo, like Linux's show_mountinfo.
function g_escaped(int $p, int $n): void
{
    $i = 0;
    while ($i < $n) {
        $c = rd8($p + $i);
        if ($c == 32 || $c == 9 || $c == 10 || $c == 92) {
            g_c(92);
            g_c(48 + ($c >> 6));
            g_c(48 + (($c >> 3) & 7));
            g_c(48 + ($c & 7));
        } else {
            g_c($c);
        }
        $i++;
    }
}

function g_oct(int $v): void
{
    if ($v >= 8) {
        g_oct($v >> 3);
    }
    g_c(48 + ($v & 7));
}

function g_mnt_target(int $m): void
{
    g_c(47);
    g_escaped(mnt_tname($m), mnt_tlen($m));
}

function g_ro_rw(int $f): void
{
    if (($f & MS_RDONLY) != 0) {
        g_lit("ro");
    } else {
        g_lit("rw");
    }
}

// Per-mount options: rw/ro, nosuid, ... and the atime mode.
function g_mnt_flags(int $f): void
{
    g_ro_rw($f);
    if (($f & MS_NOSUID) != 0) {
        g_lit(",nosuid");
    }
    if (($f & MS_NODEV) != 0) {
        g_lit(",nodev");
    }
    if (($f & MS_NOEXEC) != 0) {
        g_lit(",noexec");
    }
    if (($f & MS_SYNCHRONOUS) != 0) {
        g_lit(",sync");
    }
    if (($f & MS_DIRSYNC) != 0) {
        g_lit(",dirsync");
    }
    if (($f & MS_NOSYMFOLLOW) != 0) {
        g_lit(",nosymfollow");
    }
    if (($f & MS_NOATIME) != 0) {
        g_lit(",noatime");
    } else if (($f & MS_RELATIME) != 0) {
        g_lit(",relatime");
    }
    if (($f & MS_NODIRATIME) != 0) {
        g_lit(",nodiratime");
    }
}

// Filesystem options (mode= when it isn't the default).
function g_mnt_fsopts(int $m): void
{
    $mode = rd64($m + MNT_MODE);
    $fs = mnt_fs($m);
    if ($mode >= 0 && (($fs == FS_TMPFS && $mode != 0x3FF) || ($fs == FS_RAMFS && $mode != 0x1ED))) {
        g_lit(",mode=");
        g_oct($mode);
    }
}

// Entries in mount order (by id).
function mnt_next(int $after): int
{
    $best = 0;
    $s = 0;
    while ($s < NR_MOUNTS) {
        $m = mnt_rec($s);
        $id = mnt_id($m);
        if ($id > $after && ($best == 0 || $id < mnt_id($best))) {
            $best = $m;
        }
        $s++;
    }
    return $best;
}

function gen_mounts(): void
{
    $m = mnt_next(0);
    while ($m != 0) {
        g_escaped(mnt_src($m), mnt_srclen($m));
        g_c(32);
        g_mnt_target($m);
        g_c(32);
        mnt_fs_name(mnt_fs($m));
        g_c(32);
        g_mnt_flags(mnt_flags($m));
        g_mnt_fsopts($m);
        g_lit(" 0 0\n");
        $m = mnt_next(mnt_id($m));
    }
}

function gen_mountinfo(): void
{
    $m = mnt_next(0);
    while ($m != 0) {
        g_dec(mnt_id($m));
        g_c(32);
        g_dec(rd64($m + MNT_PARENT));
        g_lit(" 0:");
        g_dec(mnt_dev($m));
        g_lit(" / ");
        g_mnt_target($m);
        g_c(32);
        g_mnt_flags(mnt_flags($m));
        if ((mnt_flags($m) & MS_SHARED) != 0) {
            g_lit(" shared:");
            g_dec(mnt_id($m));
        }
        g_lit(" - ");
        mnt_fs_name(mnt_fs($m));
        g_c(32);
        g_escaped(mnt_src($m), mnt_srclen($m));
        g_c(32);
        g_ro_rw(mnt_flags($m));
        g_mnt_fsopts($m);
        g_c(10);
        $m = mnt_next(mnt_id($m));
    }
}

// statfs(2)/fstatfs(2): struct statfs is 120 bytes.
function statfs_fill(int $ino, int $buf): int
{
    if (!user_ok($buf, 120)) {
        return -EFAULT;
    }
    kmemset($buf, 0, 120);
    $m = mnt_of_ino($ino);
    $fs = mnt_fs($m);
    if ($fs == FS_PROC) {
        wr64($buf, PROC_SUPER_MAGIC);
    } else if ($fs == FS_SYSFS) {
        wr64($buf, SYSFS_MAGIC);
    } else if ($fs == FS_DEVPTS) {
        wr64($buf, DEVPTS_SUPER_MAGIC);
    } else {
        if ($fs == FS_TMPFS || $fs == FS_DEVTMPFS) {
            wr64($buf, TMPFS_MAGIC);
        } else {
            wr64($buf, RAMFS_MAGIC);
        }
        // Like tmpfs: the size is RAM, the free space is free RAM.
        $free = Pmm::$total - Pmm::$used;
        wr64($buf + 16, Pmm::$total);       // f_blocks
        wr64($buf + 24, $free);             // f_bfree
        wr64($buf + 32, $free);             // f_bavail
        wr64($buf + 40, MAX_INODES);        // f_files
        wr64($buf + 48, MAX_INODES - Ramfs::$count); // f_ffree
    }
    wr64($buf + 8, PAGE);                   // f_bsize
    wr32($buf + 56, mnt_dev($m));           // f_fsid
    wr64($buf + 64, 255);                   // f_namelen
    wr64($buf + 72, PAGE);                  // f_frsize
    // f_flags: ST_RDONLY 1, NOSUID 2, NODEV 4, NOEXEC 8, SYNCHRONOUS 16,
    // NOATIME 1024, NODIRATIME 2048, RELATIME 4096, NOSYMFOLLOW 8192 are
    // the MS_* bits; ST_VALID 0x20 says the field is filled in.
    $f = mnt_flags($m);
    $st = ($f & 0xC1F) | 0x20;
    if (($f & MS_RELATIME) != 0) {
        $st |= 4096;
    }
    if (($f & MS_NOSYMFOLLOW) != 0) {
        $st |= 8192;
    }
    wr64($buf + 80, $st);
    return 0;
}

function sys_statfs(int $upath, int $buf): int
{
    $ino = resolve_user(AT_FDCWD, $upath, true);
    if ($ino < 0) {
        return $ino;
    }
    return statfs_fill($ino, $buf);
}

function sys_fstatfs(int $fd, int $buf): int
{
    $ino = fd_ino($fd);
    if ($ino < 0) {
        return -EBADF;
    }
    return statfs_fill($ino, $buf);
}
