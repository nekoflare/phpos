// CPU intrinsics for PHP: things that are single instructions or need raw
// memory access. No policy lives here; every decision is made in PHP.
//
// Convention: every value crossing into PHP is int64_t (PHP `clong`).
// aphp ints are 61-bit (tagged), so values PHP reads back must fit in
// signed 61 bits. Canonical addresses and page-table entries without NX do.
// Bulk data is never moved through PHP ints: use kmemcpy/kmemset.

#include <stdint.h>
#include <stddef.h>

// ---- raw memory --------------------------------------------------------

int64_t rd8(int64_t a)  { return *(volatile uint8_t  *)a; }
int64_t rd16(int64_t a) { return *(volatile uint16_t *)a; }
int64_t rd32(int64_t a) { return *(volatile uint32_t *)a; }
int64_t rd64(int64_t a) { return *(volatile int64_t  *)a; }
void wr8(int64_t a, int64_t v)  { *(volatile uint8_t  *)a = (uint8_t)v; }
void wr16(int64_t a, int64_t v) { *(volatile uint16_t *)a = (uint16_t)v; }
void wr32(int64_t a, int64_t v) { *(volatile uint32_t *)a = (uint32_t)v; }
void wr64(int64_t a, int64_t v) { *(volatile int64_t  *)a = v; }

void kmemcpy(int64_t dst, int64_t src, int64_t n) {
    if (n <= 0) return;
    __asm__ volatile ("rep movsb" : "+D"(dst), "+S"(src), "+c"(n) : : "memory");
}

void kmemset(int64_t dst, int64_t val, int64_t n) {
    if (n <= 0) return;
    __asm__ volatile ("rep stosb" : "+D"(dst), "+c"(n) : "a"(val) : "memory");
}

// Address of a NUL-terminated string (a PHP string literal).
int64_t cstr_ptr(const char *s) { return (int64_t)s; }

// ---- port I/O ----------------------------------------------------------

int64_t inb(int64_t port) { uint8_t v; __asm__ volatile ("inb %w1, %0" : "=a"(v) : "Nd"((uint16_t)port)); return v; }
int64_t inw(int64_t port) { uint16_t v; __asm__ volatile ("inw %w1, %0" : "=a"(v) : "Nd"((uint16_t)port)); return v; }
int64_t inl(int64_t port) { uint32_t v; __asm__ volatile ("inl %w1, %0" : "=a"(v) : "Nd"((uint16_t)port)); return v; }
void outb(int64_t port, int64_t v) { __asm__ volatile ("outb %0, %w1" : : "a"((uint8_t)v), "Nd"((uint16_t)port)); }
void outw(int64_t port, int64_t v) { __asm__ volatile ("outw %0, %w1" : : "a"((uint16_t)v), "Nd"((uint16_t)port)); }
void outl(int64_t port, int64_t v) { __asm__ volatile ("outl %0, %w1" : : "a"((uint32_t)v), "Nd"((uint16_t)port)); }

// ---- control registers, MSRs, misc -------------------------------------

int64_t read_cr0(void) { uint64_t v; __asm__ volatile ("mov %%cr0, %0" : "=r"(v)); return (int64_t)v; }
int64_t read_cr2(void) { uint64_t v; __asm__ volatile ("mov %%cr2, %0" : "=r"(v)); return (int64_t)v; }
int64_t read_cr3(void) { uint64_t v; __asm__ volatile ("mov %%cr3, %0" : "=r"(v)); return (int64_t)v; }
int64_t read_cr4(void) { uint64_t v; __asm__ volatile ("mov %%cr4, %0" : "=r"(v)); return (int64_t)v; }
void write_cr0(int64_t v) { __asm__ volatile ("mov %0, %%cr0" : : "r"(v) : "memory"); }
void smp_cr3_loaded(uint64_t v);
void write_cr3(int64_t v) {
    __asm__ volatile ("mov %0, %%cr3" : : "r"(v) : "memory");
    smp_cr3_loaded((uint64_t)v);
}
void write_cr4(int64_t v) { __asm__ volatile ("mov %0, %%cr4" : : "r"(v) : "memory"); }

int64_t rdmsr(int64_t msr) {
    uint32_t lo, hi;
    __asm__ volatile ("rdmsr" : "=a"(lo), "=d"(hi) : "c"((uint32_t)msr));
    return (int64_t)(((uint64_t)hi << 32) | lo);
}
void wrmsr(int64_t msr, int64_t v) {
    __asm__ volatile ("wrmsr" : : "c"((uint32_t)msr), "a"((uint32_t)v), "d"((uint32_t)((uint64_t)v >> 32)) : "memory");
}
void xsetbv(int64_t idx, int64_t v) {
    __asm__ volatile ("xsetbv" : : "c"((uint32_t)idx), "a"((uint32_t)v), "d"((uint32_t)((uint64_t)v >> 32)));
}

