<?php
// 4-level x86-64 page tables. The kernel half (PML4 slots 256-511: HHDM
// and the kernel image, as set up by Limine) is shared by copying those
// slots into every new address space; the kernel never adds new top-level
// kernel mappings, so the copies never go stale.
//
// User pages are always mapped present+writable+user. NX is not used yet:
// bit 63 does not fit in an aphp int (see lib/extern.php).

const PTE_P = 0x1;
const PTE_W = 0x2;
const PTE_U = 0x4;
const PTE_PS = 0x80;
const PTE_ADDR = 0x000FFFFFFFFFF000;
const USER_TOP = 0x800000000000;

final class Vmm
{
    public static int $kernel_pml4 = 0;
}

function vmm_init(): void
{
    Vmm::$kernel_pml4 = read_cr3() & PTE_ADDR;
}

// New address space with the kernel half mapped. Returns PML4 phys or 0.
function vmm_new(): int
{
    $p = pmm_alloc();
    if ($p == 0) {
        return 0;
    }
    kmemcpy(phys_to_virt($p) + 2048, phys_to_virt(Vmm::$kernel_pml4) + 2048, 2048);
    return $p;
}

// Virtual address of the PTE for $va, or 0 if a table is missing and
// $create is false (or allocation failed).
function vmm_pte(int $pml4, int $va, bool $create): int
{
    $table = $pml4;
    $shift = 39;
    while ($shift > 12) {
        $slot = phys_to_virt($table) + (($va >> $shift) & 511) * 8;
        $e = rd64($slot);
        if (($e & PTE_P) == 0) {
            if (!$create) {
                return 0;
            }
            $n = pmm_alloc();
            if ($n == 0) {
                return 0;
            }
            wr64($slot, $n | PTE_P | PTE_W | PTE_U);
            $table = $n;
        } else {
            if (($e & PTE_PS) != 0) {
                return 0; // huge page: never in user space
            }
            $table = $e & PTE_ADDR;
        }
        $shift -= 9;
    }
    return phys_to_virt($table) + (($va >> 12) & 511) * 8;
}

function vmm_map(int $pml4, int $va, int $phys, int $flags): bool
{
    $pte = vmm_pte($pml4, $va, true);
    if ($pte == 0) {
        return false;
    }
    wr64($pte, ($phys & PTE_ADDR) | $flags | PTE_P);
    return true;
}

// Physical address backing $va, or -1.
function vmm_translate(int $pml4, int $va): int
{
    $pte = vmm_pte($pml4, $va, false);
    if ($pte == 0) {
        return -1;
    }
    $e = rd64($pte);
    if (($e & PTE_P) == 0) {
        return -1;
    }
    return ($e & PTE_ADDR) | ($va & 0xFFF);
}

function vmm_is_mapped(int $pml4, int $va): bool
{
    return vmm_translate($pml4, $va) >= 0;
}

// Unmap one page and free its frame.
function vmm_unmap(int $pml4, int $va): void
{
    $pte = vmm_pte($pml4, $va, false);
    if ($pte == 0) {
        return;
    }
    $e = rd64($pte);
    if (($e & PTE_P) == 0) {
        return;
    }
    wr64($pte, 0);
    invlpg($va);
    pmm_free($e & PTE_ADDR);
}

// Back [start, end) with fresh zeroed user pages, leaving pages that are
// already mapped alone. Page-aligned bounds.
function vmm_alloc_range(int $pml4, int $start, int $end): bool
{
    $va = $start;
    while ($va < $end) {
        if (!vmm_is_mapped($pml4, $va)) {
            $p = pmm_alloc();
            if ($p == 0) {
                return false;
            }
            if (!vmm_map($pml4, $va, $p, PTE_W | PTE_U)) {
                pmm_free($p);
                return false;
            }
        }
        $va += PAGE;
    }
    return true;
}

function vmm_free_range(int $pml4, int $start, int $end): void
{
    $va = $start;
    while ($va < $end) {
        vmm_unmap($pml4, $va);
        $va += PAGE;
    }
}

function page_up(int $v): int
{
    return ($v + PAGE - 1) & ~(PAGE - 1);
}

function page_down(int $v): int
{
    return $v & ~(PAGE - 1);
}

