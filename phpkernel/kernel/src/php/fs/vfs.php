<?php
// Path resolution and open files.
//
// Paths resolve component by component against the ramfs, handling ".",
// ".." and symlinks (on any component, so layouts like /bin -> usr/bin
// work). The result is a normalized name in Path::$out.

const ENOENT = 2;
const EIO = 5;
const EBADF = 9;
const EAGAIN = 11;
const ENOMEM = 12;
const EFAULT = 14;
const EEXIST = 17;
const ENOTDIR = 20;
const EISDIR = 21;
const EINVAL = 22;
const EMFILE = 24;
const ENOTTY = 25;
const ESPIPE = 29;
const EROFS = 30;
const ERANGE = 34;
const ENAMETOOLONG = 36;
const ENOSYS = 38;
const ELOOP = 40;
const ENOEXEC = 8;
const EACCES = 13;
const EPERM = 1;
const ESRCH = 3;
const ECHILD = 10;
const EINTR = 4;
const ENFILE = 23;
const EPIPE = 32;
const ENXIO = 6;
const E2BIG = 7;
const ENOSPC = 28;
const EBUSY = 16;
const EXDEV = 18;
const ENOTEMPTY = 39;

const PATH_MAX = 4096;
const AT_FDCWD = -100;

const O_ACCMODE = 3;
const O_WRONLY = 1;
const O_RDWR = 2;
const O_CREAT = 0x40;
const O_EXCL = 0x80;
const O_TRUNC = 0x200;
const O_APPEND = 0x400;
const O_DIRECTORY = 0x10000;
const O_NOFOLLOW = 0x20000;
const O_CLOEXEC = 0x80000;
const O_PATH = 0x200000;

final class Path
{
    public static int $src = 0;    // remaining path being walked
    public static int $tmp = 0;
    public static int $out = 0;    // normalized result
    public static int $outlen = 0;
    public static int $ptask = 0;  // task a /proc/<pid>/ path refers to
    public static bool $miss_last = false; // -ENOENT was for the final component
}

function path_init(): void
{
    Path::$src = kpage_alloc(1);
    Path::$tmp = kpage_alloc(1);
    Path::$out = kpage_alloc(1);
}

// Copy a NUL-terminated user string into $dst (capacity PATH_MAX).
// Returns its length or a negative errno.
function copy_user_path(int $uptr, int $dst): int
{
    $n = 0;
    while ($n < PATH_MAX) {
        if (($n & 0xFFF) == 0 || (($uptr + $n) & 0xFFF) == 0) {
            if (!user_ok($uptr + $n, 1)) {
                return -EFAULT;
            }
        }
        $c = rd8($uptr + $n);
        wr8($dst + $n, $c);
        if ($c == 0) {
            return $n;
        }
        $n++;
    }
    return -ENAMETOOLONG;
}

// Pop the last component off Path::$out.
function path_pop(): void
{
    $n = Path::$outlen;
    while ($n > 0 && rd8(Path::$out + $n - 1) != 47) {
        $n--;
    }
    if ($n > 0) {
        $n--; // the separating '/'
    }
    Path::$outlen = $n;
}

// Resolve the path in Path::$src (length $len). The start directory is
// the process cwd unless the path is absolute. Returns the inode, -ENOENT
// when only the final component is missing (Path::$out then names it, so
// O_CREAT can use it), or another negative errno.
// The inode open as descriptor [$p, $p+$n) (decimal) of task $t, or -1.
function procfs_fd_ino(int $t, int $p, int $n): int
{
    if ($n < 1 || $n > 7) {
        return -1;
    }
    $fd = 0;
    $i = 0;
    while ($i < $n) {
        $c = rd8($p + $i);
        if ($c < 48 || $c > 57) {
            return -1;
        }
        $fd = $fd * 10 + $c - 48;
        $i++;
    }
    $tab = rd64($t + T_FDTAB);
    if ($tab == 0 || $fd >= NR_FDS) {
        return -1;
    }
    $of = rd64($tab + $fd * 16);
    if ($of == 0) {
        return -1;
    }
    return rd64($of + OF_INO);
}

