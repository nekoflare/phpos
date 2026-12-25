<?php
// Address spaces (mm) and their mappings (VMAs), demand paging and
// copy-on-write, and the memory syscalls (mmap, munmap, mprotect, mremap,
// madvise, brk).
//
// An mm is shared by the threads of a process. Its record (one page):
//    0 PML4 phys     8 users (tasks)    16 brk start     24 brk
//   32 VMA count    40 VMA array (kernel window)   48 array bytes backed
// The VMA array is sorted by address and never overlaps. A VMA (64 bytes):
//    0 start   8 end   16 prot (PROT_*)   24 flags (VM_*)
//   32 inode (-1: anonymous)   40 file offset of start   48 phys (VM_PFN)
//
// Pages are mapped on first touch. Private pages shared after fork (or
// with a file) are mapped read-only and copied on the first write. Each
// mapped page holds a page reference; PTE_SHARED marks MAP_SHARED pages
// (never copied) and PTE_NOREF device memory (not refcounted).

const PROT_READ = 1;
const PROT_WRITE = 2;
const PROT_EXEC = 4;

const VM_SHARED = 1;
const VM_HEAP = 2;
const VM_STACK = 4;
const VM_PFN = 8;

const MM_PML4 = 0;
const MM_USERS = 8;
const MM_BRK0 = 16;
const MM_BRK = 24;
const MM_NVMA = 32;
const MM_VMAS = 40;
const MM_VBYTES = 48;

const V_START = 0;
const V_END = 8;
const V_PROT = 16;
const V_FLAGS = 24;
const V_INO = 32;
const V_OFF = 40;
const V_PFN = 48;
const VMA_SIZE = 64;

const MMAP_MIN = 0x10000;

// dev_mmap() results besides a phys address or -errno.
const DEVMAP_NONE = -1000000;  // not a device: map the inode's data
const DEVMAP_INO = -1000001;   // map Dev::$map_ino at Dev::$map_off

final class Dev
{
    public static int $map_ino = -1;
    public static int $map_off = 0;
}

// Device mmap hook; drivers add cases here.
function dev_mmap(int $of, int $ino, int $off, int $len): int
{
    if (rd64($of + OF_KIND) == K_DRM) {
        return drm_mmap($of, $off, $len);
    }
    return DEVMAP_NONE;
}

// ---- mm objects ------------------------------------------------------------

// A new, empty address space (kernel half only). 0 when out of memory.
function mm_new(): int
{
    $p = pmm_alloc();
    if ($p == 0) {
        return 0;
    }
    $mm = phys_to_virt($p);
    $pml4 = vmm_new();
    $win = kwin_alloc();
    if ($pml4 == 0 || $win == 0 || !kwin_grow($win, 0, PAGE)) {
        if ($pml4 != 0) {
            pmm_free($pml4);
        }
        if ($win != 0) {
            kwin_free($win, PAGE);
        }
        pmm_free($p);
        return 0;
    }
    wr64($mm + MM_PML4, $pml4);
    wr64($mm + MM_USERS, 1);
    wr64($mm + MM_VMAS, $win);
    wr64($mm + MM_VBYTES, PAGE);
    return $mm;
}

function mm_get(int $mm): void
{
    wr64($mm + MM_USERS, rd64($mm + MM_USERS) + 1);
}

// Drop a user; the last one frees every page, table and mapping.
function mm_put(int $mm): void
{
    $n = rd64($mm + MM_USERS) - 1;
    wr64($mm + MM_USERS, $n);
    if ($n > 0) {
        return;
    }
    mm_clear($mm);
    pmm_free(rd64($mm + MM_PML4));
    kwin_free(rd64($mm + MM_VMAS), rd64($mm + MM_VBYTES));
    pmm_free($mm - Pmm::$hhdm);
}

// Unmap everything (exit: the record itself may still be in use).
function mm_clear(int $mm): void
{
    $n = rd64($mm + MM_NVMA);
    $v = rd64($mm + MM_VMAS);
    $i = 0;
    while ($i < $n) {
        ino_map_put(rd64($v + $i * VMA_SIZE + V_INO));
        $i++;
    }
    wr64($mm + MM_NVMA, 0);
    vmm_clear_user(rd64($mm + MM_PML4));
}

