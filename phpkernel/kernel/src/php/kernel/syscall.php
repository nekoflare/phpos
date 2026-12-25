<?php
// The Linux x86-64 syscall ABI: number in rax, arguments in rdi, rsi, rdx,
// r10, r8, r9, result (or -errno) in rax. Syscall numbers, structure
// layouts and errno values are Linux's, verbatim.

const ENODEV = 19;
const PROT_NONE = 0;
const MAP_SHARED = 0x01;
const MAP_PRIVATE = 0x02;
const MAP_FIXED = 0x10;
const MAP_ANONYMOUS = 0x20;
const MAP_FIXED_NOREPLACE = 0x100000;

final class Sys
{
    public static int $warned = 0;   // bitmap of unimplemented syscalls already reported
    public static bool $noret = false; // rt_sigreturn: rax was restored, keep it
    public static int $hostname = 0;
    public static int $hostlen = 0;
    public static int $trace = 0;    // thread group whose syscalls are logged (ktrace)
}

// Which argument of syscall $nr is a path (0-based), or -1.
function trace_path_arg(int $nr): int
{
    switch ($nr) {
        case 2: case 4: case 6: case 21: case 59: case 89: case 137: case 80: case 83: case 87: case 84:
            return 0;
        case 257: case 262: case 267: case 269: case 332: case 439: case 258: case 263: case 322:
            return 1;
    }
    return -1;
}

function trace_syscall(int $nr, int $a0, int $a1, int $a2, int $a3, int $r): void
{
    kputs("[");
    kput_dec(rd64(Sched::$cur + T_PID));
    kputs("] ");
    kput_dec($nr);
    kputs("(");
    kput_hex($a0);
    kputs(", ");
    kput_hex($a1);
    kputs(", ");
    kput_hex($a2);
    kputs(", ");
    kput_hex($a3);
    kputs(")");
    $pa = trace_path_arg($nr);
    if ($pa >= 0) {
        $u = $pa == 0 ? $a0 : $a1;
        if ($u > 0 && $u < USER_TOP) {
            $n = copy_user_path($u, Path::$src);
            if ($n >= 0) {
                kputs(" \"");
                kputmem(Path::$src, $n);
                kputs("\"");
            }
        }
    }
    kputs(" = ");
    if ($r < 0 && $r >= -4095) {
        kput_dec($r);
    } else {
        kput_hex($r);
    }
    kputs("\n");
}

function syscall_init_state(): void
{
    Sys::$warned = kpage_alloc(1);
    Sys::$hostname = kpage_alloc(1);
    $p = cstr_ptr("(none)");
    Sys::$hostlen = kstrlen($p);
    kmemcpy(Sys::$hostname, $p, Sys::$hostlen);
}

// Sign-extend the low 32 bits: the kernel sees only the low half of an
// `int` argument (userspace may leave the upper half as garbage).
function s32(int $v): int
{
    return (($v & 0xFFFFFFFF) ^ 0x80000000) - 0x80000000;
}

// Bit i set = argument i is a C int (fd, pid, signal, flags, ...).
function int_args(int $nr): int
{
    switch ($nr) {
        case 0: return 1;
        case 103: return 5;
        case 316: return 21;
        case 280: return 9;
        case 268: return 1;
        case 266: return 2;
        case 264: return 5;
        case 263: return 5;
        case 260: return 1;
        case 259: return 1;
        case 258: return 1;
        case 93: return 1;
        case 91: return 1;
        case 77: return 1;
        case 75: return 1;
        case 74: return 1;
        case 18: return 1;
        case 1: return 1;
        case 2: return 6;
        case 3: return 1;
        case 5: return 1;
        case 7: return 4;
        case 8: return 5;
        case 9: return 28;
        case 10: return 4;
        case 13: return 1;
        case 14: return 1;
        case 16: return 3;
        case 17: return 1;
        case 19: return 1;
        case 20: return 1;
        case 21: return 2;
        case 23: return 1;
        case 32: return 1;
        case 33: return 3;
        case 36: return 1;
        case 38: return 1;
        case 61: return 5;
        case 62: return 3;
        case 72: return 3;
        case 73: return 3;
        case 81: return 1;
        case 97: return 1;
        case 98: return 1;
        case 109: return 3;
        case 121: return 1;
        case 124: return 1;
        case 138: return 1;
        case 157: return 1;
        case 158: return 1;
        case 140: return 3;
        case 141: return 7;
        case 142: return 1;
        case 143: return 1;
        case 144: return 3;
        case 145: return 1;
        case 146: return 1;
        case 147: return 1;
        case 148: return 1;
        case 203: return 3;
        case 204: return 3;
        case 314: return 1;
        case 315: return 1;
        case 166: return 2;
        case 169: return 7;
        case 200: return 3;
        case 217: return 1;
        case 228: return 1;
        case 229: return 1;
        case 230: return 3;
        case 234: return 7;
        case 257: return 13;
        case 262: return 9;
        case 267: return 1;
        case 269: return 5;
        case 292: return 7;
        case 293: return 2;
        case 302: return 3;
        case 318: return 4;
        case 439: return 13;
        case 247: return 11;
        case 41: return 7;
        case 42: return 5;
        case 43: return 1;
        case 44: return 41;
        case 45: return 9;
        case 46: return 5;
        case 47: return 5;
        case 48: return 3;
        case 49: return 5;
        case 50: return 3;
        case 51: return 1;
        case 52: return 1;
        case 53: return 7;
        case 54: return 23;
        case 55: return 7;
        case 291: return 1;
        case 213: return 1;
        case 233: return 7;
        case 232: return 13;
        case 281: return 13;
        case 441: return 5;
        case 284: return 1;
        case 290: return 3;
        case 283: return 3;
        case 286: return 3;
        case 285: return 3;
        case 287: return 1;
        case 282: return 1;
        case 289: return 9;
        case 288: return 9;
        case 319: return 2;
        case 332: return 13;
    }
    return 0;
}