// Can the kernel access [addr, addr+len) in the current user space?
function user_ok(int $addr, int $len): bool
{
    if ($addr < 0 || $len < 0 || $addr + $len > USER_TOP || $addr + $len < $addr) {
        return false;
    }
    if ($len == 0) {
        return true;
    }
    $va = page_down($addr);
    $end = $addr + $len;
    while ($va < $end) {
        if (!vmm_is_mapped(Proc::$pml4, $va)) {
            if (!fault_in(Proc::$pml4, $va)) {
                return false;
            }
        }
        $va += PAGE;
    }
    return true;
}

// ---- whole address spaces (fork, exec, exit) ------------------------------

// Deep copy of one user page-table level: $level 3 = PDPT, 2 = PD, 1 = PT.
// Leaf pages are copied eagerly (no copy-on-write yet). Returns the new
// table's phys, or 0 when out of memory.
function vmm_copy_table(int $src, int $level): int
{
    $dst = pmm_alloc();
    if ($dst == 0) {
        return 0;
    }
    $s = phys_to_virt($src);
    $d = phys_to_virt($dst);
    $i = 0;
    while ($i < 512) {
        $e = rd64($s + $i * 8);
        if (($e & PTE_P) != 0) {
            $n = 0;
            if ($level == 1) {
                $n = pmm_alloc();
                if ($n != 0) {
                    kmemcpy(phys_to_virt($n), phys_to_virt($e & PTE_ADDR), PAGE);
                }
            } else {
                $n = vmm_copy_table($e & PTE_ADDR, $level - 1);
            }
            if ($n == 0) {
                vmm_free_table($dst, $level);
                return 0;
            }
            wr64($d + $i * 8, $n | ($e & 0xFFF));
        }
        $i++;
    }
    return $dst;
}

// Free a table level and everything below it (including leaf pages).
function vmm_free_table(int $t, int $level): void
{
    $v = phys_to_virt($t);
    $i = 0;
    while ($i < 512) {
        $e = rd64($v + $i * 8);
        if (($e & PTE_P) != 0) {
            if ($level == 1) {
                pmm_free($e & PTE_ADDR);
            } else {
                vmm_free_table($e & PTE_ADDR, $level - 1);
            }
        }
        $i++;
    }
    pmm_free($t);
}

// fork: a new address space holding a copy of every user page of $src.
function vmm_clone(int $src): int
{
    $dst = vmm_new();
    if ($dst == 0) {
        return 0;
    }
    $s = phys_to_virt($src);
    $d = phys_to_virt($dst);
    $i = 0;
    while ($i < 256) {
        $e = rd64($s + $i * 8);
        if (($e & PTE_P) != 0) {
            $n = vmm_copy_table($e & PTE_ADDR, 3);
            if ($n == 0) {
                vmm_destroy($dst);
                return 0;
            }
            wr64($d + $i * 8, $n | ($e & 0xFFF));
        }
        $i++;
    }
    return $dst;
}

// Free every user page and table; the PML4 page itself stays (it may still
// be loaded in CR3). Call vmm_destroy to drop it too.
function vmm_clear_user(int $pml4): void
{
    $v = phys_to_virt($pml4);
    $i = 0;
    while ($i < 256) {
        $e = rd64($v + $i * 8);
        if (($e & PTE_P) != 0) {
            vmm_free_table($e & PTE_ADDR, 3);
            wr64($v + $i * 8, 0);
        }
        $i++;
    }
}

function vmm_destroy(int $pml4): void
{
    vmm_clear_user($pml4);
    pmm_free($pml4);
}

// Present 4 KiB pages below the kernel half (resident user memory).
function vmm_count_table(int $t, int $level): int
{
    $v = phys_to_virt($t);
    $n = 0;
    $i = 0;
    while ($i < 512) {
        $e = rd64($v + $i * 8);
        if (($e & PTE_P) != 0) {
            if ($level == 1) {
                $n++;
            } else {
                $n += vmm_count_table($e & PTE_ADDR, $level - 1);
            }
        }
        $i++;
    }
    return $n;
}

function vmm_count_user(int $pml4): int
{
    $v = phys_to_virt($pml4);
    $n = 0;
    $i = 0;
    while ($i < 256) {
        $e = rd64($v + $i * 8);
        if (($e & PTE_P) != 0) {
            $n += vmm_count_table($e & PTE_ADDR, 3);
        }
        $i++;
    }
    return $n;
}