// fork: a copy-on-write duplicate of the current address space.
function mm_clone(int $src): int
{
    $mm = mm_new();
    if ($mm == 0) {
        return 0;
    }
    $n = rd64($src + MM_NVMA);
    if (!mm_vma_reserve($mm, $n)) {
        mm_put($mm);
        return 0;
    }
    // vmm_clone gives a whole new PML4: drop the empty one mm_new made.
    $pml4 = vmm_clone(rd64($src + MM_PML4));
    if ($pml4 == 0) {
        mm_put($mm);
        return 0;
    }
    pmm_free(rd64($mm + MM_PML4));
    wr64($mm + MM_PML4, $pml4);
    kmemcpy(rd64($mm + MM_VMAS), rd64($src + MM_VMAS), $n * VMA_SIZE);
    wr64($mm + MM_NVMA, $n);
    wr64($mm + MM_BRK0, rd64($src + MM_BRK0));
    wr64($mm + MM_BRK, rd64($src + MM_BRK));
    $v = rd64($mm + MM_VMAS);
    $i = 0;
    while ($i < $n) {
        ino_map_get(rd64($v + $i * VMA_SIZE + V_INO));
        $i++;
    }
    return $mm;
}

function mm_vma_reserve(int $mm, int $count): bool
{
    $need = page_up(($count + 1) * VMA_SIZE);
    $have = rd64($mm + MM_VBYTES);
    if ($need <= $have) {
        return true;
    }
    if ($need > KWIN_SIZE || !kwin_grow(rd64($mm + MM_VMAS), $have, $need)) {
        return false;
    }
    wr64($mm + MM_VBYTES, $need);
    return true;
}

// ---- the VMA array (current mm) --------------------------------------------

function vma_n(): int
{
    return rd64(Proc::$mm + MM_NVMA);
}

function vma_at(int $i): int
{
    return rd64(Proc::$mm + MM_VMAS) + $i * VMA_SIZE;
}

function vma_start(int $i): int
{
    return rd64(vma_at($i) + V_START);
}

function vma_end(int $i): int
{
    return rd64(vma_at($i) + V_END);
}

// Index of the first VMA whose end is above $va (n if none).
function vma_lower(int $va): int
{
    $lo = 0;
    $hi = vma_n();
    while ($lo < $hi) {
        $mid = ($lo + $hi) >> 1;
        if (vma_end($mid) <= $va) {
            $lo = $mid + 1;
        } else {
            $hi = $mid;
        }
    }
    return $lo;
}

// Index of the VMA containing $va, or -1.
function vma_find(int $va): int
{
    $i = vma_lower($va);
    if ($i < vma_n() && vma_start($i) <= $va) {
        return $i;
    }
    return -1;
}

// Is [start, end) free of mappings?
function vma_range_free(int $start, int $end): bool
{
    $i = vma_lower($start);
    return $i >= vma_n() || vma_start($i) >= $end;
}

// Insert a VMA at index $i (the caller keeps the order). Takes a mapping
// reference on the inode. False when out of memory.
function vma_insert(int $i, int $start, int $end, int $prot, int $flags, int $ino, int $off, int $pfn): bool
{
    $n = vma_n();
    if (!mm_vma_reserve(Proc::$mm, $n + 1)) {
        return false;
    }
    $v = vma_at($i);
    if ($i < $n) {
        kmemmove($v + VMA_SIZE, $v, ($n - $i) * VMA_SIZE);
    }
    wr64($v + V_START, $start);
    wr64($v + V_END, $end);
    wr64($v + V_PROT, $prot);
    wr64($v + V_FLAGS, $flags);
    wr64($v + V_INO, $ino);
    wr64($v + V_OFF, $off);
    wr64($v + V_PFN, $pfn);
    wr64($v + 56, 0);
    wr64(Proc::$mm + MM_NVMA, $n + 1);
    ino_map_get($ino);
    return true;
}

function vma_remove(int $i): void
{
    $n = vma_n();
    $v = vma_at($i);
    ino_map_put(rd64($v + V_INO));
    if ($i < $n - 1) {
        kmemmove($v, $v + VMA_SIZE, ($n - 1 - $i) * VMA_SIZE);
    }
    wr64(Proc::$mm + MM_NVMA, $n - 1);
}

