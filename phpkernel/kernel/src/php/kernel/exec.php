<?php
// execve: map an ELF (and its PT_INTERP dynamic linker, if any) into a
// fresh address space and build the System V initial stack
// (argc/argv/envp/auxv) the Linux ABI specifies.

const STACK_TOP = 0x7FFFFFFFF000;
const STACK_MAX = 0x800000;           // 8 MiB, RLIMIT_STACK default
const STACK_INIT = 0x20000;           // mapped eagerly; the rest on fault
const MMAP_TOP = 0x7F0000000000;
const PIE_BASE = 0x555555554000;

const AT_NULL = 0;
const AT_PHDR = 3;
const AT_PHENT = 4;
const AT_PHNUM = 5;
const AT_PAGESZ = 6;
const AT_BASE = 7;
const AT_FLAGS = 8;
const AT_ENTRY = 9;
const AT_UID = 11;
const AT_EUID = 12;
const AT_GID = 13;
const AT_EGID = 14;
const AT_PLATFORM = 15;
const AT_HWCAP = 16;
const AT_CLKTCK = 17;
const AT_SECURE = 23;
const AT_RANDOM = 25;
const AT_HWCAP2 = 26;
const AT_EXECFN = 31;
const AT_MINSIGSTKSZ = 51;

final class Proc
{
    public static int $pid = 1;
    public static int $pml4 = 0;
    public static int $mm = 0;         // address space record (mm/vma.php)
    public static int $exe = 0;        // kernel buffer: absolute exe path
    public static int $exelen = 0;
    public static int $cwd = 0;        // kernel buffer: cwd, no leading '/'
    public static int $cwdlen = 0;
    public static int $sp = 0;         // stack builder cursor
    public static int $fs_base = 0;
    public static int $umask = 0x12;
}

final class Exec
{
    public static int $args = 0;     // argv + envp strings, packed
    public static int $alen = 0;
    public static int $argc = 0;
    public static int $envc = 0;
    public static int $fname = 0;    // filename as given (AT_EXECFN)
    public static int $fnlen = 0;
    public static int $exe = 0;      // resolved absolute path
    public static int $exelen = 0;
}

const ARG_MAX = 131072;

function proc_init(): void
{
    Exec::$args = kpage_alloc(intdiv(ARG_MAX, PAGE));
    Exec::$fname = kpage_alloc(1);
    Exec::$exe = kpage_alloc(1);
}

// Push $n bytes from kernel/user memory onto the new user stack.
function stack_push_mem(int $src, int $n): int
{
    Proc::$sp = Proc::$sp - $n;
    kmemcpy(Proc::$sp, $src, $n);
    return Proc::$sp;
}

function stack_push_str(int $src, int $n): int
{
    Proc::$sp = Proc::$sp - 1;
    wr8(Proc::$sp, 0);
    return stack_push_mem($src, $n);
}

function stack_push_lit(string $s): int
{
    $p = cstr_ptr($s);
    return stack_push_str($p, kstrlen($p));
}

final class Elf
{
    public static int $entry = 0;
    public static int $phdr = 0;
    public static int $phnum = 0;
    public static int $phent = 0;
    public static int $bias = 0;
    public static int $end = 0;       // page-aligned end of the highest segment
    public static int $interp = -1;   // PT_INTERP inode, or -1
}

const PT_LOAD = 1;
const PT_INTERP = 3;
const PT_PHDR = 6;

// Check the ELF header of the file at inode $ino. 0 or -ENOEXEC.
function elf_check(int $img, int $size): int
{
    if ($size < 64 || rd32($img) != 0x464C457F) {
        return -ENOEXEC;
    }
    if (rd8($img + 4) != 2 || rd8($img + 5) != 1 || rd16($img + 18) != 62) {
        return -ENOEXEC; // not ELF64 little-endian x86-64
    }
    $type = rd16($img + 16);
    if ($type != 2 && $type != 3) {
        return -ENOEXEC;
    }
    $phoff = rd64($img + 32);
    $phent = rd16($img + 54);
    $phnum = rd16($img + 56);
    if ($phent < 56 || $phnum == 0 || $phoff + $phent * $phnum > $size) {
        return -ENOEXEC;
    }
    return 0;
}