function path_walk(int $len, bool $follow): int
{
    $src = Path::$src;
    if ($len == 0) {
        return -ENOENT;
    }
    if (rd8($src) == 47) {
        Path::$outlen = 0;
    } else {
        kmemcpy(Path::$out, Proc::$cwd, Proc::$cwdlen);
        Path::$outlen = Proc::$cwdlen;
    }
    $i = 0;
    $links = 0;
    Path::$ptask = Sched::$cur;
    Path::$miss_last = false;
    $cur = ramfs_find(Path::$out, Path::$outlen);
    while (true) {
        while ($i < $len && rd8($src + $i) == 47) {
            $i++;
        }
        if ($i >= $len) {
            return $cur;
        }
        $s = $i;
        while ($i < $len && rd8($src + $i) != 47) {
            $i++;
        }
        $clen = $i - $s;
        $j = $i;
        while ($j < $len && rd8($src + $j) == 47) {
            $j++;
        }
        $last = $j >= $len;
        if ($cur < 0 || !ino_is($cur, S_IFDIR)) {
            if ($cur < 0) {
                return -ENOENT;
            }
            return -ENOTDIR;
        }
        if ($clen == 1 && rd8($src + $s) == 46) {
            continue;
        }
        if ($clen == 2 && rd8($src + $s) == 46 && rd8($src + $s + 1) == 46) {
            path_pop();
            $cur = ramfs_find(Path::$out, Path::$outlen);
            continue;
        }
        if (Path::$outlen + 1 + $clen >= PATH_MAX) {
            return -ENAMETOOLONG;
        }
        if (Path::$outlen == 4 && mem_eq_str(Path::$out, 4, "proc")) {
            // /proc/<pid> -> the "proc/self" template, about that task.
            $pt = procfs_pid_component($src + $s, $clen);
            if ($pt == PROC_NOPID) {
                return -ENOENT;
            }
            if ($pt != 0 || ($clen == 4 && mem_eq_str($src + $s, 4, "self"))) {
                if ($pt == 0) {
                    $pt = Sched::$cur;
                }
                Path::$ptask = $pt;
                kmemcpy(Path::$out + 4, cstr_ptr("/self"), 5);
                Path::$outlen = 9;
                $cur = ramfs_find(Path::$out, Path::$outlen);
                continue;
            }
        }
        if (Path::$outlen == 12 && mem_eq_str(Path::$out, 12, "proc/self/fd")) {
            // /proc/<pid>/fd/<n> is a magic link: it leads to the open
            // file itself, whatever its name has become.
            $ino = procfs_fd_ino(Path::$ptask, $src + $s, $clen);
            if ($ino < 0) {
                return -ENOENT;
            }
            if ($last) {
                return $ino;
            }
            Path::$outlen = ino_namelen($ino);
            kmemcpy(Path::$out, ino_name($ino), Path::$outlen);
            $cur = $ino;
            continue;
        }
        if (Path::$outlen > 0) {
            wr8(Path::$out + Path::$outlen, 47);
            Path::$outlen = Path::$outlen + 1;
        }
        kmemcpy(Path::$out + Path::$outlen, $src + $s, $clen);
        Path::$outlen = Path::$outlen + $clen;
        $cur = ramfs_find(Path::$out, Path::$outlen);
        if ($cur < 0) {
            Path::$miss_last = $last;
            return -ENOENT;
        }
        if (ino_is($cur, S_IFLNK) && (!$last || $follow)) {
            $links++;
            if ($links > 40) {
                return -ELOOP;
            }
            $tlen = ino_size($cur);
            $target = ino_data($cur);
            if ($cur == ramfs_find_str("proc/self/exe")) {
                $target = proc_exe_ptr(Path::$ptask);
                $tlen = proc_exe_len(Path::$ptask);
            }
            $rest = $len - $i;
            if ($tlen + $rest >= PATH_MAX) {
                return -ENAMETOOLONG;
            }
            // New path = target + remaining components.
            kmemcpy(Path::$tmp, $target, $tlen);
            kmemcpy(Path::$tmp + $tlen, $src + $i, $rest);
            $len = $tlen + $rest;
            kmemcpy($src, Path::$tmp, $len);
            $i = 0;
            path_pop();
            if ($len > 0 && rd8($src) == 47) {
                Path::$outlen = 0;
            }
            $cur = ramfs_find(Path::$out, Path::$outlen);
        }
    }
    return -ENOENT;
}