function syscall_dispatch(int $f): void
{
    $nr = rd64($f + F_RAX);
    $a0 = rd64($f + F_RDI);
    $a1 = rd64($f + F_RSI);
    $a2 = rd64($f + F_RDX);
    $a3 = rd64($f + F_R10);
    $a4 = rd64($f + F_R8);
    $a5 = rd64($f + F_R9);
    $m = int_args($nr);
    if ($m != 0) {
        if (($m & 1) != 0) {
            $a0 = s32($a0);
        }
        if (($m & 2) != 0) {
            $a1 = s32($a1);
        }
        if (($m & 4) != 0) {
            $a2 = s32($a2);
        }
        if (($m & 8) != 0) {
            $a3 = s32($a3);
        }
        if (($m & 16) != 0) {
            $a4 = s32($a4);
        }
    }
    $r = do_syscall($f, $nr, $a0, $a1, $a2, $a3, $a4, $a5);
    if (Sys::$trace != 0 && rd64(Sched::$cur + T_TGID) == Sys::$trace) {
        trace_syscall($nr, $a0, $a1, $a2, $a3, $r);
    }
    if (Sys::$noret) {
        Sys::$noret = false;
        do_signal($f, -1, 0);
        return;
    }
    wr64($f + F_RAX, $r);
    do_signal($f, $nr, $r);
}