// Map the PT_LOAD segments of the ELF at inode $ino into the current
// address space. ET_EXEC loads where it says; ET_DYN at $base (or, when
// $base is 0, wherever there is room). Results in Elf::.
function elf_map(int $ino, int $base, bool $main): int
{
    $r = ramw_own($ino);
    if ($r < 0) {
        return $r;
    }
    $img = ino_data($ino);
    $size = ino_size($ino);
    $r = elf_check($img, $size);
    if ($r < 0) {
        return $r;
    }
    $type = rd16($img + 16);
    $phoff = rd64($img + 32);
    $phent = rd16($img + 54);
    $phnum = rd16($img + 56);

    // Extent of the loadable segments.
    $lo = -1;
    $hi = 0;
    $i = 0;
    while ($i < $phnum) {
        $ph = $img + $phoff + $i * $phent;
        if (rd32($ph) == PT_LOAD) {
            $va = rd64($ph + 16);
            $memsz = rd64($ph + 40);
            $off = rd64($ph + 8);
            if ((($va - $off) & 0xFFF) != 0 || $memsz < rd64($ph + 32) || $off + rd64($ph + 32) > $size) {
                return -ENOEXEC;
            }
            if ($lo < 0 || page_down($va) < $lo) {
                $lo = page_down($va);
            }
            if (page_up($va + $memsz) > $hi) {
                $hi = page_up($va + $memsz);
            }
        }
        $i++;
    }
    if ($lo < 0 || $hi <= $lo || $hi - $lo > MMAP_TOP) {
        return -ENOEXEC;
    }
    $bias = 0;
    if ($type == 3) {
        if ($base == 0) {
            $base = mm_find_gap($hi - $lo);
            if ($base < 0) {
                return -ENOMEM;
            }
        }
        $bias = $base - $lo;
    } else if ($lo < MMAP_MIN || $hi > MMAP_TOP) {
        return -ENOEXEC;
    }
    if (!vma_range_free($lo + $bias, $hi + $bias)) {
        return -ENOMEM;
    }

    $phdr = 0;
    $interp = -1;
    $i = 0;
    while ($i < $phnum) {
        $ph = $img + $phoff + $i * $phent;
        $ptype = rd32($ph);
        if ($ptype == PT_INTERP && $main) {
            $ioff = rd64($ph + 8);
            $ilen = rd64($ph + 32);
            if ($ilen < 2 || $ilen >= PATH_MAX || $ioff + $ilen > $size) {
                return -ENOEXEC;
            }
            kmemcpy(Path::$src, $img + $ioff, $ilen);
            $n = kstrlen(Path::$src);
            $interp = path_walk($n, true);
            if ($interp < 0) {
                return $interp;
            }
            if (!ino_is($interp, S_IFREG)) {
                return -EACCES;
            }
        }
        if ($ptype == PT_PHDR) {
            $phdr = rd64($ph + 16) + $bias;
        }
        if ($ptype == PT_LOAD) {
            $off = rd64($ph + 8);
            $va = rd64($ph + 16) + $bias;
            $filesz = rd64($ph + 32);
            $memsz = rd64($ph + 40);
            $pf = rd32($ph + 4);
            $prot = 0;
            if (($pf & 4) != 0) {
                $prot |= PROT_READ;
            }
            if (($pf & 2) != 0) {
                $prot |= PROT_WRITE;
            }
            if (($pf & 1) != 0) {
                $prot |= PROT_EXEC;
            }
            $start = page_down($va);
            $fend = page_up($va + $filesz);
            if ($filesz > 0) {
                if (mm_map($start, $fend - $start, $prot, 0, $ino, page_down($off), 0) < 0) {
                    return -ENOMEM;
                }
                // The rest of the last file page belongs to .bss: zero it.
                $tail = ($va + $filesz) & 0xFFF;
                if ($memsz > $filesz && $tail != 0) {
                    $k = mm_private_page($va + $filesz);
                    if ($k == 0) {
                        return -ENOMEM;
                    }
                    kmemset($k + $tail, 0, PAGE - $tail);
                }
            } else {
                $fend = $start;
            }
            $mend = page_up($va + $memsz);
            if ($mend > $fend) {
                if (mm_map($fend, $mend - $fend, $prot, 0, -1, 0, 0) < 0) {
                    return -ENOMEM;
                }
            }
            if ($phdr == 0 && $off <= $phoff && $phoff < $off + $filesz) {
                $phdr = $va + ($phoff - $off);
            }
        }
        $i++;
    }
    Elf::$entry = rd64($img + 24) + $bias;
    Elf::$phdr = $phdr;
    Elf::$phnum = $phnum;
    Elf::$phent = $phent;
    Elf::$bias = $bias;
    Elf::$end = $hi + $bias;
    if ($main) {
        Elf::$interp = $interp;
    }
    return 0;
}

