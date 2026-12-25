<?php
// The vDSO (src/vdso/vdso.c): time and getcpu without a syscall.
//
// One physically contiguous run of pages, shared by every process: page 0
// is the vvar page (clock parameters, read-only to userspace), then the
// vDSO image. exec maps both just below the mmap area and passes the image
// address as AT_SYSINFO_EHDR. The clock parameters never change after
// boot (there is no settimeofday), so no seqcount is needed.

const AT_SYSINFO_EHDR = 33;
const VM_VDSO = 16;        // with VM_PFN: never made writable

// vvar layout; must match struct vvar in vdso.c.
const VV_TSC0 = 0;
const VV_HZ = 8;
const VV_KHZ = 16;
const VV_EPOCH0 = 24;
const VV_NCPU = 32;

final class Vdso
{
    public static int $phys = 0;     // vvar page; the image follows
    public static int $pages = 0;    // image pages
}

// After the clock, the RTC and smp_init.
function vdso_init(): void
{
    $n = vdso_image_size();
    $pages = intdiv(page_up($n), PAGE);
    $v = kpage_alloc(1 + $pages);
    if ($v == 0) {
        klog("vdso: out of memory, programs will use syscalls\n");
        return;
    }
    kmemset($v, 0, (1 + $pages) * PAGE);
    wr64($v + VV_TSC0, Clock::$tsc0);
    wr64($v + VV_HZ, Clock::$hz);
    wr64($v + VV_KHZ, Clock::$khz);
    wr64($v + VV_EPOCH0, Clock::$epoch0);
    wr64($v + VV_NCPU, Smp::$n);
    kmemcpy($v + PAGE, vdso_image(), $n);
    Vdso::$phys = $v - Pmm::$hhdm;
    Vdso::$pages = $pages;
}

// Map the vvar page and the image into the current (new) address space.
// Returns the image address for AT_SYSINFO_EHDR, or 0 to go without.
function vdso_map(): int
{
    if (Vdso::$phys == 0) {
        return 0;
    }
    $len = (1 + Vdso::$pages) * PAGE;
    $a = mm_find_gap($len);
    if ($a < 0) {
        return 0;
    }
    if (mm_map($a, PAGE, PROT_READ, VM_PFN | VM_VDSO, -1, 0, Vdso::$phys) < 0) {
        return 0;
    }
    if (mm_map($a + PAGE, $len - PAGE, PROT_READ | PROT_EXEC, VM_PFN | VM_VDSO, -1, 0, Vdso::$phys + PAGE) < 0) {
        mm_unmap($a, $a + PAGE);
        return 0;
    }
    return $a + PAGE;
}