function do_syscall(int $f, int $nr, int $a0, int $a1, int $a2, int $a3, int $a4, int $a5): int
{
    switch ($nr) {
        case 0: return vfs_read($a0, $a1, $a2);
        case 1: return vfs_write($a0, $a1, $a2);
        case 2: return sys_openat(AT_FDCWD, $a0, $a1, $a2);
        case 3: return fd_close($a0);
        case 4: return sys_fstatat(AT_FDCWD, $a0, $a1, 0);
        case 5: return sys_fstat($a0, $a1);
        case 6: return sys_fstatat(AT_FDCWD, $a0, $a1, 0x100);
        case 7: return sys_poll($a0, $a1, $a2);
        case 8: return vfs_lseek($a0, $a1, $a2);
        case 9: return sys_mmap($a0, $a1, $a2, $a3, $a4, $a5);
        case 10: return sys_mprotect($a0, $a1, $a2);
        case 11: return sys_munmap($a0, $a1);
        case 12: return sys_brk($a0);
        case 13: return sys_rt_sigaction($a0, $a1, $a2, $a3);
        case 14: return sys_rt_sigprocmask($a0, $a1, $a2, $a3);
        case 15: return sys_rt_sigreturn($f);
        case 16: return sys_ioctl($a0, $a1 & 0xFFFFFFFF, $a2);      // cmd is unsigned
        case 17: return vfs_pread($a0, $a1, $a2, $a3);
        case 18: return vfs_pwrite($a0, $a1, $a2, $a3);
        case 19: return sys_rwv($a0, $a1, $a2, false);
        case 20: return sys_rwv($a0, $a1, $a2, true);
        case 21: return sys_faccessat(AT_FDCWD, $a0, $a1);
        case 22: return sys_pipe2($a0, 0);
        case 23: return sys_select($a0, $a1, $a2, $a3, $a4);
        case 24: schedule(); return 0;                      // sched_yield
        case 25: return sys_mremap($a0, $a1, $a2, $a3, $a4);
        case 26: return 0;                                  // msync: memory is the file
        case 27: return sys_mincore($a0, $a1, $a2);
        case 28: return sys_madvise($a0, $a1, $a2);
        case 32: return fd_dup_min($a0, 0, false);          // dup
        case 33: return sys_dup2($a0, $a1);
        case 34: return sys_pause();
        case 35: return sys_nanosleep($a0, $a1);
        case 36: return sys_getitimer($a0, $a1);
        case 37: return sys_alarm($a0);
        case 38: return sys_setitimer($a0, $a1, $a2);
        case 39: return Proc::$pid;                         // getpid
        case 40: return -EINVAL;                            // sendfile: callers fall back to read/write
        case 1000:                          // phpkernel: trace this thread group
            Sys::$trace = $a0;
            return 0;
        case 247: return sys_waitid($a0, $a1, $a2, $a3, $a4);
        case 41: return sys_socket($a0, $a1, $a2);
        case 42: return sys_connect($a0, $a1, $a2);
        case 43: return sys_accept4($a0, $a1, $a2, 0);
        case 44: return sys_sendto($a0, $a1, $a2, $a3, $a4, $a5);
        case 45: return sys_recvfrom($a0, $a1, $a2, $a3, $a4, $a5);
        case 46: return sys_sendmsg($a0, $a1, $a2);
        case 47: return sys_recvmsg($a0, $a1, $a2);
        case 48: return sys_shutdown($a0, $a1);
        case 49: return sys_bind($a0, $a1, $a2);
        case 50: return sys_listen($a0, $a1);
        case 51: return sys_getsockname($a0, $a1, $a2);
        case 52: return sys_getpeername($a0, $a1, $a2);
        case 53: return sys_socketpair($a0, $a1, $a2, $a3);
        case 54: return sys_setsockopt($a0, $a1, $a2, $a3, $a4);
        case 55: return sys_getsockopt($a0, $a1, $a2, $a3, $a4);
        case 213: return sys_epoll_create1(0);
        case 291: return sys_epoll_create1($a0);
        case 233: return sys_epoll_ctl($a0, $a1, $a2, $a3);
        case 232: return sys_epoll_pwait($a0, $a1, $a2, $a3, 0, 0);
        case 281: return sys_epoll_pwait($a0, $a1, $a2, $a3, $a4, $a5);
        case 441: return sys_epoll_pwait2($a0, $a1, $a2, $a3, $a4, $a5);
        case 284: return sys_eventfd2($a0, 0);
        case 290: return sys_eventfd2($a0, $a1);
        case 283: return sys_timerfd_create($a0, $a1);
        case 286: return sys_timerfd_settime($a0, $a1, $a2, $a3);
        case 287: return sys_timerfd_gettime($a0, $a1);
        case 282: return sys_signalfd4($a0, $a1, $a2, 0);
        case 289: return sys_signalfd4($a0, $a1, $a2, $a3);
        case 288: return sys_accept4($a0, $a1, $a2, $a3);
        case 319: return sys_memfd_create($a0, $a1);
        case 332: return sys_statx($a0, $a1, $a2, $a3, $a4);
        case 56: return do_fork($f, $a0, $a1, $a2, $a3, $a4); // clone
        case 57: return do_fork($f, SIGCHLD, 0, 0, 0, 0);   // fork
        case 58: return do_fork($f, CLONE_VM | CLONE_VFORK | SIGCHLD, 0, 0, 0, 0); // vfork
        case 59: return sys_execve($f, $a0, $a1, $a2);
        case 60: proc_exit(($a0 & 0xFF) << 8); return 0;    // exit
        case 61: return sys_wait4($a0, $a1, $a2, $a3);
        case 62: return sys_kill($a0, $a1);
        case 63: return sys_uname($a0);
        case 72: return sys_fcntl($a0, $a1, $a2);
        case 73: return sys_flock($a0, $a1);
        case 74: return fd_valid($a0) ? 0 : -EBADF;        // fsync
        case 75: return fd_valid($a0) ? 0 : -EBADF;        // fdatasync
        case 76: return sys_truncate($a0, $a1);
        case 77: return sys_ftruncate($a0, $a1);
        case 285: return sys_fallocate($a0, $a1, $a2, $a3);
        case 79: return sys_getcwd($a0, $a1);
        case 80: return sys_chdir($a0);
        case 81: return sys_fchdir($a0);
        case 82: return sys_renameat2(AT_FDCWD, $a0, AT_FDCWD, $a1, 0);
        case 83: return sys_mkdirat(AT_FDCWD, $a0, $a1);
        case 84: return sys_unlinkat(AT_FDCWD, $a0, AT_REMOVEDIR);
        case 86: return -EPERM;                             // link: no hard links
        case 87: return sys_unlinkat(AT_FDCWD, $a0, 0);
        case 88: return sys_symlinkat($a0, AT_FDCWD, $a1);
        case 89: return sys_readlinkat(AT_FDCWD, $a0, $a1, $a2);
        case 90: return sys_fchmodat(AT_FDCWD, $a0, $a1);
        case 91: return sys_fchmod($a0, $a1);
        case 92: return 0;                                  // chown: everything is root's
        case 93: return 0;                                  // fchown
        case 94: return 0;                                  // lchown
        case 95: $old = Proc::$umask; Proc::$umask = $a0 & 0x1FF; return $old;
        case 96: return sys_gettimeofday($a0, $a1);
        case 97: return sys_prlimit(0, $a0, 0, $a1);        // getrlimit
        case 98: return sys_getrusage($a0, $a1);
        case 99: return sys_sysinfo($a0);
        case 100: return sys_times($a0);
        case 102: return 0;                                 // getuid
        case 103: return sys_syslog($a0, $a1, $a2);
        case 104: return 0;                                 // getgid
        case 105: return 0;                                 // setuid
        case 106: return 0;                                 // setgid
        case 107: return 0;                                 // geteuid
        case 108: return 0;                                 // getegid
        case 109: return sys_setpgid($a0, $a1);
        case 110: return sys_getppid();
        case 111: return sys_getpgid(0);                    // getpgrp
        case 112: return sys_setsid();
        case 113: return 0;                                 // setreuid
        case 114: return 0;                                 // setregid
        case 115: return 0;                                 // getgroups: none
        case 116: return 0;                                 // setgroups
        case 117: return 0;                                 // setresuid
        case 118: return sys_getres($a0, $a1, $a2);         // getresuid
        case 119: return 0;                                 // setresgid
        case 120: return sys_getres($a0, $a1, $a2);         // getresgid
        case 121: return sys_getpgid($a0);
        case 124: return sys_getsid($a0);
        case 127: return sys_rt_sigpending($a0, $a1);
        case 128: return sys_rt_sigtimedwait($a0, $a1, $a2, $a3);
        case 130: return sys_rt_sigsuspend($a0, $a1);
        case 131: return sys_sigaltstack($a0, $a1);
        case 133: return sys_mknodat(AT_FDCWD, $a0, $a1, $a2);
        case 137: return sys_statfs($a0, $a1);
        case 138: return sys_fstatfs($a0, $a1);
        case 140: return sys_getpriority($a0, $a1);
        case 141: return sys_setpriority($a0, $a1, $a2);
        case 142: return sys_sched_setparam($a0, $a1);
        case 143: return sys_sched_getparam($a0, $a1);
        case 144: return sys_sched_setscheduler($a0, $a1, $a2);
        case 145: return sys_sched_getscheduler($a0);
        case 146: return sys_sched_prio_max($a0);
        case 147: return sys_sched_prio_min($a0);
        case 148: return sys_sched_rr_get_interval($a0, $a1);
        case 157: return sys_prctl($a0, $a1, $a2, $a3, $a4);
        case 158: return sys_arch_prctl($a0, $a1);
        case 162: return 0;                                 // sync
        case 165: return sys_mount($a0, $a1, $a2, $a3, $a4);
        case 166: return sys_umount2($a0, $a1);
        case 169: return sys_reboot($a0, $a1, $a2);
        case 170: return sys_sethostname($a0, $a1);
        case 186: return rd64(Sched::$cur + T_PID);         // gettid
        case 200: return sys_tgkill(-1, $a0, $a1);          // tkill
        case 201: return sys_time($a0);
        case 202: return sys_futex($a0, $a1, $a2, $a3, $a4, $a5);
        case 203: return sys_sched_setaffinity($a0, $a1, $a2);
        case 204: return sys_sched_getaffinity($a0, $a1, $a2);
        case 217: return vfs_getdents64($a0, $a1, $a2);
        case 218: wr64(Sched::$cur + T_CTID, $a0); return rd64(Sched::$cur + T_PID); // set_tid_address
        case 228: return sys_clock_gettime($a0, $a1);
        case 229: return sys_clock_getres($a0, $a1);
        case 230: return sys_clock_nanosleep($a0, $a1, $a2, $a3);
        case 231: group_exit(($a0 & 0xFF) << 8); return 0;  // exit_group
        case 234: return sys_tgkill($a0, $a1, $a2);
        case 235: return sys_utimes($a0, $a1);
        case 257: return sys_openat($a0, $a1, $a2, $a3);
        case 258: return sys_mkdirat($a0, $a1, $a2);
        case 259: return sys_mknodat($a0, $a1, $a2, $a3);
        case 260: return 0;                                 // fchownat
        case 262: return sys_fstatat($a0, $a1, $a2, $a3);
        case 263: return sys_unlinkat($a0, $a1, $a2);
        case 264: return sys_renameat2($a0, $a1, $a2, $a3, 0);
        case 265: return -EPERM;                            // linkat
        case 266: return sys_symlinkat($a0, $a1, $a2);
        case 267: return sys_readlinkat($a0, $a1, $a2, $a3);
        case 268: return sys_fchmodat($a0, $a1, $a2);
        case 269: return sys_faccessat($a0, $a1, $a2);
        case 270: return sys_pselect6($a0, $a1, $a2, $a3, $a4, $a5);
        case 271: return sys_ppoll($a0, $a1, $a2, $a3, $a4);
        case 273: return 0;                                 // set_robust_list
        case 280: return sys_utimensat($a0, $a1, $a2, $a3);
        case 292: return sys_dup3($a0, $a1, $a2);
        case 293: return sys_pipe2($a0, $a1);
        case 302: return sys_prlimit($a0, $a1, $a2, $a3);
        case 306: return 0;                                 // syncfs
        case 309: return sys_getcpu($a0, $a1);
        case 314: return sys_sched_setattr($a0, $a1, $a2);
        case 315: return sys_sched_getattr($a0, $a1, $a2, $a3);
        case 316: return sys_renameat2($a0, $a1, $a2, $a3, $a4);
        case 318: return sys_getrandom($a0, $a1, $a2);
        case 334: return -ENOSYS;                           // rseq: glibc copes
        case 435: return -ENOSYS;
        case 436: return sys_close_range($a0, $a1, $a2);                           // clone3: glibc falls back to clone
        case 439: return sys_faccessat($a0, $a1, $a2);      // faccessat2
    }
    syscall_unimplemented($nr);
    return -ENOSYS;
}

