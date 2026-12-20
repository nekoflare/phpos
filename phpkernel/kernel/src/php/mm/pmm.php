<?php
// Physical page allocator. Usable RAM from the Limine memory map is handed
// out by a bump pointer, region by region; freed pages go on a free list
// threaded through the pages themselves (via the HHDM). All pages returned
// are zeroed. Physical address 0 means "out of memory".

const PAGE = 4096;
const LIMINE_MEMMAP_USABLE = 0;

final class Pmm
{
    public static int $hhdm = 0;
    public static int $region = -1;   // memmap index being bumped
    public static int $next = 0;      // next unallocated phys in region
    public static int $end = 0;       // end of region
    public static int $free = 0;      // free-list head (phys)
    public static int $total = 0;     // pages
    public static int $used = 0;      // pages
}

function phys_to_virt(int $p): int
{
    return Pmm::$hhdm + $p;
}

function pmm_init(): void
{
    Pmm::$hhdm = boot_hhdm();
    $n = boot_memmap_count();
    $i = 0;
    $total = 0;
    while ($i < $n) {
        if (boot_memmap_type($i) == LIMINE_MEMMAP_USABLE) {
            $total += intdiv(boot_memmap_len($i), PAGE);
        }
        $i++;
    }
    Pmm::$total = $total;
    pmm_next_region();
}

// Advance the bump pointer to the next usable region (skipping the first
// MiB, which firmware and real-mode tables like to live in).
function pmm_next_region(): bool
{
    $n = boot_memmap_count();
    $i = Pmm::$region + 1;
    while ($i < $n) {
        if (boot_memmap_type($i) == LIMINE_MEMMAP_USABLE) {
            $base = boot_memmap_base($i);
            $end = $base + boot_memmap_len($i);
            if ($base < 0x100000) {
                $base = 0x100000;
            }
            $base = ($base + PAGE - 1) & ~(PAGE - 1);
            $end = $end & ~(PAGE - 1);
            if ($base < $end) {
                Pmm::$region = $i;
                Pmm::$next = $base;
                Pmm::$end = $end;
                return true;
            }
        }
        $i++;
    }
    Pmm::$region = $n;
    Pmm::$next = 0;
    Pmm::$end = 0;
    return false;
}

function pmm_alloc(): int
{
    $p = Pmm::$free;
    if ($p != 0) {
        Pmm::$free = rd64(phys_to_virt($p));
    } else {
        while (Pmm::$next >= Pmm::$end) {
            if (!pmm_next_region()) {
                return 0;
            }
        }
        $p = Pmm::$next;
        Pmm::$next = $p + PAGE;
    }
    kmemset(phys_to_virt($p), 0, PAGE);
    Pmm::$used = Pmm::$used + 1;
    return $p;
}

// $n physically contiguous zeroed pages, from the bump region only.
function pmm_alloc_run(int $n): int
{
    while (Pmm::$next + $n * PAGE > Pmm::$end) {
        if (!pmm_next_region()) {
            return 0;
        }
    }
    $p = Pmm::$next;
    Pmm::$next = $p + $n * PAGE;
    kmemset(phys_to_virt($p), 0, $n * PAGE);
    Pmm::$used = Pmm::$used + $n;
    return $p;
}

function pmm_free(int $p): void
{
    if ($p == 0) {
        return;
    }
    wr64(phys_to_virt($p), Pmm::$free);
    Pmm::$free = $p;
    Pmm::$used = Pmm::$used - 1;
}

// Zeroed kernel memory, addressed through the HHDM. 0 on failure.
function kpage_alloc(int $n): int
{
    $p = pmm_alloc_run($n);
    if ($p == 0) {
        return 0;
    }
    return phys_to_virt($p);
}