// Make $addr a VMA boundary if it falls inside one.
function vma_split_at(int $addr): bool
{
    $i = vma_find($addr);
    if ($i < 0 || vma_start($i) == $addr) {
        return true;
    }
    $v = vma_at($i);
    $start = rd64($v + V_START);
    $end = rd64($v + V_END);
    $off = rd64($v + V_OFF);
    $pfn = rd64($v + V_PFN);
    if (!vma_insert($i + 1, $addr, $end, rd64($v + V_PROT), rd64($v + V_FLAGS), rd64($v + V_INO), $off + ($addr - $start), $pfn + ($addr - $start))) {
        return false;
    }
    wr64(vma_at($i) + V_END, $addr);
    return true;
}

// ---- page-table ranges -----------------------------------------------------

const PT_UNMAP = 0;
const PT_RDONLY = 1;

// Apply $op to every present PTE in [start, end) of the current space,
// skipping missing tables quickly.
function pt_range(int $start, int $end, int $op): void
{
    $pml4 = Proc::$pml4;
    $va = $start;
    $count = 0;
    while ($va < $end) {
        $t = $pml4;
        $shift = 39;
        $skip = 0;
        while ($shift > 12) {
            $e = rd64(phys_to_virt($t) + (($va >> $shift) & 511) * 8);
            if (($e & PTE_P) == 0) {
                $skip = $shift;
                break;
            }
            $t = $e & PTE_ADDR;
            $shift -= 9;
        }
        if ($skip != 0) {
            $va = (($va >> $skip) + 1) << $skip;
            continue;
        }
        $pt = phys_to_virt($t);
        $i = ($va >> 12) & 511;
        while ($i < 512 && $va < $end) {
            $slot = $pt + $i * 8;
            $e = rd64($slot);
            if (($e & PTE_P) != 0) {
                if ($op == PT_UNMAP) {
                    wr64($slot, 0);
                    if (($e & PTE_NOREF) == 0) {
                        page_put($e & PTE_ADDR);
                    }
                } else {
                    wr64($slot, $e & ~PTE_W);
                }
                $count++;
                if ($count <= 32) {
                    invlpg($va);
                }
            }
            $i++;
            $va += PAGE;
        }
    }
    if ($count > 32) {
        write_cr3($pml4);
    }
    if ($count > 0) {
        smp_tlb_shootdown($pml4);
    }
}

// ---- mapping and unmapping -------------------------------------------------

// Remove every mapping in [start, end) (page aligned).
function mm_unmap(int $start, int $end): bool
{
    if (!vma_split_at($start) || !vma_split_at($end)) {
        return false;
    }
    $i = vma_lower($start);
    while ($i < vma_n() && vma_start($i) < $end) {
        vma_remove($i);
    }
    pt_range($start, $end, PT_UNMAP);
    return true;
}

// Highest free gap of $len bytes below MMAP_TOP, or -ENOMEM.
function mm_find_gap(int $len): int
{
    $hi = MMAP_TOP;
    $i = vma_n() - 1;
    while ($i >= 0 && vma_start($i) >= MMAP_TOP) {
        $i--;
    }
    while (true) {
        $lo = MMAP_MIN;
        if ($i >= 0) {
            $lo = vma_end($i);
        }
        if ($lo > $hi) {
            $lo = $hi;
        }
        if ($hi - $lo >= $len) {
            return $hi - $len;
        }
        if ($i < 0) {
            return -ENOMEM;
        }
        $hi = vma_start($i);
        $i--;
    }
    return -ENOMEM;
}

// Map [start, start+len) (must be free). Returns start or -errno.
function mm_map(int $start, int $len, int $prot, int $flags, int $ino, int $off, int $pfn): int
{
    if (!vma_insert(vma_lower($start), $start, $start + $len, $prot, $flags, $ino, $off, $pfn)) {
        return -ENOMEM;
    }
    return $start;
}

// ---- faults ----------------------------------------------------------------