function auxv(int $p, int $type, int $val): int
{
    wr64($p, $type);
    wr64($p + 8, $val);
    return $p + 16;
}

// ---- argument block ----------------------------------------------------------

function args_push(int $src, int $n): bool
{
    if (Exec::$alen + $n + 1 > ARG_MAX) {
        return false;
    }
    kmemcpy(Exec::$args + Exec::$alen, $src, $n);
    wr8(Exec::$args + Exec::$alen + $n, 0);
    Exec::$alen = Exec::$alen + $n + 1;
    return true;
}

function args_push_lit(string $s): bool
{
    $p = cstr_ptr($s);
    return args_push($p, kstrlen($p));
}

// Append the strings of a user char *[] (from index $skip on). Returns
// how many, or -errno.
function args_copy_vec(int $uvec, int $skip): int
{
    if ($uvec == 0) {
        return 0;
    }
    $i = 0;
    $count = 0;
    while (true) {
        if (!user_ok($uvec + $i * 8, 8)) {
            return -EFAULT;
        }
        $s = rd64($uvec + $i * 8);
        if ($s == 0) {
            return $count;
        }
        if ($i >= $skip) {
            $n = 0;
            while (true) {
                if ($n == 0 || (($s + $n) & 0xFFF) == 0) {
                    if (!user_ok($s + $n, 1)) {
                        return -EFAULT;
                    }
                }
                if (Exec::$alen + $n >= ARG_MAX) {
                    return -E2BIG;
                }
                $c = rd8($s + $n);
                wr8(Exec::$args + Exec::$alen + $n, $c);
                $n++;
                if ($c == 0) {
                    break;
                }
            }
            Exec::$alen = Exec::$alen + $n;
            $count++;
        }
        $i++;
    }
    return $count;
}

// Remember Path::$out (the resolved path) as "/..." for /proc/self/exe.
function exec_note_path(): void
{
    wr8(Exec::$exe, 47);
    kmemcpy(Exec::$exe + 1, Path::$out, Path::$outlen);
    Exec::$exelen = Path::$outlen + 1;
}

function sys_execve(int $f, int $upath, int $argv, int $envp): int
{
    $n = copy_user_path($upath, Path::$src);
    if ($n < 0) {
        return $n;
    }
    if ($n == 0) {
        return -ENOENT;
    }
    kmemcpy(Exec::$fname, Path::$src, $n);
    Exec::$fnlen = $n;
    $ino = path_walk($n, true);
    if ($ino < 0) {
        return $ino;
    }
    if (!ino_is($ino, S_IFREG) || (ino_mode($ino) & 0x49) == 0 || ino_noexec($ino)) {
        return -EACCES;
    }
    exec_note_path();
    Exec::$alen = 0;
    Exec::$argc = 0;
    $data = ino_data($ino);
    $size = ino_size($ino);
    if ($size >= 2 && rd8($data) == 35 && rd8($data + 1) == 33) {
        // "#!interpreter [arg]": argv becomes interp, [arg], file, argv[1..]
        $end = 2;
        while ($end < $size && $end < 256 && rd8($data + $end) != 10) {
            $end++;
        }
        $i = 2;
        while ($i < $end && (rd8($data + $i) == 32 || rd8($data + $i) == 9)) {
            $i++;
        }
        $is = $i;
        while ($i < $end && rd8($data + $i) != 32 && rd8($data + $i) != 9) {
            $i++;
        }
        $ilen = $i - $is;
        while ($i < $end && (rd8($data + $i) == 32 || rd8($data + $i) == 9)) {
            $i++;
        }
        $as = $i;
        $ae = $end;
        while ($ae > $as && (rd8($data + $ae - 1) == 32 || rd8($data + $ae - 1) == 9 || rd8($data + $ae - 1) == 13)) {
            $ae--;
        }
        if ($ilen == 0) {
            return -ENOEXEC;
        }
        args_push($data + $is, $ilen);
        Exec::$argc = 1;
        if ($ae > $as) {
            args_push($data + $as, $ae - $as);
            Exec::$argc = 2;
        }
        args_push(Exec::$fname, Exec::$fnlen);
        Exec::$argc = Exec::$argc + 1;
        $c = args_copy_vec($argv, 1);
        if ($c < 0) {
            return $c;
        }
        Exec::$argc = Exec::$argc + $c;
        kmemcpy(Path::$src, $data + $is, $ilen);
        $ino = path_walk($ilen, true);
        if ($ino < 0) {
            return $ino;
        }
        if (!ino_is($ino, S_IFREG) || (ino_mode($ino) & 0x49) == 0 || ino_noexec($ino)) {
            return -EACCES;
        }
        exec_note_path();
    } else {
        $c = args_copy_vec($argv, 0);
        if ($c < 0) {
            return $c;
        }
        Exec::$argc = $c;
    }
    $e = args_copy_vec($envp, 0);
    if ($e < 0) {
        return $e;
    }
    Exec::$envc = $e;
    return exec_image($ino, $f);
}

