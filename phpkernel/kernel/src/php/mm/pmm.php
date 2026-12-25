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
    public static int $ref = 0;       // u32 refcount per page frame
    public static int $maxpfn = 0;
    public static int $skip_region = -1;  // region whose start holds the refcounts
    public static int $skip_next = 0;
}

// Reference counts: a page from pmm_alloc starts at 1. Pages shared
// between address spaces (copy-on-write, shared file pages) are counted
// by every mapping; page_put frees on the last reference.
function page_ref(int $p): int
{
    $pfn = $p >> 12;
    if ($pfn >= Pmm::$maxpfn) {
        return 1;
    }
    return rd32(Pmm::$ref + $pfn * 4);
}

function page_get(int $p): void
{
    $pfn = $p >> 12;
    if ($pfn < Pmm::$maxpfn) {
        wr32(Pmm::$ref + $pfn * 4, rd32(Pmm::$ref + $pfn * 4) + 1);
    }
}

function page_put(int $p): void
{
    $pfn = $p >> 12;
    if ($pfn >= Pmm::$maxpfn) {
        return;
    }
    $a = Pmm::$ref + $pfn * 4;
    $n = rd32($a);
    if ($n <= 1) {
        pmm_free($p);
        return;
    }
    wr32($a, $n - 1);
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
    // Refcount table, carved from the largest usable region.
    $max = 0;
    $big = -1;
    $i = 0;
    while ($i < $n) {
        if (boot_memmap_type($i) == LIMINE_MEMMAP_USABLE) {
            $e = boot_memmap_base($i) + boot_memmap_len($i);
            if ($e > $max) {
                $max = $e;
            }
            if ($big < 0 || boot_memmap_len($i) > boot_memmap_len($big)) {
                $big = $i;
            }
        }
        $i++;
    }
    Pmm::$maxpfn = $max >> 12;
    $bytes = page_up(Pmm::$maxpfn * 4);
    pmm_next_region();
    while (Pmm::$region < $n && Pmm::$region != $big) {
        pmm_next_region();
    }
    if (Pmm::$end - Pmm::$next < $bytes) {
        kpanic("pmm: no room for the page refcount table");
    }
    Pmm::$ref = phys_to_virt(Pmm::$next);
    kmemset(Pmm::$ref, 0, $bytes);
    Pmm::$next = Pmm::$next + $bytes;
    // Restart bumping from the first region, stepping over the table.
    Pmm::$skip_region = Pmm::$region;
    Pmm::$skip_next = Pmm::$next;
    Pmm::$region = -1;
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
            if ($i == Pmm::$skip_region) {
                $base = Pmm::$skip_next;
            }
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
    if (($p >> 12) < Pmm::$maxpfn) {
        wr32(Pmm::$ref + ($p >> 12) * 4, 1);
    }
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
    $k = 0;
    while ($k < $n) {
        wr32(Pmm::$ref + (($p >> 12) + $k) * 4, 1);
        $k++;
    }
    return $p;
}

function pmm_free(int $p): void
{
    if ($p == 0) {
        return;
    }
    if (($p >> 12) < Pmm::$maxpfn) {
        wr32(Pmm::$ref + ($p >> 12) * 4, 0);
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