// Resolve a fault at $va in the current space. False: SIGSEGV/SIGBUS.
function mm_fault(int $va, bool $write): bool
{
    $idx = vma_find($va);
    if ($idx < 0) {
        return false;
    }
    $v = vma_at($idx);
    $prot = rd64($v + V_PROT);
    if ($prot == 0 || ($write && ($prot & PROT_WRITE) == 0)) {
        return false;
    }
    $page = page_down($va);
    $pte = vmm_pte(Proc::$pml4, $page, true);
    if ($pte == 0) {
        return false;
    }
    $e = rd64($pte);
    $wbit = 0;
    if (($prot & PROT_WRITE) != 0) {
        $wbit = PTE_W;
    }
    if (($e & PTE_P) != 0) {
        if (!$write || ($e & PTE_W) != 0) {
            return true;
        }
        $phys = $e & PTE_ADDR;
        if (($e & (PTE_SHARED | PTE_NOREF)) != 0 || page_ref($phys) == 1) {
            wr64($pte, $e | PTE_W);
            invlpg($page);
            return true;
        }
        $n = pmm_alloc();
        if ($n == 0) {
            return false;
        }
        kmemcpy(phys_to_virt($n), phys_to_virt($phys), PAGE);
        wr64($pte, $n | PTE_P | PTE_U | PTE_W);
        invlpg($page);
        smp_tlb_shootdown(Proc::$pml4);   // other threads still see the old page
        page_put($phys);
        return true;
    }
    $flags = rd64($v + V_FLAGS);
    $delta = $page - rd64($v + V_START);
    if (($flags & VM_PFN) != 0) {
        wr64($pte, (rd64($v + V_PFN) + $delta) | PTE_P | PTE_U | $wbit | PTE_NOREF | PTE_SHARED);
        return true;
    }
    $ino = rd64($v + V_INO);
    if ($ino >= 0) {
        $off = rd64($v + V_OFF) + $delta;
        $phys = -1;
        if (ino_cap($ino) > 0 && $off < page_up(ino_size($ino))) {
            $phys = kwin_phys(ino_data($ino) + $off);
        }
        if ($phys >= 0) {
            if (($flags & VM_SHARED) != 0) {
                page_get($phys);
                wr64($pte, $phys | PTE_P | PTE_U | $wbit | PTE_SHARED);
                return true;
            }
            if (!$write) {
                page_get($phys);
                wr64($pte, $phys | PTE_P | PTE_U);
                return true;
            }
            $n = pmm_alloc();
            if ($n == 0) {
                return false;
            }
            kmemcpy(phys_to_virt($n), phys_to_virt($phys), PAGE);
            wr64($pte, $n | PTE_P | PTE_U | $wbit);
            return true;
        }
        if (($flags & VM_SHARED) != 0) {
            return false; // past the end of the file: SIGBUS on Linux
        }
    }
    $n = pmm_alloc();
    if ($n == 0) {
        return false;
    }
    wr64($pte, $n | PTE_P | PTE_U | $wbit);
    return true;
}

// The kernel is about to touch $va on the user's behalf: fault it in,
// writable if the mapping allows.
function mm_fault_user(int $va): bool
{
    $i = vma_find($va);
    if ($i < 0) {
        return false;
    }
    return mm_fault($va, (rd64(vma_at($i) + V_PROT) & PROT_WRITE) != 0);
}

// Kernel address (through the HHDM) of a private, exclusively owned copy
// of the page at $va, whatever its protection. 0 on failure. Used by the
// ELF loader to clear the tail of a segment's last file page.
function mm_private_page(int $va): int
{
    if (!mm_fault($va, false)) {
        return 0;
    }
    $pte = vmm_pte(Proc::$pml4, page_down($va), false);
    $e = rd64($pte);
    $phys = $e & PTE_ADDR;
    if (page_ref($phys) > 1 && ($e & (PTE_SHARED | PTE_NOREF)) == 0) {
        $n = pmm_alloc();
        if ($n == 0) {
            return 0;
        }
        kmemcpy(phys_to_virt($n), phys_to_virt($phys), PAGE);
        wr64($pte, $n | ($e & 0xFFF));
        invlpg(page_down($va));
        smp_tlb_shootdown(Proc::$pml4);
        page_put($phys);
        $phys = $n;
    }
    return phys_to_virt($phys);
}

// ---- syscalls ----------------------------------------------------------------