void invlpg(int64_t va) { __asm__ volatile ("invlpg (%0)" : : "r"(va) : "memory"); }

// One cpuid output register: reg 0=eax 1=ebx 2=ecx 3=edx.
int64_t cpuid_reg(int64_t leaf, int64_t sub, int64_t reg) {
    uint32_t a, b, c, d;
    __asm__ volatile ("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"((uint32_t)leaf), "c"((uint32_t)sub));
    uint32_t r[4] = { a, b, c, d };
    return (reg >= 0 && reg < 4) ? (int64_t)r[reg] : 0;
}

int64_t rdtsc(void) {
    uint32_t lo, hi;
    __asm__ volatile ("rdtsc" : "=a"(lo), "=d"(hi));
    // Mask to 60 bits so it always fits a PHP int (centuries at GHz rates).
    return (int64_t)((((uint64_t)hi << 32) | lo) & 0x0FFFFFFFFFFFFFFFull);
}

void cpu_halt(void)  { __asm__ volatile ("hlt"); }
void cpu_cli(void)   { __asm__ volatile ("cli" ::: "memory"); }
void cpu_sti(void)   { __asm__ volatile ("sti" ::: "memory"); }
void cpu_pause(void) { __asm__ volatile ("pause"); }

// Reset x87/SSE state to power-on defaults for userspace. The kernel itself
// never touches FP/SIMD registers (built with -mno-sse etc.).
void fpu_reset(void) {
    uint32_t mxcsr = 0x1f80;
    __asm__ volatile ("fninit; ldmxcsr %0" : : "m"(mxcsr));
}

// ---- descriptor tables and stacks --------------------------------------
// Storage only; PHP writes every descriptor byte.

// One GDT, TSS and double-fault stack per CPU (smp.h: cpu_id()); the IDT
// is shared.
#include "smp.h"

static uint64_t gdt[MAX_CPUS][8] __attribute__((aligned(16)));
static uint8_t tss[MAX_CPUS][128] __attribute__((aligned(16)));
static uint8_t idt[256 * 16] __attribute__((aligned(16)));
static uint8_t trap_stack[64 * 1024] __attribute__((aligned(16)));
static uint8_t fault_stack[MAX_CPUS][16 * 1024] __attribute__((aligned(16)));

int64_t gdt_addr(void) { return (int64_t)gdt[cpu_id()]; }
int64_t tss_addr(void) { return (int64_t)tss[cpu_id()]; }
int64_t idt_addr(void) { return (int64_t)idt; }
int64_t trap_stack_top(void) { return (int64_t)(trap_stack + sizeof trap_stack); }
int64_t fault_stack_top(void) { return (int64_t)(fault_stack[cpu_id()] + sizeof fault_stack[0]); }

struct __attribute__((packed)) dtr { uint16_t limit; uint64_t base; };

// lgdt, reload every segment register, then ltr.
void load_gdt(int64_t code_sel, int64_t data_sel, int64_t tss_sel) {
    struct dtr d = { sizeof gdt[0] - 1, (uint64_t)gdt[cpu_id()] };
    __asm__ volatile (
        "lgdt %0\n\t"
        "pushq %1\n\t"
        "leaq 1f(%%rip), %%rax\n\t"
        "pushq %%rax\n\t"
        "lretq\n"
        "1:\n\t"
        "mov %w2, %%ds\n\t"
        "mov %w2, %%es\n\t"
        "mov %w2, %%ss\n\t"
        "xor %%eax, %%eax\n\t"
        "mov %%ax, %%fs\n\t"
        "mov %%ax, %%gs\n\t"
        "ltr %w3\n\t"
        : : "m"(d), "r"(code_sel), "r"(data_sel), "r"(tss_sel) : "rax", "memory");
}

void load_idt(void) {
    struct dtr d = { sizeof idt - 1, (uint64_t)idt };
    __asm__ volatile ("lidt %0" : : "m"(d));
}

// ---- trap glue (see entry.S) -------------------------------------------

extern char isr_stubs[];
extern char syscall_stubs[];

int64_t isr_stub_addr(int64_t vector) { return (int64_t)isr_stubs + vector * 16; }
// This CPU's `syscall` entry stub (entry.S: 64 bytes apart).
int64_t syscall_entry_addr(void) { return (int64_t)syscall_stubs + cpu_id() * 64; }