// The kernel starting init: argv = { path }, envp = { HOME=/, TERM=linux }.
function exec_kernel(int $ino, int $path, int $plen, int $frame): int
{
    kmemcpy(Exec::$fname, $path, $plen);
    Exec::$fnlen = $plen;
    exec_note_path();
    Exec::$alen = 0;
    args_push($path, $plen);
    args_push_lit("HOME=/");
    args_push_lit("TERM=linux");
    Exec::$argc = 1;
    Exec::$envc = 2;
    return exec_image($ino, $frame);
}

// Replace the current process image with the ELF at inode $ino, using the
// argument block in Exec. On success $frame enters the new program.
function exec_image(int $ino, int $frame): int
{
    $r = elf_check(ino_data($ino), ino_size($ino));
    if ($r < 0) {
        return $r;
    }
    $mm = mm_new();
    if ($mm == 0) {
        return -ENOMEM;
    }
    $old = Proc::$mm;
    Proc::$mm = $mm;
    Proc::$pml4 = rd64($mm + MM_PML4);
    write_cr3(Proc::$pml4);

    $base = 0;
    if (rd16(ino_data($ino) + 16) == 3) {
        $base = PIE_BASE;
    }
    $r = elf_map($ino, $base, true);
    $entry = Elf::$entry;
    $phdr = Elf::$phdr;
    $phnum = Elf::$phnum;
    $phent = Elf::$phent;
    $end = Elf::$end;
    $ibase = 0;
    if ($r == 0 && Elf::$interp >= 0) {
        $r = elf_map(Elf::$interp, 0, false);
        $ibase = Elf::$bias;
    }
    $words = 1 + (Exec::$argc + 1) + (Exec::$envc + 1) + 2 * 24;
    $need = page_up(Exec::$alen + Exec::$fnlen + $words * 8 + 256 + 16384);
    if ($need > STACK_MAX - PAGE) {
        $r = -E2BIG;
    }
    if ($r == 0 && mm_map(STACK_TOP - STACK_MAX, STACK_MAX, PROT_READ | PROT_WRITE, VM_STACK, -1, 0, 0) < 0) {
        $r = -ENOMEM;
    }
    if ($r == 0 && !user_ok(STACK_TOP - $need, $need)) {
        $r = -ENOMEM;
    }
    $vdso = 0;
    if ($r == 0) {
        $vdso = vdso_map();
    }
    if ($r < 0) {
        Proc::$mm = $old;
        if ($old != 0) {
            Proc::$pml4 = rd64($old + MM_PML4);
            write_cr3(Proc::$pml4);
        }
        mm_put($mm);
        return $r;
    }
    // Point of no return.
    exec_kill_threads();
    if ($old != 0) {
        mm_put($old);
    }
    wr64(Sched::$cur + T_MM, $mm);
    wr64($mm + MM_BRK0, $end);
    wr64($mm + MM_BRK, $end);
    kmemcpy(Proc::$exe, Exec::$exe, Exec::$exelen);
    wr8(Proc::$exe + Exec::$exelen, 0);
    Proc::$exelen = Exec::$exelen;

    // Strings at the top of the stack, then the pointer block.
    Proc::$sp = STACK_TOP - 16;
    $execfn = stack_push_str(Exec::$fname, Exec::$fnlen);
    $platform = stack_push_lit("x86_64");
    $strs = stack_push_mem(Exec::$args, Exec::$alen);
    exec_note_comm($strs);
    Proc::$sp = Proc::$sp & ~15;
    Proc::$sp = Proc::$sp - 16;
    $rand = Proc::$sp;
    random_fill($rand, 16);

    $sp = (Proc::$sp - $words * 8) & ~15;
    $p = $sp;
    wr64($p, Exec::$argc);
    $p += 8;
    $s = $strs;
    $i = 0;
    while ($i < Exec::$argc + Exec::$envc) {
        if ($i == Exec::$argc) {
            wr64($p, 0);       // end of argv
            $p += 8;
        }
        wr64($p, $s);
        $p += 8;
        $s += kstrlen($s) + 1;
        $i++;
    }
    if (Exec::$envc == 0) {
        wr64($p, 0);
        $p += 8;
    }
    wr64($p, 0);
    $p += 8;
    if ($vdso != 0) {
        $p = auxv($p, AT_SYSINFO_EHDR, $vdso);
    }
    $p = auxv($p, AT_PHDR, $phdr);
    $p = auxv($p, AT_PHENT, $phent);
    $p = auxv($p, AT_PHNUM, $phnum);
    $p = auxv($p, AT_PAGESZ, PAGE);
    $p = auxv($p, AT_BASE, $ibase);
    $p = auxv($p, AT_FLAGS, 0);
    $p = auxv($p, AT_ENTRY, $entry);
    $p = auxv($p, AT_UID, 0);
    $p = auxv($p, AT_EUID, 0);
    $p = auxv($p, AT_GID, 0);
    $p = auxv($p, AT_EGID, 0);
    $p = auxv($p, AT_PLATFORM, $platform);
    $p = auxv($p, AT_HWCAP, Cpu::$hwcap);
    $p = auxv($p, AT_CLKTCK, PIT_HZ);
    $p = auxv($p, AT_SECURE, 0);
    $p = auxv($p, AT_RANDOM, $rand);
    $p = auxv($p, AT_HWCAP2, 0);
    $p = auxv($p, AT_EXECFN, $execfn);
    $p = auxv($p, AT_MINSIGSTKSZ, 2048 + fpu_area_size());
    $p = auxv($p, AT_NULL, 0);

    // Fresh register state: everything zero, as Linux does at exec.
    kmemset($frame, 0, FRAME_SIZE);
    wr64($frame + F_VEC, 256);
    $start = $entry;
    if ($ibase != 0) {
        $start = Elf::$entry;   // the dynamic linker's entry point
    }
    wr64($frame + F_RIP, $start);
    wr64($frame + F_CS, USER_CS);
    wr64($frame + F_RFLAGS, 0x202);
    wr64($frame + F_RSP, $sp);
    wr64($frame + F_SS, USER_DS);
    Proc::$fs_base = 0;
    wrmsr(MSR_FS_BASE, 0);
    wrmsr(MSR_GS_BASE, 0);
    fpu_reset();

    $t = Sched::$cur;
    wr64($t + T_GSBASE, 0);
    wr64($t + T_CTID, 0);
    fd_close_exec();
    signal_exec_reset($t);
    vfork_release($t);
    return 0;
}

// /proc bookkeeping: comm = basename of the file execve was given (as
// Linux does), and the user ranges holding the argv and env strings.
function exec_note_comm(int $strs): void
{
    $t = Sched::$cur;
    $s = 0;
    $i = 0;
    while ($i < Exec::$fnlen) {
        if (rd8(Exec::$fname + $i) == 47) {
            $s = $i + 1;
        }
        $i++;
    }
    $n = Exec::$fnlen - $s;
    if ($n > 15) {
        $n = 15;
    }
    kmemset($t + T_COMM, 0, 16);
    kmemcpy($t + T_COMM, Exec::$fname + $s, $n);
    // argv strings come first in Exec::$args: skip argc NUL-terminated ones.
    $off = 0;
    $k = 0;
    while ($k < Exec::$argc && $off < Exec::$alen) {
        if (rd8(Exec::$args + $off) == 0) {
            $k++;
        }
        $off++;
    }
    wr64($t + T_ARGSTART, $strs);
    wr64($t + T_ARGEND, $strs + $off);
    wr64($t + T_ENVEND, $strs + Exec::$alen);
}