const MREMAP_MAYMOVE = 1;
const MREMAP_FIXED = 2;
const MREMAP_DONTUNMAP = 4;
const MAP_GROWSDOWN = 0x100;
const MAP_NORESERVE = 0x4000;
const MAP_POPULATE = 0x8000;
const MAP_STACK = 0x20000;

function prot_ok(int $prot): bool
{
    return ($prot & ~(PROT_READ | PROT_WRITE | PROT_EXEC | 0x01000000 | 0x02000000)) == 0;
}

function sys_mmap(int $addr, int $len, int $prot, int $flags, int $fd, int $off): int
{
    if ($len <= 0 || ($off & 0xFFF) != 0 || $off < 0 || !prot_ok($prot)) {
        return -EINVAL;
    }
    $prot = $prot & 7;
    $type = $flags & 3;
    if ($type != MAP_PRIVATE && $type != MAP_SHARED && $type != 3) {
        return -EINVAL;
    }
    $shared = $type != MAP_PRIVATE;
    $len = page_up($len);
    if ($len <= 0 || $len > MMAP_TOP) {
        return -ENOMEM;
    }
    $ino = -1;
    $pfn = 0;
    $vflags = 0;
    if ($shared) {
        $vflags = VM_SHARED;
    }
    if (($flags & MAP_ANONYMOUS) == 0) {
        $of = fd_file($fd);
        if ($of == 0) {
            return -EBADF;
        }
        $acc = rd64($of + OF_FLAGS) & O_ACCMODE;
        if ($acc == O_WRONLY) {
            return -EACCES;
        }
        if ($shared && ($prot & PROT_WRITE) != 0 && $acc != O_RDWR) {
            return -EACCES;
        }
        $ino = rd64($of + OF_INO);
        $special = dev_mmap($of, $ino, $off, $len);
        if ($special == DEVMAP_NONE) {
            if (ino_is($ino, S_IFREG) && proc_kind($ino) == 0) {
                $r = ramw_own($ino);
                if ($r < 0) {
                    return $r;
                }
            } else if (ino_dev($ino) == DEV_ZERO) {
                $ino = -1;
            } else {
                return -ENODEV;
            }
        } else if ($special == DEVMAP_INO) {
            // The device handed out a backing inode (DRM buffer).
            $ino = Dev::$map_ino;
            $off = Dev::$map_off;
            $vflags = VM_SHARED;
        } else if ($special < 0) {
            return $special;
        } else {
            // Device memory (frame buffer) at phys $special.
            $pfn = $special;
            $ino = -1;
            $vflags = VM_SHARED | VM_PFN;
        }
    }
    if ($ino < 0 && $shared && ($vflags & VM_PFN) == 0) {
        // Shared anonymous memory survives fork as shared: back it with an
        // unlinked file.
        $ino = ramw_create_anon(0x180);
        if ($ino < 0) {
            return -ENOMEM;
        }
        $r = ramw_truncate($ino, $len);
        if ($r < 0) {
            ramw_last_close($ino);
            return $r;
        }
        $off = 0;
    }
    $fixed = ($flags & (MAP_FIXED | MAP_FIXED_NOREPLACE)) != 0;
    $va = 0;
    if ($fixed) {
        if (($addr & 0xFFF) != 0 || $addr < MMAP_MIN || $addr + $len > USER_TOP) {
            return -EINVAL;
        }
        $va = $addr;
        if (($flags & MAP_FIXED_NOREPLACE) != 0 && !vma_range_free($va, $va + $len)) {
            return -EEXIST;
        }
        if (!mm_unmap($va, $va + $len)) {
            return -ENOMEM;
        }
    } else if ($addr != 0 && ($addr & 0xFFF) == 0 && $addr >= MMAP_MIN && $addr + $len <= MMAP_TOP && vma_range_free($addr, $addr + $len)) {
        $va = $addr;
    } else {
        $va = mm_find_gap($len);
        if ($va < 0) {
            return $va;
        }
    }
    if (($flags & MAP_GROWSDOWN) != 0) {
        $vflags = $vflags | VM_STACK;
    }
    $r = mm_map($va, $len, $prot, $vflags, $ino, $off, $pfn);
    if ($r < 0 && $ino >= 0) {
        ramw_last_close($ino);   // frees fresh anonymous shared memory
    }
    if ($r >= 0 && ($flags & MAP_POPULATE) != 0) {
        $p = $va;
        while ($p < $va + $len) {
            mm_fault($p, ($prot & PROT_WRITE) != 0);
            $p += PAGE;
        }
    }
    return $r;
}