function syscall_unimplemented(int $nr): void
{
    if ($nr < 0 || $nr >= 4096 * 8) {
        return;
    }
    $byte = Sys::$warned + ($nr >> 3);
    $bit = 1 << ($nr & 7);
    if ((rd8($byte) & $bit) != 0) {
        return;
    }
    wr8($byte, rd8($byte) | $bit);
    klog("");
    kputz(Proc::$exe);
    kputs("[");
    kput_dec(Proc::$pid);
    kputs("]: unimplemented syscall ");
    kput_dec($nr);
    kputs("\n");
}

// ---- files -----------------------------------------------------------

function sys_openat(int $dirfd, int $upath, int $flags, int $mode): int
{
    $ino = resolve_user($dirfd, $upath, ($flags & O_NOFOLLOW) == 0);
    if ($ino == -ENOENT && ($flags & O_CREAT) != 0) {
        $ino = ramw_open_create($mode);
        if ($ino < 0) {
            return $ino;
        }
        return vfs_open($ino, $flags & ~O_TRUNC);
    }
    if ($ino < 0) {
        return $ino;
    }
    if (($flags & O_CREAT) != 0 && ($flags & O_EXCL) != 0) {
        return -EEXIST;
    }
    if (ino_is($ino, S_IFLNK) && ($flags & O_PATH) == 0) {
        return -ELOOP; // O_NOFOLLOW on a symlink
    }
    return vfs_open($ino, $flags);
}