// Consumed by the syscall stubs: [cpu][0] = kernel rsp to switch to,
// [cpu][1] = scratch for the user rsp.
uint64_t syscall_slots[MAX_CPUS][2];

void set_syscall_stack(int64_t top) { syscall_slots[cpu_id()][0] = (uint64_t)top; }

// ---- tasks ---------------------------------------------------------------

extern char fork_entry[];
int64_t fork_entry_addr(void) { return (int64_t)fork_entry; }

// sti; hlt; cli as one unit: the sti shadow guarantees the hlt is reached
// before any interrupt, so a wakeup can't slip in between.
void cpu_idle(void) { __asm__ volatile ("sti; hlt; cli" ::: "memory"); }

// ---- per-task FP/SIMD state ----------------------------------------------

static int fpu_xsave;
static uint64_t fpu_mask = 3;

void fpu_set_xsave(int64_t on, int64_t xcr0) { fpu_xsave = (int)on; fpu_mask = (uint64_t)xcr0; }

// Size of the save area (and of the signal-frame copy).
int64_t fpu_area_size(void) {
    if (!fpu_xsave) return 512;
    uint32_t a, b, c, d;
    __asm__ volatile ("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(0xD), "c"(0));
    return b;
}

void fpu_save(int64_t area) {
    if (fpu_xsave)
        __asm__ volatile ("xsave64 (%0)" : : "r"(area), "a"(0xFFFFFFFF), "d"(0xFFFFFFFF) : "memory");
    else
        __asm__ volatile ("fxsave64 (%0)" : : "r"(area) : "memory");
}

void fpu_restore(int64_t area) {
    if (fpu_xsave)
        __asm__ volatile ("xrstor64 (%0)" : : "r"(area), "a"(0xFFFFFFFF), "d"(0xFFFFFFFF) : "memory");
    else
        __asm__ volatile ("fxrstor64 (%0)" : : "r"(area) : "memory");
}

// Make an area that came from userspace (sigreturn) safe to restore:
// reserved MXCSR bits and unknown or compacted XSAVE header bits fault.
void fpu_sanitize(int64_t area) {
    uint8_t *p = (uint8_t *)area;
    *(uint32_t *)(p + 24) &= 0xFFFF;
    if (fpu_xsave) {
        *(uint64_t *)(p + 512) &= fpu_mask;
        for (int i = 8; i < 64; i++) p[512 + i] = 0;
    }
}

// ---- signal frames -------------------------------------------------------
// Trap frame (entry.S) <-> struct sigcontext (Linux x86-64 uapi). Done in C
// because user registers are full 64-bit values and PHP ints are not.

enum { F_R15, F_R14, F_R13, F_R12, F_R11, F_R10, F_R9, F_R8, F_RBP, F_RDI,
       F_RSI, F_RDX, F_RCX, F_RBX, F_RAX, F_VEC, F_ERR, F_RIP, F_CS,
       F_RFLAGS, F_RSP, F_SS };

struct sigcontext64 {
    uint64_t r8, r9, r10, r11, r12, r13, r14, r15;
    uint64_t rdi, rsi, rbp, rbx, rdx, rax, rcx, rsp, rip, eflags;
    uint16_t cs, gs, fs, ss;
    uint64_t err, trapno, oldmask, cr2, fpstate;
    uint64_t reserved1[8];
};

void sig_save_regs(int64_t frame, int64_t sc_addr) {
    uint64_t *f = (uint64_t *)frame;
    struct sigcontext64 *sc = (struct sigcontext64 *)sc_addr;
    sc->r8 = f[F_R8];   sc->r9 = f[F_R9];   sc->r10 = f[F_R10]; sc->r11 = f[F_R11];
    sc->r12 = f[F_R12]; sc->r13 = f[F_R13]; sc->r14 = f[F_R14]; sc->r15 = f[F_R15];
    sc->rdi = f[F_RDI]; sc->rsi = f[F_RSI]; sc->rbp = f[F_RBP]; sc->rbx = f[F_RBX];
    sc->rdx = f[F_RDX]; sc->rax = f[F_RAX]; sc->rcx = f[F_RCX]; sc->rsp = f[F_RSP];
    sc->rip = f[F_RIP]; sc->eflags = f[F_RFLAGS];
    sc->cs = (uint16_t)f[F_CS]; sc->gs = 0; sc->fs = 0; sc->ss = (uint16_t)f[F_SS];
    sc->err = f[F_VEC] < 32 ? f[F_ERR] : 0;
    sc->trapno = f[F_VEC] < 32 ? f[F_VEC] : 0;
    sc->oldmask = 0; sc->cr2 = 0; sc->fpstate = 0;
    for (int i = 0; i < 8; i++) sc->reserved1[i] = 0;
}

void sig_restore_regs(int64_t frame, int64_t sc_addr) {
    uint64_t *f = (uint64_t *)frame;
    struct sigcontext64 *sc = (struct sigcontext64 *)sc_addr;
    f[F_R8] = sc->r8;   f[F_R9] = sc->r9;   f[F_R10] = sc->r10; f[F_R11] = sc->r11;
    f[F_R12] = sc->r12; f[F_R13] = sc->r13; f[F_R14] = sc->r14; f[F_R15] = sc->r15;
    f[F_RDI] = sc->rdi; f[F_RSI] = sc->rsi; f[F_RBP] = sc->rbp; f[F_RBX] = sc->rbx;
    f[F_RDX] = sc->rdx; f[F_RAX] = sc->rax; f[F_RCX] = sc->rcx;
    f[F_RSP] = sc->rsp < 0x800000000000ull ? sc->rsp : 0;
    // Non-canonical rip would fault on iretq in ring 0; clamp it so the
    // fault happens in user mode instead.
    uint64_t rip = sc->rip;
    if (rip >= 0x800000000000ull) rip = 0;
    f[F_RIP] = rip;
    // FIX_EFLAGS: AC OF DF TF SF ZF AF PF CF RF are the user's; IF is forced.
    const uint64_t fix = 0x40000 | 0x800 | 0x400 | 0x100 | 0x80 | 0x40 | 0x10 | 0x4 | 0x1 | 0x10000;
    f[F_RFLAGS] = (f[F_RFLAGS] & ~fix) | (sc->eflags & fix) | 0x202;
    f[F_CS] = 0x2b;
    f[F_SS] = 0x23;
    f[F_VEC] = 256;
}

extern char __text_start[], __text_end[];
int64_t kernel_text_start(void) { return (int64_t)__text_start; }
int64_t kernel_text_end(void) { return (int64_t)__text_end; }

// Legacy virtual-wire mode: with the local APIC globally disabled the 8259
// drives the CPU's INTR pin directly, whatever LINT0 state the bootloader
// left behind. (A bootloader-enabled LAPIC with LINT0 masked swallows every
// PIC interrupt.)
void lapic_disable(void) {
    uint32_t a, b, c, d;
    __asm__ volatile ("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(1), "c"(0));
    if (!(d & (1u << 9)))
        return;                                 // no APIC at all
    uint64_t base = (uint64_t)rdmsr(0x1B);
    wrmsr(0x1B, (int64_t)(base & ~((1ull << 11) | (1ull << 10))));
}

// Vendor string (12 bytes) and the brand string (48 bytes, NUL-terminated,
// leading spaces trimmed) for /proc/cpuinfo.
void cpu_ident(int64_t vendor, int64_t brand) {
    uint32_t r[4];
    char *v = (char *)vendor, *b = (char *)brand;
    __asm__ volatile ("cpuid" : "=a"(r[0]), "=b"(r[1]), "=c"(r[2]), "=d"(r[3]) : "a"(0), "c"(0));
    __builtin_memcpy(v, &r[1], 4);
    __builtin_memcpy(v + 4, &r[3], 4);
    __builtin_memcpy(v + 8, &r[2], 4);
    __asm__ volatile ("cpuid" : "=a"(r[0]), "=b"(r[1]), "=c"(r[2]), "=d"(r[3]) : "a"(0x80000000), "c"(0));
    if (r[0] < 0x80000004) {
        __builtin_memcpy(b, "x86_64 CPU", 11);
        return;
    }
    char tmp[49];
    for (uint32_t i = 0; i < 3; i++) {
        __asm__ volatile ("cpuid" : "=a"(r[0]), "=b"(r[1]), "=c"(r[2]), "=d"(r[3]) : "a"(0x80000002 + i), "c"(0));
        __builtin_memcpy(tmp + i * 16, r, 16);
    }
    tmp[48] = 0;
    char *s = tmp;
    while (*s == ' ')
        s++;
    do
        *b++ = *s;
    while (*s++);
}

// Kernel log ring for syslog(2)/dmesg; static so it works before the
// page allocator does.
static char klog_ring[65536] __attribute__((aligned(4096)));
int64_t klog_ring_addr(void) { return (int64_t)klog_ring; }