// Resolve a user path (dirfd must be AT_FDCWD or a directory fd).
function resolve_user(int $dirfd, int $upath, bool $follow): int
{
    $n = copy_user_path($upath, Path::$src);
    if ($n < 0) {
        return $n;
    }
    if ($n > 0 && rd8(Path::$src) != 47 && $dirfd != AT_FDCWD) {
        // Relative to a directory fd: prefix its path.
        $d = fd_ino($dirfd);
        if ($d < 0) {
            return -EBADF;
        }
        if (!ino_is($d, S_IFDIR)) {
            return -ENOTDIR;
        }
        $dl = ino_namelen($d);
        if ($dl + 2 + $n >= PATH_MAX) {
            return -ENAMETOOLONG;
        }
        kmemcpy(Path::$tmp + 1, ino_name($d), $dl);
        wr8(Path::$tmp, 47);
        wr8(Path::$tmp + 1 + $dl, 47);
        kmemcpy(Path::$tmp + 2 + $dl, Path::$src, $n);
        $n = $n + 2 + $dl;
        kmemcpy(Path::$src, Path::$tmp, $n);
    }
    return path_walk($n, $follow);
}

// ---- open files and descriptors ------------------------------------------
// An open file description (global pool, like Linux's struct file) is
// shared by dup'd and inherited descriptors, so they share the offset:
//   0 refcount   8 inode   16 offset   24 status flags   32 pipe (0 = none)
//  40/48 procfs snapshot (procfs.php)   56 flock lock (flock.php)
// Each process has a descriptor table: one page of 256 16-byte slots,
//   0 open file description (0 = free)   8 FD_CLOEXEC

const NR_FDS = 256;
const NR_OFILES = 4096;
const OFILE_SIZE = 128;
const OF_REF = 0;
const OF_INO = 8;
const OF_OFF = 16;
const OF_FLAGS = 24;
const OF_PIPE = 32;
const O_NOCTTY = 0x100;
const O_NONBLOCK = 0x800;

final class Fd
{
    public static int $tab = 0;      // current process's table
    public static int $files = 0;    // open file description pool
}

function fd_init(): void
{
    Fd::$files = kpage_alloc(intdiv(NR_OFILES * OFILE_SIZE, PAGE));
}

function fd_rec(int $fd): int
{
    return Fd::$tab + $fd * 16;
}

function fd_valid(int $fd): bool
{
    return $fd >= 0 && $fd < NR_FDS && rd64(fd_rec($fd)) != 0;
}

// The open file description behind $fd, or 0.
function fd_file(int $fd): int
{
    if (!fd_valid($fd)) {
        return 0;
    }
    return rd64(fd_rec($fd));
}

function fd_ino(int $fd): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -1;
    }
    return rd64($of + OF_INO);
}

function of_alloc(int $ino, int $flags, int $pipe): int
{
    $i = 0;
    while ($i < NR_OFILES) {
        $of = Fd::$files + $i * OFILE_SIZE;
        if (rd64($of + OF_REF) == 0) {
            wr64($of + OF_REF, 1);
            wr64($of + OF_INO, $ino);
            wr64($of + OF_OFF, 0);
            wr64($of + OF_FLAGS, $flags & ~O_CLOEXEC);
            wr64($of + OF_PIPE, $pipe);
            wr64($of + OF_KIND, 0);
            wr64($of + OF_OBJ, 0);
            return $of;
        }
        $i++;
    }
    return 0;
}

function of_put(int $of): void
{
    $n = rd64($of + OF_REF) - 1;
    wr64($of + OF_REF, $n);
    if ($n > 0) {
        return;
    }
    flock_release($of);
    epoll_forget($of);
    if (rd64($of + OF_KIND) != 0) {
        kobj_release($of);
    }
    $p = rd64($of + OF_PIPE);
    if ($p != 0) {
        pipe_release($p, rd64($of + OF_FLAGS));
    }
    procfs_release($of);
    $ino = rd64($of + OF_INO);
    kmemset($of, 0, OFILE_SIZE);
    if ($ino != Pipe::$ino) {
        ramw_last_close($ino);
    }
}