function sys_fstat(int $fd, int $buf): int
{
    $ino = fd_ino($fd);
    if ($ino < 0) {
        return -EBADF;
    }
    return vfs_stat($ino, $buf);
}

const AT_SYMLINK_NOFOLLOW = 0x100;
const AT_EMPTY_PATH = 0x1000;

function sys_fstatat(int $dirfd, int $upath, int $buf, int $flags): int
{
    if (($flags & AT_EMPTY_PATH) != 0) {
        if (!user_ok($upath, 1)) {
            return -EFAULT;
        }
        if (rd8($upath) == 0) {
            if ($dirfd == AT_FDCWD) {
                return vfs_stat(ramfs_find(Proc::$cwd, Proc::$cwdlen), $buf);
            }
            return sys_fstat($dirfd, $buf);
        }
    }
    $ino = resolve_user($dirfd, $upath, ($flags & AT_SYMLINK_NOFOLLOW) == 0);
    if ($ino < 0) {
        return $ino;
    }
    return vfs_stat($ino, $buf);
}

function sys_faccessat(int $dirfd, int $upath, int $mode): int
{
    $ino = resolve_user($dirfd, $upath, true);
    if ($ino < 0) {
        return $ino;
    }
    if (($mode & 2) != 0 && proc_kind($ino) != 0) {
        return -EACCES;
    }
    if (($mode & 1) != 0 && (ino_mode($ino) & 0x49) == 0) {
        return -EACCES;
    }
    return 0;
}

function sys_readlinkat(int $dirfd, int $upath, int $buf, int $size): int
{
    if ($size <= 0) {
        return -EINVAL;
    }
    if (!user_ok($upath, 1)) {
        return -EFAULT;
    }
    $ino = 0;
    if (rd8($upath) == 0) {
        // Empty path: the symlink an O_PATH descriptor refers to.
        if ($dirfd == AT_FDCWD) {
            return -ENOENT;
        }
        $ino = fd_ino($dirfd);
        if ($ino < 0) {
            return -EBADF;
        }
        Path::$ptask = Sched::$cur;
    } else {
        $ino = resolve_user($dirfd, $upath, false);
    }
    if ($ino < 0) {
        return $ino;
    }
    if (!ino_is($ino, S_IFLNK)) {
        return -EINVAL;
    }
    $src = ino_data($ino);
    $n = ino_size($ino);
    if ($ino == ramfs_find_str("proc/self/exe")) {
        $src = proc_exe_ptr(Path::$ptask);
        $n = proc_exe_len(Path::$ptask);
    }
    if ($n > $size) {
        $n = $size;
    }
    if (!user_ok($buf, $n)) {
        return -EFAULT;
    }
    kmemcpy($buf, $src, $n);
    return $n;
}