function sys_munmap(int $addr, int $len): int
{
    if (($addr & 0xFFF) != 0 || $len <= 0 || $addr < 0 || $addr + $len > USER_TOP) {
        return -EINVAL;
    }
    if (!mm_unmap($addr, page_up($addr + $len))) {
        return -ENOMEM;
    }
    return 0;
}

function sys_mprotect(int $addr, int $len, int $prot): int
{
    if (($addr & 0xFFF) != 0 || $len < 0 || !prot_ok($prot)) {
        return -EINVAL;
    }
    $prot = $prot & 7;
    $end = page_up($addr + $len);
    if ($end <= $addr) {
        return 0;
    }
    // Every page of the range must be mapped.
    $p = $addr;
    $i = vma_lower($addr);
    while ($p < $end) {
        if ($i >= vma_n() || vma_start($i) > $p) {
            return -ENOMEM;
        }
        if (($prot & PROT_WRITE) != 0 && (rd64(vma_at($i) + V_FLAGS) & VM_VDSO) != 0) {
            return -EACCES;   // shared by every process
        }
        $p = vma_end($i);
        $i++;
    }
    if (!vma_split_at($addr) || !vma_split_at($end)) {
        return -ENOMEM;
    }
    $i = vma_lower($addr);
    while ($i < vma_n() && vma_start($i) < $end) {
        wr64(vma_at($i) + V_PROT, $prot);
        $i++;
    }
    if ($prot == 0) {
        // No access: drop the pages (they come back from the file, or as
        // zeros). Glibc only does this to guard pages and released heap.
        pt_range($addr, $end, PT_UNMAP);
    } else if (($prot & PROT_WRITE) == 0) {
        pt_range($addr, $end, PT_RDONLY);
    }
    return 0;
}

function sys_mremap(int $old, int $olen, int $nlen, int $flags, int $naddr): int
{
    if (($old & 0xFFF) != 0 || ($flags & ~(MREMAP_MAYMOVE | MREMAP_FIXED | MREMAP_DONTUNMAP)) != 0) {
        return -EINVAL;
    }
    if (($flags & MREMAP_FIXED) != 0 && ($flags & MREMAP_MAYMOVE) == 0) {
        return -EINVAL;
    }
    $olen = page_up($olen);
    $nlen = page_up($nlen);
    if ($nlen == 0 || $olen == 0) {
        return -EINVAL;
    }
    $i = vma_find($old);
    if ($i < 0 || vma_end($i) < $old + $olen) {
        return -EFAULT;
    }
    if (($flags & MREMAP_FIXED) == 0) {
        if ($nlen <= $olen) {
            if ($nlen < $olen && !mm_unmap($old + $nlen, $old + $olen)) {
                return -ENOMEM;
            }
            return $old;
        }
        // Grow in place when the VMA ends here and the gap above is free.
        if (vma_end($i) == $old + $olen && $old + $nlen <= MMAP_TOP && vma_range_free($old + $olen, $old + $nlen)) {
            wr64(vma_at($i) + V_END, $old + $nlen);
            return $old;
        }
        if (($flags & MREMAP_MAYMOVE) == 0) {
            return -ENOMEM;
        }
    }
    $dst = $naddr;
    if (($flags & MREMAP_FIXED) != 0) {
        if (($dst & 0xFFF) != 0 || $dst < MMAP_MIN || $dst + $nlen > USER_TOP) {
            return -EINVAL;
        }
        if ($dst < $old + $olen && $old < $dst + $nlen) {
            return -EINVAL;
        }
        if (!mm_unmap($dst, $dst + $nlen)) {
            return -ENOMEM;
        }
    } else {
        $dst = mm_find_gap($nlen);
        if ($dst < 0) {
            return $dst;
        }
    }
    // Isolate the old range as its own VMA, clone it at the new place and
    // move the page-table entries across.
    if (!vma_split_at($old) || !vma_split_at($old + $olen)) {
        return -ENOMEM;
    }
    $i = vma_find($old);
    $v = vma_at($i);
    $prot = rd64($v + V_PROT);
    $vf = rd64($v + V_FLAGS);
    $ino = rd64($v + V_INO);
    $off = rd64($v + V_OFF);
    $pfn = rd64($v + V_PFN);
    if (mm_map($dst, $nlen, $prot, $vf, $ino, $off, $pfn) < 0) {
        return -ENOMEM;
    }
    $mv = $olen;
    if ($nlen < $mv) {
        $mv = $nlen;
    }
    $k = 0;
    while ($k < $mv) {
        $s = vmm_pte(Proc::$pml4, $old + $k, false);
        if ($s != 0) {
            $e = rd64($s);
            if (($e & PTE_P) != 0) {
                $d = vmm_pte(Proc::$pml4, $dst + $k, true);
                if ($d == 0) {
                    smp_tlb_shootdown(Proc::$pml4);
                    return -ENOMEM;
                }
                wr64($d, $e);
                wr64($s, 0);
                invlpg($old + $k);
            }
        }
        $k += PAGE;
    }
    smp_tlb_shootdown(Proc::$pml4);
    if (($flags & MREMAP_DONTUNMAP) == 0) {
        mm_unmap($old, $old + $olen);
    }
    return $dst;
}

