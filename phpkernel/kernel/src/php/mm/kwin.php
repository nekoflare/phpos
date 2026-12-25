<?php
// Kernel windows: virtually contiguous kernel memory backed by individual
// page frames, so it can grow without moving and its pages can be mapped
// into user space (MAP_SHARED files, memfd, DRM buffers).
//
// KWIN_SLOTS PML4 slots of the kernel half are reserved at boot, before the
// first address space is created, so every address space shares their
// page tables. They are cut into fixed 256 MiB windows; window k starts at
// KWIN_BASE + k * KWIN_SIZE. Each mapped page holds one reference (see
// page_get/page_put), so a user mapping can outlive the window.

const KWIN_SLOT0 = 320;                    // PML4 index of the first slot
const KWIN_SLOTS = 4;
const KWIN_SIZE = 0x10000000;              // 256 MiB
const KWIN_COUNT = 8192;                   // 4 * 512 GiB / 256 MiB

final class Kwin
{
    public static int $base = 0;
    public static int $free = 0;           // stack of free window indices (u32)
    public static int $nfree = 0;
}

function kwin_init(): void
{
    $pml4 = phys_to_virt(Vmm::$kernel_pml4);
    $i = 0;
    while ($i < KWIN_SLOTS) {
        $slot = $pml4 + (KWIN_SLOT0 + $i) * 8;
        if ((rd64($slot) & PTE_P) != 0) {
            kpanic("kwin: PML4 slot already in use");
        }
        $t = pmm_alloc();
        wr64($slot, $t | PTE_P | PTE_W);
        $i++;
    }
    // Sign-extended canonical address of slot KWIN_SLOT0.
    Kwin::$base = -0x600000000000;   // 0xFFFFA00000000000: PML4 slot 320
    Kwin::$free = kpage_alloc(intdiv(KWIN_COUNT * 4, PAGE));
    $k = 0;
    while ($k < KWIN_COUNT) {
        wr32(Kwin::$free + $k * 4, KWIN_COUNT - 1 - $k);
        $k++;
    }
    Kwin::$nfree = KWIN_COUNT;
}

// A new empty window (no pages mapped), or 0.
function kwin_alloc(): int
{
    if (Kwin::$nfree == 0) {
        return 0;
    }
    Kwin::$nfree = Kwin::$nfree - 1;
    $k = rd32(Kwin::$free + Kwin::$nfree * 4);
    return Kwin::$base + $k * KWIN_SIZE;
}

// PTE slot for a window address (creating tables), or 0.
function kwin_pte(int $va, bool $create): int
{
    $table = Vmm::$kernel_pml4;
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
            wr64($slot, $n | PTE_P | PTE_W);
            $table = $n;
        } else {
            $table = $e & PTE_ADDR;
        }
        $shift -= 9;
    }
    return phys_to_virt($table) + (($va >> 12) & 511) * 8;
}

// Phys of the page at window address $va, or -1.
function kwin_phys(int $va): int
{
    $pte = kwin_pte($va, false);
    if ($pte == 0) {
        return -1;
    }
    $e = rd64($pte);
    if (($e & PTE_P) == 0) {
        return -1;
    }
    return $e & PTE_ADDR;
}

// Make [win, win+bytes) backed (zeroed new pages). False when out of memory
// (pages mapped so far stay).
function kwin_grow(int $win, int $from, int $to): bool
{
    $va = $win + page_up($from);
    $end = $win + page_up($to);
    while ($va < $end) {
        $pte = kwin_pte($va, true);
        if ($pte == 0) {
            return false;
        }
        if ((rd64($pte) & PTE_P) == 0) {
            $p = pmm_alloc();
            if ($p == 0) {
                return false;
            }
            wr64($pte, $p | PTE_P | PTE_W);
        }
        $va += PAGE;
    }
    return true;
}

// Drop the pages of [win+from, win+to) (page aligned up).
function kwin_shrink(int $win, int $from, int $to): void
{
    $va = $win + page_up($from);
    $end = $win + page_up($to);
    $gone = false;
    while ($va < $end) {
        $pte = kwin_pte($va, false);
        if ($pte != 0) {
            $e = rd64($pte);
            if (($e & PTE_P) != 0) {
                wr64($pte, 0);
                invlpg($va);
                page_put($e & PTE_ADDR);
                $gone = true;
            }
        }
        $va += PAGE;
    }
    if ($gone) {
        smp_kgen_bump();   // other CPUs flush before their next kernel entry
    }
}

function kwin_free(int $win, int $bytes): void
{
    kwin_shrink($win, 0, $bytes);
    $k = intdiv($win - Kwin::$base, KWIN_SIZE);
    if ($k < 0 || $k >= KWIN_COUNT || $win != Kwin::$base + $k * KWIN_SIZE) {
        kpanic("kwin_free: not a window");
    }
    wr32(Kwin::$free + Kwin::$nfree * 4, $k);
    Kwin::$nfree = Kwin::$nfree + 1;
}