// readv/writev: struct iovec { void *base; size_t len; }
function sys_rwv(int $fd, int $iov, int $cnt, bool $write): int
{
    if ($cnt < 0 || $cnt > 1024) {
        return -EINVAL;
    }
    if (!user_ok($iov, $cnt * 16)) {
        return -EFAULT;
    }
    $total = 0;
    $i = 0;
    while ($i < $cnt) {
        $base = rd64($iov + $i * 16);
        $len = rd64($iov + $i * 16 + 8);
        if ($len != 0) {
            $r = 0;
            if ($write) {
                $r = vfs_write($fd, $base, $len);
            } else {
                $r = vfs_read($fd, $base, $len);
            }
            if ($r < 0) {
                if ($total > 0) {
                    return $total;
                }
                return $r;
            }
            $total += $r;
            if ($r < $len) {
                return $total;
            }
        }
        $i++;
    }
    return $total;
}

function sys_ioctl(int $fd, int $req, int $arg): int
{
    $ino = fd_ino($fd);
    if ($ino < 0) {
        return -EBADF;
    }
    if ($req == FIONBIO || $req == 0x5451 || $req == 0x5450) {
        if ($req == FIONBIO) {
            if (!user_ok($arg, 4)) {
                return -EFAULT;
            }
            $of = fd_file($fd);
            $fl = rd64($of + OF_FLAGS) & ~O_NONBLOCK;
            if (rd32($arg) != 0) {
                $fl |= O_NONBLOCK;
            }
            wr64($of + OF_FLAGS, $fl);
        } else {
            wr64(fd_rec($fd) + 8, $req == 0x5451 ? 1 : 0);   // FIOCLEX / FIONCLEX
        }
        return 0;
    }
    $of = fd_file($fd);
    if (rd64($of + OF_KIND) != 0) {
        return kobj_ioctl($of, $req, $arg);
    }
    if (ino_dev($ino) == DEV_TTY) {
        return tty_ioctl(Tty::$con, $req, $arg, false);
    }
    if (ino_dev($ino) == DEV_RANDOM) {
        return random_ioctl($req, $arg);
    }
    return -ENOTTY;
}

function sys_dup2(int $old, int $new): int
{
    if (!fd_valid($old)) {
        return -EBADF;
    }
    return fd_dup_to($old, $new, false);
}

function sys_dup3(int $old, int $new, int $flags): int
{
    if ($old == $new || ($flags & ~O_CLOEXEC) != 0) {
        return -EINVAL;
    }
    if (!fd_valid($old)) {
        return -EBADF;
    }
    return fd_dup_to($old, $new, ($flags & O_CLOEXEC) != 0);
}

const F_DUPFD = 0;
const F_GETFD = 1;
const F_SETFD = 2;
const F_GETFL = 3;
const F_SETFL = 4;
const F_GETLK = 5;
const F_SETLK = 6;
const F_SETLKW = 7;
const F_DUPFD_CLOEXEC = 1030;

function sys_fcntl(int $fd, int $cmd, int $arg): int
{
    if (!fd_valid($fd)) {
        return -EBADF;
    }
    $r = fd_rec($fd);
    $of = fd_file($fd);
    if ($cmd == F_DUPFD || $cmd == F_DUPFD_CLOEXEC) {
        return fd_dup_min($fd, $arg, $cmd == F_DUPFD_CLOEXEC);
    }
    if ($cmd == F_GETFD) {
        return rd64($r + 8);
    }
    if ($cmd == F_SETFD) {
        wr64($r + 8, $arg & 1);
        return 0;
    }
    if ($cmd == F_GETFL) {
        return rd64($of + OF_FLAGS);
    }
    if ($cmd == F_SETFL) {
        // Only O_APPEND / O_NONBLOCK style status bits may change.
        $keep = rd64($of + OF_FLAGS) & ~0x2C00;
        wr64($of + OF_FLAGS, $keep | ($arg & 0x2C00));
        return 0;
    }
    if ($cmd == F_GETLK) {
        if (!user_ok($arg, 32)) {
            return -EFAULT;
        }
        wr16($arg, 2);    // F_UNLCK: nobody else holds locks
        return 0;
    }
    if ($cmd == F_SETLK || $cmd == F_SETLKW || $cmd == 37 || $cmd == 38) {
        return 0;     // (also F_OFD_SETLK/SETLKW)
    }
    if ($cmd == 1033 || $cmd == 1034) {   // F_ADD_SEALS / F_GET_SEALS
        return 0;
    }
    if ($cmd == 1031 || $cmd == 1032) {   // F_SETPIPE_SZ / F_GETPIPE_SZ
        return PIPE_SIZE;
    }
    return -EINVAL;
}

function sys_getcwd(int $buf, int $size): int
{
    $n = Proc::$cwdlen + 2; // leading '/' and NUL
    if ($size < $n) {
        return -ERANGE;
    }
    if (!user_ok($buf, $n)) {
        return -EFAULT;
    }
    wr8($buf, 47);
    kmemcpy($buf + 1, Proc::$cwd, Proc::$cwdlen);
    wr8($buf + 1 + Proc::$cwdlen, 0);
    return $n;
}

function set_cwd(int $ino): int
{
    if (!ino_is($ino, S_IFDIR)) {
        return -ENOTDIR;
    }
    kmemcpy(Proc::$cwd, ino_name($ino), ino_namelen($ino));
    Proc::$cwdlen = ino_namelen($ino);
    return 0;
}