// Install an open file (taking over the caller's reference) at the lowest
// free descriptor >= $min.
function fd_install_file(int $of, bool $cloexec, int $min): int
{
    $fd = $min;
    while ($fd < NR_FDS) {
        $r = fd_rec($fd);
        if (rd64($r) == 0) {
            wr64($r, $of);
            wr64($r + 8, $cloexec ? 1 : 0);
            return $fd;
        }
        $fd++;
    }
    return -EMFILE;
}

function fd_install(int $ino, int $flags, int $min): int
{
    $of = of_alloc($ino, $flags, 0);
    if ($of == 0) {
        return -ENFILE;
    }
    $fd = fd_install_file($of, ($flags & O_CLOEXEC) != 0, $min);
    if ($fd < 0) {
        of_put($of);
    }
    return $fd;
}

function fd_close(int $fd): int
{
    if (!fd_valid($fd)) {
        return -EBADF;
    }
    $r = fd_rec($fd);
    $of = rd64($r);
    wr64($r, 0);
    wr64($r + 8, 0);
    of_put($of);
    return 0;
}

function fd_dup_to(int $old, int $new, bool $cloexec): int
{
    if (!fd_valid($old) || $new < 0 || $new >= NR_FDS) {
        return -EBADF;
    }
    if ($old == $new) {
        return $new;
    }
    $of = fd_file($old);
    wr64($of + OF_REF, rd64($of + OF_REF) + 1);
    if (fd_valid($new)) {
        fd_close($new);
    }
    wr64(fd_rec($new), $of);
    wr64(fd_rec($new) + 8, $cloexec ? 1 : 0);
    return $new;
}

function fd_dup_min(int $old, int $min, bool $cloexec): int
{
    if ($min < 0 || $min >= NR_FDS) {
        return -EINVAL;
    }
    $of = fd_file($old);
    if ($of == 0) {
        return -EBADF;
    }
    wr64($of + OF_REF, rd64($of + OF_REF) + 1);
    $fd = fd_install_file($of, $cloexec, $min);
    if ($fd < 0) {
        of_put($of);
    }
    return $fd;
}

// fork: the child's table refers to the same open files.
function fd_fork(int $dst, int $src): void
{
    kmemcpy($dst, $src, PAGE);
    $fd = 0;
    while ($fd < NR_FDS) {
        $of = rd64($dst + $fd * 16);
        if ($of != 0) {
            wr64($of + OF_REF, rd64($of + OF_REF) + 1);
        }
        $fd++;
    }
}

function fd_close_all(): void
{
    $fd = 0;
    while ($fd < NR_FDS) {
        if (rd64(fd_rec($fd)) != 0) {
            fd_close($fd);
        }
        $fd++;
    }
}

function fd_close_exec(): void
{
    $fd = 0;
    while ($fd < NR_FDS) {
        $r = fd_rec($fd);
        if (rd64($r) != 0 && rd64($r + 8) != 0) {
            fd_close($fd);
        }
        $fd++;
    }
}

// Device class for a character-device inode.
const DEV_NONE = 0;
const DEV_TTY = 1;
const DEV_NULL = 2;
const DEV_ZERO = 3;
const DEV_RANDOM = 4;

function ino_dev(int $ino): int
{
    if (!ino_is($ino, S_IFCHR)) {
        return DEV_NONE;
    }
    $rdev = ino_rdev($ino);
    $maj = $rdev >> 8;
    $min = $rdev & 0xFF;
    if ($maj == 5 || $maj == 4) {
        return DEV_TTY;
    }
    if ($maj == 1 && $min == 3) {
        return DEV_NULL;
    }
    if ($maj == 1 && $min == 5) {
        return DEV_ZERO;
    }
    if ($maj == 1 && ($min == 8 || $min == 9)) {
        return DEV_RANDOM;
    }
    return DEV_NONE;
}

