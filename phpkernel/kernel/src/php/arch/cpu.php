<?php
// x86-64 CPU setup: GDT/TSS, IDT, legacy PIC, FPU/SIMD for userspace,
// and the `syscall` MSRs.
//
// GDT layout (selector: descriptor). The order is dictated by
// syscall/sysret: STAR[47:32] = kernel CS (SS = +8), STAR[63:48] = base
// for sysret (user SS = base+8, user CS64 = base+16).
//   0x00 null
//   0x08 kernel code 64
//   0x10 kernel data
//   0x18 user code 32 (unused; sysret base)
//   0x20 user data        -> user SS = 0x23
//   0x28 user code 64     -> user CS = 0x2b
//   0x30 TSS (16 bytes)

const KERNEL_CS = 0x08;
const KERNEL_DS = 0x10;
const USER_DS = 0x23;
const USER_CS = 0x2B;
const TSS_SEL = 0x30;

const MSR_EFER = 0xC0000080;
const MSR_STAR = 0xC0000081;
const MSR_LSTAR = 0xC0000082;
const MSR_FMASK = 0xC0000084;
const MSR_FS_BASE = 0xC0000100;
const MSR_GS_BASE = 0xC0000101;

function gdt_set(int $i, int $lo, int $hi): void
{
    $base = gdt_addr();
    wr32($base + $i * 8, $lo);
    wr32($base + $i * 8 + 4, $hi);
}

function gdt_init(): void
{
    gdt_set(0, 0, 0);
    gdt_set(1, 0x0000FFFF, 0x00AF9A00); // kernel code: P, DPL0, code, L
    gdt_set(2, 0x0000FFFF, 0x00CF9200); // kernel data
    gdt_set(3, 0x0000FFFF, 0x00CFFA00); // user code 32
    gdt_set(4, 0x0000FFFF, 0x00CFF200); // user data, DPL3
    gdt_set(5, 0x0000FFFF, 0x00AFFA00); // user code 64, DPL3, L

    $tss = tss_addr();
    kmemset($tss, 0, 104);
    wr64($tss + 4, trap_stack_top());    // RSP0: stack for ring 3 -> 0
    wr64($tss + 36, fault_stack_top());  // IST1: double fault
    wr16($tss + 102, 104);               // no I/O permission bitmap

    $limit = 103;
    $lo = ($limit & 0xFFFF) | (($tss & 0xFFFF) << 16);
    $hi = (($tss >> 16) & 0xFF) | (0x89 << 8) | ((($limit >> 16) & 0xF) << 16) | ((($tss >> 24) & 0xFF) << 24);
    gdt_set(6, $lo, $hi);
    gdt_set(7, ($tss >> 32) & 0xFFFFFFFF, 0);

    load_gdt(KERNEL_CS, KERNEL_DS, TSS_SEL);
}

function idt_set(int $vector, int $handler, int $ist, int $dpl): void
{
    $p = idt_addr() + $vector * 16;
    $type = 0x8E | ($dpl << 5); // present, 64-bit interrupt gate
    wr32($p, ($handler & 0xFFFF) | (KERNEL_CS << 16));
    wr32($p + 4, $ist | ($type << 8) | ((($handler >> 16) & 0xFFFF) << 16));
    wr32($p + 8, ($handler >> 32) & 0xFFFFFFFF);
    wr32($p + 12, 0);
}

function idt_init(): void
{
    $v = 0;
    while ($v < 256) {
        $ist = 0;
        if ($v == 8) {
            $ist = 1;
        }
        $dpl = 0;
        if ($v == 3) {
            $dpl = 3; // int3 from userspace -> SIGTRAP
        }
        idt_set($v, isr_stub_addr($v), $ist, $dpl);
        $v++;
    }
    load_idt();
}

// Remap the 8259s to vectors 0x20-0x2F (off the exception range) with
// every line masked; pic_unmask() opens the ones with drivers.
function pic_init(): void
{
    outb(0x20, 0x11);
    outb(0xA0, 0x11);
    outb(0x21, 0x20);
    outb(0xA1, 0x28);
    outb(0x21, 0x04);
    outb(0xA1, 0x02);
    outb(0x21, 0x01);
    outb(0xA1, 0x01);
    outb(0x21, 0xFF);
    outb(0xA1, 0xFF);
}

final class Cpu
{
    public static int $xcr0 = 0;
    public static int $hwcap = 0;
}

// Userspace gets x87/SSE and, when present, AVX via XSAVE. The kernel
// itself never touches FP/SIMD state (it is built without SSE/x87).
// IRQ 0 timer, 1 keyboard, 4 COM1.
function pic_unmask(): void
{
    if (Smp::$n == 1) {
        lapic_disable();   // with several CPUs, LINT0 carries ExtINT (smp.c)
    }
    outb(0x21, 0xFF & ~(1 | 2 | 4 | 16));   // 2: the cascade
    outb(0xA1, 0xFF & ~16);                 // IRQ 12: PS/2 mouse
}

function fpu_init(): void
{
    $cr0 = read_cr0();
    $cr0 &= ~(1 << 2);  // EM: no x87 emulation
    $cr0 &= ~(1 << 3);  // TS
    $cr0 |= (1 << 1);   // MP
    $cr0 |= (1 << 5);   // NE: native x87 error reporting
    write_cr0($cr0);

    $ecx = cpuid_reg(1, 0, 2);
    Cpu::$hwcap = cpuid_reg(1, 0, 3);
    $cr4 = read_cr4();
    $cr4 |= (1 << 9) | (1 << 10); // OSFXSR, OSXMMEXCPT
    if (($ecx & (1 << 26)) != 0) {
        $cr4 |= (1 << 18);        // OSXSAVE
    }
    write_cr4($cr4);

    if (($ecx & (1 << 26)) != 0) {
        $supported = cpuid_reg(0xD, 0, 0);
        $xcr0 = 3;                // x87 | SSE
        if (($ecx & (1 << 28)) != 0) {
            $xcr0 |= 4;           // AVX (YMM upper halves)
        }
        $xcr0 &= $supported;
        xsetbv(0, $xcr0);
        Cpu::$xcr0 = $xcr0;
        fpu_set_xsave(1, $xcr0);
    }
    fpu_reset();
}

function syscall_init(): void
{
    wrmsr(MSR_EFER, rdmsr(MSR_EFER) | 1); // SCE
    wrmsr(MSR_STAR, (0x18 << 48) | (KERNEL_CS << 32));
    wrmsr(MSR_LSTAR, syscall_entry_addr());
    // Clear TF, IF, DF, IOPL, NT, AC on entry (same mask as Linux).
    wrmsr(MSR_FMASK, 0x47700);
    set_syscall_stack(trap_stack_top());
}