function sys_chdir(int $upath): int
{
    $ino = resolve_user(AT_FDCWD, $upath, true);
    if ($ino < 0) {
        return $ino;
    }
    return set_cwd($ino);
}

function sys_fchdir(int $fd): int
{
    $ino = fd_ino($fd);
    if ($ino < 0) {
        return -EBADF;
    }
    return set_cwd($ino);
}

// ---- memory ----------------------------------------------------------

// ---- process / system ------------------------------------------------

const ARCH_SET_GS = 0x1001;
const ARCH_SET_FS = 0x1002;
const ARCH_GET_FS = 0x1003;
const ARCH_GET_GS = 0x1004;

function sys_arch_prctl(int $code, int $addr): int
{
    if ($code == ARCH_SET_FS || $code == ARCH_SET_GS) {
        if ($addr < 0 || $addr >= USER_TOP) {
            return -EPERM;
        }
        if ($code == ARCH_SET_FS) {
            Proc::$fs_base = $addr;
            wrmsr(MSR_FS_BASE, $addr);
        } else {
            wr64(Sched::$cur + T_GSBASE, $addr);
            wrmsr(MSR_GS_BASE, $addr);
        }
        return 0;
    }
    if ($code == ARCH_GET_FS || $code == ARCH_GET_GS) {
        if (!user_ok($addr, 8)) {
            return -EFAULT;
        }
        if ($code == ARCH_GET_FS) {
            wr64($addr, rdmsr(MSR_FS_BASE));
        } else {
            wr64($addr, rdmsr(MSR_GS_BASE));
        }
        return 0;
    }
    return -EINVAL;
}

function uts_field(int $buf, int $i, string $s): void
{
    $p = cstr_ptr($s);
    kmemcpy($buf + $i * 65, $p, kstrlen($p));
}

function sys_uname(int $buf): int
{
    if (!user_ok($buf, 390)) {
        return -EFAULT;
    }
    kmemset($buf, 0, 390);
    uts_field($buf, 0, "Linux");
    kmemcpy($buf + 65, Sys::$hostname, Sys::$hostlen);
    uts_field($buf, 2, "6.12.0-phpkernel");
    uts_field($buf, 3, "#1 SMP PREEMPT_DYNAMIC aPHP");
    uts_field($buf, 4, "x86_64");
    uts_field($buf, 5, "(none)");
    return 0;
}

function sys_sethostname(int $name, int $len): int
{
    if ($len < 0 || $len > 64) {
        return -EINVAL;
    }
    if (!user_ok($name, $len)) {
        return -EFAULT;
    }
    kmemcpy(Sys::$hostname, $name, $len);
    Sys::$hostlen = $len;
    return 0;
}

function sys_getres(int $a, int $b, int $c): int
{
    if (!user_ok($a, 4) || !user_ok($b, 4) || !user_ok($c, 4)) {
        return -EFAULT;
    }
    wr32($a, 0);
    wr32($b, 0);
    wr32($c, 0);
    return 0;
}

const REBOOT_MAGIC1 = 0xfee1dead;
const RB_AUTOBOOT = 0x01234567;
const RB_HALT = 0xCDEF0123;
const RB_POWER_OFF = 0x4321FEDC;
const RB_ENABLE_CAD = 0x89ABCDEF;
const RB_DISABLE_CAD = 0;

function sys_reboot(int $magic, int $magic2, int $cmd): int
{
    if (($magic & 0xFFFFFFFF) != REBOOT_MAGIC1) {
        return -EINVAL;
    }
    $cmd &= 0xFFFFFFFF;
    if ($cmd == RB_ENABLE_CAD || $cmd == RB_DISABLE_CAD) {
        return 0;
    }
    if ($cmd == RB_AUTOBOOT) {
        klog("reboot: Restarting system\n");
        outb(0xCF9, 0x02);
        outb(0xCF9, 0x06);      // PCI reset control: hard reset
        kbc_wait_write();
        outb(KBC_STAT, 0xFE);   // i8042 reset line, the fallback
    } else if ($cmd == RB_POWER_OFF) {
        klog("reboot: Power down\n");
        outw(0x604, 0x2000);    // QEMU q35/ich9 ACPI PM1a_CNT: S5
        outw(0xB004, 0x2000);   // QEMU piix4
        outw(0x4004, 0x3400);   // VirtualBox
    } else if ($cmd == RB_HALT) {
        klog("reboot: System halted\n");
    } else {
        return -EINVAL;
    }
    cpu_cli();
    while (true) {
        cpu_halt();
    }
    return 0;
}

const RLIM_INFINITY = -1;