function vfs_open(int $ino, int $flags): int
{
    if (($flags & O_PATH) != 0) {
        // A handle on the name only: no device open, no I/O.
        if (($flags & O_DIRECTORY) != 0 && !ino_is($ino, S_IFDIR)) {
            return -ENOTDIR;
        }
        return fd_install($ino, $flags & (O_PATH | O_CLOEXEC | O_DIRECTORY | O_NOFOLLOW), 0);
    }
    $acc = $flags & O_ACCMODE;
    if (ino_is($ino, S_IFDIR)) {
        if ($acc != 0) {
            return -EISDIR;
        }
    } else if (($flags & O_DIRECTORY) != 0) {
        return -ENOTDIR;
    }
    $trunc = ino_is($ino, S_IFREG) && ($flags & O_TRUNC) != 0 && $acc != 0;
    if (proc_kind($ino) != 0 && ($acc != 0 || $trunc)) {
        return -EACCES;
    }
    if (ino_is($ino, S_IFREG) && ($acc != 0 || $trunc) && ino_ro($ino)) {
        return -EROFS;
    }
    if (ino_is($ino, S_IFCHR) && ino_nodev($ino)) {
        return -EACCES;
    }
    if (ino_is($ino, S_IFIFO)) {
        return fifo_open($ino, $flags);
    }
    if (ino_is($ino, S_IFCHR) && ino_rdev($ino) == ((5 << 8) | 2)) {
        return ptmx_open($ino, $flags);
    }
    if (ino_is($ino, S_IFCHR) && (ino_rdev($ino) >> 8) == PTY_MAJOR) {
        return pts_open($ino, $flags);
    }
    if (ino_is($ino, S_IFCHR) && ino_rdev($ino) == (5 << 8)) {
        $r = devtty_open($flags);
        if ($r != -1) {
            return $r;
        }
    } else if (ino_dev($ino) == DEV_TTY && ($flags & O_NOCTTY) == 0) {
        tty_open_ctty(Tty::$con);
    }
    $pt = Path::$ptask;
    if (ino_is($ino, S_IFCHR) && (ino_rdev($ino) >> 8) == 226) {
        return drm_open($ino, $flags);
    }
    if (ino_is($ino, S_IFCHR) && (ino_rdev($ino) >> 8) == 13) {
        return evdev_open($ino, $flags);
    }
    $fd = fd_install($ino, $flags, 0);
    if ($fd >= 0 && $trunc) {
        ramw_truncate($ino, 0);
    }
    if ($fd >= 0 && proc_kind($ino) != 0) {
        Path::$ptask = $pt;
        $r = procfs_open(fd_file($fd), $ino);
        if ($r < 0) {
            fd_close($fd);
            return $r;
        }
    }
    return $fd;
}

function vfs_read(int $fd, int $buf, int $n): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    $ino = rd64($of + OF_INO);
    $flags = rd64($of + OF_FLAGS);
    if (($flags & O_ACCMODE) == O_WRONLY || ($flags & O_PATH) != 0) {
        return -EBADF;
    }
    if ($n < 0) {
        return -EINVAL;
    }
    if (!user_ok($buf, $n)) {
        return -EFAULT;
    }
    if (rd64($of + OF_KIND) != 0) {
        return kobj_read($of, $buf, $n);
    }
    $p = rd64($of + OF_PIPE);
    if ($p != 0) {
        return pipe_read($p, $buf, $n, $flags);
    }
    if (ino_is($ino, S_IFDIR)) {
        return -EISDIR;
    }
    $dev = ino_dev($ino);
    if ($dev == DEV_TTY) {
        return tty_read(Tty::$con, $buf, $n, $flags);
    }
    if ($dev == DEV_NULL) {
        return 0;
    }
    if ($dev == DEV_ZERO) {
        kmemset($buf, 0, $n);
        return $n;
    }
    if ($dev == DEV_RANDOM) {
        random_fill($buf, $n);
        return $n;
    }
    $off = rd64($of + OF_OFF);
    $size = ino_size($ino);
    $data = ino_data($ino);
    if (rd64($of + OF_GEN) != 0) {
        $size = rd64($of + OF_GENLEN);
        $data = rd64($of + OF_GEN);
    }
    if ($off >= $size) {
        return 0;
    }
    if ($n > $size - $off) {
        $n = $size - $off;
    }
    kmemcpy($buf, $data + $off, $n);
    wr64($of + OF_OFF, $off + $n);
    return $n;
}