const MADV_DONTNEED = 4;
const MADV_FREE = 8;
const MADV_REMOVE = 9;

function sys_madvise(int $addr, int $len, int $advice): int
{
    if (($addr & 0xFFF) != 0 || $len < 0) {
        return -EINVAL;
    }
    if ($advice == MADV_DONTNEED || $advice == MADV_FREE) {
        // Private pages read back as zeros (or the file); shared ones are
        // only unmapped.
        pt_range($addr, page_up($addr + $len), PT_UNMAP);
    }
    return 0;
}

// mincore: one byte per page, bit 0 = resident. Anonymous pages are
// resident once faulted in; file pages always are (ramfs is the page cache).
function sys_mincore(int $addr, int $len, int $vec): int
{
    if (($addr & 0xFFF) != 0) {
        return -EINVAL;
    }
    if ($len < 0 || $addr + $len > USER_TOP) {
        return -ENOMEM;
    }
    $n = page_up($len) >> 12;
    if (!user_ok($vec, $n)) {
        return -EFAULT;
    }
    $k = 0;
    while ($k < $n) {
        $va = $addr + ($k << 12);
        $i = vma_find($va);
        if ($i < 0) {
            return -ENOMEM;
        }
        $v = vma_at($i);
        $r = rd64($v + V_INO) >= 0 ? 1 : 0;
        if ($r == 0) {
            $pte = vmm_pte(Proc::$pml4, $va, false);
            if ($pte != 0 && (rd64($pte) & PTE_P) != 0) {
                $r = 1;
            }
        }
        wr8($vec + $k, $r);
        $k++;
    }
    return 0;
}

// The heap: one VM_HEAP mapping from the brk start up to the break.
function sys_brk(int $addr): int
{
    $mm = Proc::$mm;
    $brk = rd64($mm + MM_BRK);
    $base = rd64($mm + MM_BRK0);
    if ($addr < $base || $addr >= MMAP_TOP - 0x10000000) {
        return $brk;
    }
    $old_top = page_up($brk);
    $new_top = page_up($addr);
    if ($new_top > $old_top) {
        if (!vma_range_free($old_top, $new_top)) {
            return $brk;
        }
        $i = vma_find($old_top - 1);
        if ($old_top > $base && $i >= 0 && (rd64(vma_at($i) + V_FLAGS) & VM_HEAP) != 0 && vma_end($i) == $old_top) {
            wr64(vma_at($i) + V_END, $new_top);
        } else if (mm_map($old_top, $new_top - $old_top, PROT_READ | PROT_WRITE, VM_HEAP, -1, 0, 0) < 0) {
            return $brk;
        }
    } else if ($new_top < $old_top) {
        mm_unmap($new_top, $old_top);
    }
    wr64($mm + MM_BRK, $addr);
    return $addr;
}

// Resident user pages of an mm (for /proc).
function mm_rss(int $mm): int
{
    return vmm_count_user(rd64($mm + MM_PML4));
}