function sys_prlimit(int $pid, int $res, int $new, int $old): int
{
    if ($pid != 0 && $pid != Proc::$pid) {
        return -ESRCH;
    }
    if ($res < 0 || $res >= 16) {
        return -EINVAL;
    }
    if ($old != 0) {
        if (!user_ok($old, 16)) {
            return -EFAULT;
        }
        $cur = RLIM_INFINITY;
        $max = RLIM_INFINITY;
        if ($res == 3) {          // RLIMIT_STACK
            $cur = STACK_MAX;
        } else if ($res == 7) {   // RLIMIT_NOFILE
            $cur = NR_FDS;
            $max = NR_FDS;
        } else if ($res == 4) {   // RLIMIT_CORE
            $cur = 0;
        }
        wr64($old, $cur);
        wr64($old + 8, $max);
    }
    return 0;
}

function sys_sysinfo(int $buf): int
{
    if (!user_ok($buf, 112)) {
        return -EFAULT;
    }
    kmemset($buf, 0, 112);
    wr64($buf, intdiv(time_boot_ns(), 1000000000));     // uptime
    wr64($buf + 32, Pmm::$total * PAGE);                // totalram
    wr64($buf + 40, (Pmm::$total - Pmm::$used) * PAGE); // freeram
    wr16($buf + 80, Sched::$nr);                        // procs
    wr32($buf + 104, 1);                                // mem_unit
    return 0;
}

function sys_getrandom(int $buf, int $len, int $flags): int
{
    if ($len < 0) {
        return -EINVAL;
    }
    if ($len > 33554431) {
        $len = 33554431;
    }
    if (!user_ok($buf, $len)) {
        return -EFAULT;
    }
    random_fill($buf, $len);
    return $len;
}


// ---- time ------------------------------------------------------------

function sys_clock_gettime(int $clk, int $ts): int
{
    if ($clk < 0 || $clk > 11) {
        return -EINVAL;
    }
    if (!user_ok($ts, 16)) {
        return -EFAULT;
    }
    clock_write_timespec($clk, $ts);
    return 0;
}

function sys_clock_getres(int $clk, int $ts): int
{
    if ($clk < 0 || $clk > 11) {
        return -EINVAL;
    }
    if ($ts != 0) {
        if (!user_ok($ts, 16)) {
            return -EFAULT;
        }
        wr64($ts, 0);
        wr64($ts + 8, 1);
    }
    return 0;
}

function sys_gettimeofday(int $tv, int $tz): int
{
    if ($tv != 0) {
        if (!user_ok($tv, 16)) {
            return -EFAULT;
        }
        $b = time_boot_ns();
        wr64($tv, Clock::$epoch0 + intdiv($b, 1000000000));
        wr64($tv + 8, intdiv($b % 1000000000, 1000));
    }
    if ($tz != 0) {
        if (!user_ok($tz, 8)) {
            return -EFAULT;
        }
        wr64($tz, 0);
    }
    return 0;
}

function sys_time(int $tloc): int
{
    $t = time_real_sec();
    if ($tloc != 0) {
        if (!user_ok($tloc, 8)) {
            return -EFAULT;
        }
        wr64($tloc, $t);
    }
    return $t;
}

// Sleep until a boot-ns deadline. 0 when it passed, or -ERESTARTNOHAND if
// a signal came first (and the remaining time is written to $rem).
function sleep_until(int $deadline_ns, int $rem): int
{
    while (time_boot_ns() < $deadline_ns) {
        if (signal_pending()) {
            if ($rem != 0 && user_ok($rem, 16)) {
                $left = $deadline_ns - time_boot_ns();
                if ($left < 0) {
                    $left = 0;
                }
                wr64($rem, intdiv($left, 1000000000));
                wr64($rem + 8, $left % 1000000000);
            }
            return -ERESTARTNOHAND;
        }
        sleep_on(0, $deadline_ns);
    }
    return 0;
}

function read_timespec(int $ts): int
{
    $sec = rd64($ts);
    $nsec = rd64($ts + 8);
    if ($sec < 0 || $nsec < 0 || $nsec >= 1000000000) {
        return -1;
    }
    return $sec * 1000000000 + $nsec;
}

function sys_nanosleep(int $req, int $rem): int
{
    if (!user_ok($req, 16)) {
        return -EFAULT;
    }
    $ns = read_timespec($req);
    if ($ns < 0) {
        return -EINVAL;
    }
    return sleep_until(time_boot_ns() + $ns, $rem);
}

function sys_clock_nanosleep(int $clk, int $flags, int $req, int $rem): int
{
    if (!user_ok($req, 16)) {
        return -EFAULT;
    }
    if (($flags & 1) != 0) {      // TIMER_ABSTIME
        $sec = rd64($req);
        $nsec = rd64($req + 8);
        if ($sec < 0 || $nsec < 0 || $nsec >= 1000000000) {
            return -EINVAL;
        }
        if (clock_is_real($clk)) {
            $sec -= Clock::$epoch0; // to seconds since boot
        }
        $deadline = $sec * 1000000000 + $nsec;
        if ($sec < 0) {
            $deadline = 0;
        }
        return sleep_until($deadline, 0);
    }
    $ns = read_timespec($req);
    if ($ns < 0) {
        return -EINVAL;
    }
    return sleep_until(time_boot_ns() + $ns, $rem);
}