function vfs_pread(int $fd, int $buf, int $n, int $off): int
{
    $ino = fd_ino($fd);
    if ($ino < 0) {
        return -EBADF;
    }
    if (!ino_is($ino, S_IFREG)) {
        return -ESPIPE;
    }
    if ($off < 0 || $n < 0) {
        return -EINVAL;
    }
    if (!user_ok($buf, $n)) {
        return -EFAULT;
    }
    $size = ino_size($ino);
    if ($off >= $size) {
        return 0;
    }
    if ($n > $size - $off) {
        $n = $size - $off;
    }
    kmemcpy($buf, ino_data($ino) + $off, $n);
    return $n;
}

function vfs_write(int $fd, int $buf, int $n): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    $ino = rd64($of + OF_INO);
    $flags = rd64($of + OF_FLAGS);
    if ((($flags & O_ACCMODE) == 0 && !ino_is($ino, S_IFCHR)) || ($flags & O_PATH) != 0) {
        return -EBADF;
    }
    if ($n < 0) {
        return -EINVAL;
    }
    if (!user_ok($buf, $n)) {
        return -EFAULT;
    }
    if (rd64($of + OF_KIND) != 0) {
        return kobj_write($of, $buf, $n);
    }
    $p = rd64($of + OF_PIPE);
    if ($p != 0) {
        return pipe_write($p, $buf, $n, $flags);
    }
    $dev = ino_dev($ino);
    if ($dev == DEV_TTY) {
        return tty_write(Tty::$con, $buf, $n, false);
    }
    if ($dev == DEV_RANDOM) {
        random_mix($buf, $n);
        return $n;
    }
    if ($dev == DEV_NULL || $dev == DEV_ZERO) {
        return $n;
    }
    if (!ino_is($ino, S_IFREG) || proc_kind($ino) != 0) {
        return -EINVAL;
    }
    $off = rd64($of + OF_OFF);
    if (($flags & O_APPEND) != 0) {
        $off = ino_size($ino);
    }
    $r = ramw_write($ino, $off, $buf, $n);
    if ($r > 0) {
        wr64($of + OF_OFF, $off + $r);
    }
    return $r;
}

function vfs_pwrite(int $fd, int $buf, int $n, int $off): int
{
    $of = fd_file($fd);
    if ($of == 0 || (rd64($of + OF_FLAGS) & O_ACCMODE) == 0) {
        return -EBADF;
    }
    $ino = rd64($of + OF_INO);
    if (rd64($of + OF_PIPE) != 0 || !ino_is($ino, S_IFREG)) {
        return -ESPIPE;
    }
    if ($off < 0 || $n < 0) {
        return -EINVAL;
    }
    if (!user_ok($buf, $n)) {
        return -EFAULT;
    }
    if (proc_kind($ino) != 0) {
        return -EINVAL;
    }
    return ramw_write($ino, $off, $buf, $n);
}

function vfs_lseek(int $fd, int $off, int $whence): int
{
    $of = fd_file($fd);
    if ($of == 0) {
        return -EBADF;
    }
    $ino = rd64($of + OF_INO);
    if (ino_is($ino, S_IFCHR) || rd64($of + OF_PIPE) != 0 || (rd64($of + OF_KIND) != 0 && rd64($of + OF_KIND) != K_DMABUF)) {
        return -ESPIPE;
    }
    $pos = 0;
    if ($whence == 0) {
        $pos = $off;
    } else if ($whence == 1) {
        $pos = rd64($of + OF_OFF) + $off;
    } else if ($whence == 2) {
        $pos = ino_size($ino) + $off;
    } else {
        return -EINVAL;
    }
    if ($pos < 0) {
        return -EINVAL;
    }
    wr64($of + OF_OFF, $pos);
    return $pos;
}

// struct stat (x86-64, 144 bytes).
function vfs_stat(int $ino, int $buf): int
{
    if (!user_ok($buf, 144)) {
        return -EFAULT;
    }
    return vfs_stat_k($ino, $buf);
}

function vfs_stat_k(int $ino, int $buf): int
{
    kmemset($buf, 0, 144);
    $mode = ino_mode($ino);
    $size = ino_size($ino);
    wr64($buf + 0, ino_dev_num($ino));  // st_dev
    wr64($buf + 8, ino_num($ino));      // st_ino
    $nlink = 1;
    if (ino_is($ino, S_IFDIR)) {
        $nlink = 2;
    }
    wr64($buf + 16, $nlink);            // st_nlink
    wr32($buf + 24, $mode);             // st_mode
    wr32($buf + 28, 0);                 // st_uid
    wr32($buf + 32, 0);                 // st_gid
    wr64($buf + 40, ino_rdev($ino));    // st_rdev
    if (ino_is($ino, S_IFCHR)) {
        $size = 0;
    }
    wr64($buf + 48, $size);             // st_size
    wr64($buf + 56, PAGE);              // st_blksize
    wr64($buf + 64, intdiv($size + 511, 512)); // st_blocks
    $t = ino_mtime($ino);
    wr64($buf + 72, $t);                // st_atime
    wr64($buf + 88, $t);                // st_mtime
    wr64($buf + 104, $t);               // st_ctime
    return 0;
}

// getdents64: list the direct children of a directory fd. The fd offset
// is the next inode index to examine.
function vfs_getdents64(int $fd, int $buf, int $count): int
{
    $dir = fd_ino($fd);
    if ($dir < 0) {
        return -EBADF;
    }
    if (!ino_is($dir, S_IFDIR)) {
        return -ENOTDIR;
    }
    if (!user_ok($buf, $count)) {
        return -EFAULT;
    }
    $r = fd_file($fd) + OF_OFF;
    $pos = rd64($r);
    $dname = ino_name($dir);
    $dlen = ino_namelen($dir);
    $written = 0;
    // Positions 0 and 1 are "." and "..", then inode index + 2; in /proc
    // one more per task slot follows.
    $end = Ramfs::$count + 2;
    $isproc = $dlen == 4 && mem_eq_str($dname, 4, "proc");
    if ($isproc) {
        $end += NR_TASKS;
    }
    while ($pos < $end) {
        $name = 0;
        $nlen = 0;
        $ino = $dir;
        $dino = 0;
        if ($pos >= Ramfs::$count + 2) {
            $name = Path::$tmp;
            $nlen = procfs_dirent($pos - Ramfs::$count - 2, $name);
            if ($nlen == 0) {
                $pos++;
                continue;
            }
            $dino = 0x10000 + $pos;
        } else if ($pos == 0) {
            $name = cstr_ptr(".");
            $nlen = 1;
        } else if ($pos == 1) {
            $name = cstr_ptr("..");
            $nlen = 2;
        } else {
            $ino = $pos - 2;
            if ($ino == 0) {
                $pos++;
                continue;
            }
            $n = ino_name($ino);
            $l = ino_namelen($ino);
            $prefix = $dlen;
            if ($dlen > 0) {
                $prefix = $dlen + 1;
            }
            if ($l <= $prefix || !mem_eq($n, $dname, $dlen) || ($dlen > 0 && rd8($n + $dlen) != 47)) {
                $pos++;
                continue;
            }
            $k = $prefix;
            $child = true;
            while ($k < $l) {
                if (rd8($n + $k) == 47) {
                    $child = false;
                }
                $k++;
            }
            if (!$child) {
                $pos++;
                continue;
            }
            $name = $n + $prefix;
            $nlen = $l - $prefix;
        }
        $reclen = (19 + $nlen + 1 + 7) & ~7;
        if ($written + $reclen > $count) {
            break;
        }
        $e = $buf + $written;
        if ($dino != 0) {
            wr64($e, $dino);
            wr8($e + 18, 4);            // DT_DIR
        } else {
            wr64($e, ino_num($ino));    // d_ino
            wr8($e + 18, dirent_type($ino));
        }
        wr64($e + 8, $pos + 1);         // d_off
        wr16($e + 16, $reclen);         // d_reclen
        kmemcpy($e + 19, $name, $nlen);
        kmemset($e + 19 + $nlen, 0, $reclen - 19 - $nlen);
        $written += $reclen;
        $pos++;
    }
    wr64($r, $pos);
    if ($written == 0 && $pos < $end) {
        return -EINVAL; // buffer too small for one entry
    }
    return $written;
}

function dirent_type(int $ino): int
{
    $t = ino_mode($ino) & S_IFMT;
    if ($t == S_IFDIR) {
        return 4;
    }
    if ($t == S_IFREG) {
        return 8;
    }
    if ($t == S_IFLNK) {
        return 10;
    }
    if ($t == S_IFCHR) {
        return 2;
    }
    if ($t == S_IFIFO) {
        return 1;
    }
    return 0;
}
