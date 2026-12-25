// Multiprocessing: per-CPU state, the big kernel lock, x2APIC IPIs and
// timers, TLB shootdowns, and application-processor startup.
//
// The PHP kernel is non-preemptive and runs with interrupts off, so it is
// serialized by one lock (the BKL): every way into the kernel takes it and
// every way out (iretq to user mode, or halting in the idle loop) drops it.
// User code runs on all CPUs in parallel. The PHP globals that cache the
// running task (Sched::$cur, Proc::*, Fd::$tab) are reloaded from the
// CPU's current task when the lock changes hands (kenter_php/kexit_php).
//
// TLBs: whoever holds the lock and changes the page tables of an address
// space calls smp_tlb_shootdown(), which marks every other CPU with that
// CR3 as needing a flush and interrupts those running user code. A CPU that
// is spinning for the lock instead flushes once it gets it, before it can
// touch user memory. Kernel-window changes bump a generation that every
// CPU compares on lock entry.
//
// CPU numbers (cpu_id) come from IA32_TSC_AUX via rdtscp, as on Linux,
// which also makes rdtscp/rdpid tell user space where it runs.

#include <stdint.h>
#include <stddef.h>
#include <limine.h>
#include "smp.h"

__attribute__((used, section(".limine_requests")))
static volatile struct limine_mp_request mp_req = {
    .id = LIMINE_MP_REQUEST_ID, .revision = 0, .flags = LIMINE_MP_REQUEST_X86_64_X2APIC };

#define VEC_TIMER    0xEF
#define VEC_RESCHED  0xF0
#define VEC_TLB      0xF1
#define VEC_SPURIOUS 0xFF

#define MSR_TSC_AUX       0xC0000103
#define X2APIC_TPR        0x808
#define X2APIC_EOI        0x80B
#define X2APIC_SVR        0x80F
#define X2APIC_ICR        0x830
#define X2APIC_LVT_TIMER  0x832
#define X2APIC_LVT_LINT0  0x835
#define X2APIC_LVT_LINT1  0x836
#define X2APIC_LVT_ERROR  0x837
#define X2APIC_TIMER_INIT 0x838
#define X2APIC_TIMER_CUR  0x839
#define X2APIC_TIMER_DIV  0x83E

struct percpu {
    volatile int64_t cur;          // PHP task record running here
    volatile uint32_t in_user;     // between lock release and the next entry
    volatile uint32_t need_flush;  // TLB shootdown pending
    volatile uint32_t idle;        // halted in the idle loop, lock dropped
    volatile uint32_t online;
    uint64_t cr3;                  // loaded page table (phys)
    uint64_t kgen;                 // kernel-window generation last flushed
    uint32_t apic_id;
    struct limine_mp_info *info;
} __attribute__((aligned(64)));

static struct percpu pcpu[MAX_CPUS];
static int ncpu = 1;
static int smp_on;                 // TSC_AUX holds the CPU number
static uint64_t kernel_cr3;
static uint32_t lapic_ticks;       // LAPIC timer counts per 10 ms (div 16)
static volatile uint64_t kgen;
static volatile uint32_t bkl = 1;  // owner CPU + 1; the BSP boots holding it
static int64_t current_frame;      // the frame being handled (lock holder)

extern char ap_trampoline[];
extern void trap_php(void);
extern void kenter_php(void);
extern void kexit_php(void);
extern void ap_main_php(void);
void load_idt(void);

static inline void wrmsr_(uint32_t msr, uint64_t v) {
    __asm__ volatile ("wrmsr" : : "c"(msr), "a"((uint32_t)v), "d"((uint32_t)(v >> 32)) : "memory");
}
static inline uint64_t rdmsr_(uint32_t msr) {
    uint32_t lo, hi;
    __asm__ volatile ("rdmsr" : "=a"(lo), "=d"(hi) : "c"(msr));
    return ((uint64_t)hi << 32) | lo;
}
static inline uint64_t tsc_(void) {
    uint32_t lo, hi;
    __asm__ volatile ("rdtsc" : "=a"(lo), "=d"(hi));
    return ((uint64_t)hi << 32) | lo;
}
static inline void flush_tlb(void) {
    uint64_t v;
    __asm__ volatile ("mov %%cr3, %0; mov %0, %%cr3" : "=r"(v) : : "memory");
}

int64_t cpu_id(void) {
    if (!smp_on)
        return 0;
    uint32_t aux;
    __asm__ volatile ("rdtscp" : "=c"(aux) : : "rax", "rdx");
    return aux & 0xFFF;
}

int64_t smp_ncpu(void) { return ncpu; }
int64_t smp_cur(int64_t c) { return pcpu[c].cur; }
void smp_set_cur(int64_t c, int64_t t) { pcpu[c].cur = t; }
int64_t smp_online(int64_t c) { return c >= 0 && c < ncpu && pcpu[c].online; }
int64_t smp_apic_id(int64_t c) { return pcpu[c].apic_id; }
int64_t trap_frame(void) { return current_frame; }

void smp_cr3_loaded(uint64_t v) { pcpu[cpu_id()].cr3 = v & 0x000FFFFFFFFFF000ull; }

// ---- the big kernel lock -------------------------------------------------

static void bkl_lock(int c) {
    for (;;) {
        uint32_t z = 0;
        if (__atomic_compare_exchange_n(&bkl, &z, (uint32_t)c + 1, 0,
                                        __ATOMIC_ACQUIRE, __ATOMIC_RELAXED))
            break;
        while (__atomic_load_n(&bkl, __ATOMIC_RELAXED) != 0)
            __asm__ volatile ("pause");
    }
    struct percpu *p = &pcpu[c];
    uint64_t g = __atomic_load_n(&kgen, __ATOMIC_RELAXED);
    if (__atomic_exchange_n(&p->need_flush, 0, __ATOMIC_SEQ_CST) || p->kgen != g) {
        p->kgen = g;
        flush_tlb();
    }
}

static void bkl_unlock(void) { __atomic_store_n(&bkl, 0, __ATOMIC_RELEASE); }

// ---- local APIC (x2APIC) -------------------------------------------------

static void lapic_eoi(void) { wrmsr_(X2APIC_EOI, 0); }

static void send_ipi(int c, int vec) {
    wrmsr_(X2APIC_ICR, ((uint64_t)pcpu[c].apic_id << 32) | (uint32_t)vec);
}

// BSP: the 8259 keeps delivering legacy IRQs through LINT0 (ExtINT,
// "virtual wire" mode), with the APIC itself on for IPIs.
static void lapic_init_bsp(void) {
    wrmsr_(X2APIC_SVR, 0x100 | VEC_SPURIOUS);
    wrmsr_(X2APIC_TPR, 0);
    wrmsr_(X2APIC_LVT_TIMER, 0x10000);
    wrmsr_(X2APIC_LVT_ERROR, 0x10000);
    wrmsr_(X2APIC_LVT_LINT0, 0x700);
    wrmsr_(X2APIC_LVT_LINT1, 0x400);
}

// Count LAPIC timer ticks (divide by 16) over 10 ms of TSC.
static void lapic_calibrate(uint64_t tsc_hz) {
    wrmsr_(X2APIC_TIMER_DIV, 0x3);
    wrmsr_(X2APIC_LVT_TIMER, 0x10000 | VEC_TIMER);
    wrmsr_(X2APIC_TIMER_INIT, 0xFFFFFFFF);
    uint64_t t0 = tsc_(), span = tsc_hz / 100;
    while (tsc_() - t0 < span)
        __asm__ volatile ("pause");
    uint32_t left = (uint32_t)rdmsr_(X2APIC_TIMER_CUR);
    wrmsr_(X2APIC_TIMER_INIT, 0);
    lapic_ticks = 0xFFFFFFFFu - left;
    if (lapic_ticks == 0)
        lapic_ticks = 100000;
}

// APs: periodic scheduler tick at 100 Hz; no legacy IRQs.
static void lapic_init_ap(void) {
    wrmsr_(X2APIC_SVR, 0x100 | VEC_SPURIOUS);
    wrmsr_(X2APIC_TPR, 0);
    wrmsr_(X2APIC_LVT_LINT0, 0x10000);
    wrmsr_(X2APIC_LVT_LINT1, 0x400);
    wrmsr_(X2APIC_LVT_ERROR, 0x10000);
    wrmsr_(X2APIC_TIMER_DIV, 0x3);
    wrmsr_(X2APIC_LVT_TIMER, 0x20000 | VEC_TIMER);
    wrmsr_(X2APIC_TIMER_INIT, lapic_ticks);
}

// ---- traps ---------------------------------------------------------------

static void tlb_ipi(void) {
    if (__atomic_exchange_n(&pcpu[cpu_id()].need_flush, 0, __ATOMIC_SEQ_CST))
        flush_tlb();
}

void trap_exit_c(int64_t frame) {
    int c = (int)cpu_id();
    kexit_php();
    if ((((uint64_t *)frame)[18] & 3) == 3)
        __atomic_store_n(&pcpu[c].in_user, 1, __ATOMIC_SEQ_CST);
    bkl_unlock();
}

// Every trap (entry.S). The frame is { r15..rax, vector, error, iret }.
void trap_entry_c(int64_t frame) {
    uint64_t *f = (uint64_t *)frame;
    uint64_t vec = f[15];
    if (vec == VEC_TLB) {
        tlb_ipi();
        lapic_eoi();
        return;
    }
    if (vec == VEC_SPURIOUS)
        return;
    if (vec == VEC_TIMER || vec == VEC_RESCHED)
        lapic_eoi();
    int c = (int)cpu_id();
    if ((f[18] & 3) == 3)
        __atomic_store_n(&pcpu[c].in_user, 0, __ATOMIC_SEQ_CST);
    int took = __atomic_load_n(&bkl, __ATOMIC_RELAXED) != (uint32_t)c + 1;
    if (took) {
        bkl_lock(c);
        kenter_php();
    }
    int64_t prev = current_frame;
    current_frame = frame;
    trap_php();
    current_frame = prev;
    // The task may have moved to another CPU while it slept in trap_php();
    // whichever CPU runs it now holds the lock and releases it here.
    if (took)
        trap_exit_c(frame);
}

// The idle loop's wait (PHP wraps kexit/kenter around it): drop the lock
// and halt until an interrupt.
void smp_idle_halt(int64_t c) {
    __atomic_store_n(&pcpu[c].idle, 1, __ATOMIC_SEQ_CST);
    bkl_unlock();
    __asm__ volatile ("sti; hlt; cli" ::: "memory");
    __atomic_store_n(&pcpu[c].idle, 0, __ATOMIC_SEQ_CST);
    bkl_lock((int)c);
}

// Wake up to n idle CPUs (n tasks became runnable). Each idle CPU is
// claimed (idle 1 -> 2) so that concurrent kicks never pick the same one,
// and the others stay asleep instead of all fighting over the lock.
void smp_kick_idle(int64_t n) {
    int me = (int)cpu_id();
    for (int c = 0; c < ncpu && n > 0; c++) {
        uint32_t one = 1;
        if (c != me && pcpu[c].online &&
            __atomic_compare_exchange_n(&pcpu[c].idle, &one, 2, 0,
                                        __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST)) {
            send_ipi(c, VEC_RESCHED);
            n--;
        }
    }
}

// Interrupt CPU c if it is running user code (pending signal, kill).
void smp_kick_cpu(int64_t c) {
    if (c != cpu_id() && c >= 0 && c < ncpu && pcpu[c].online &&
        (__atomic_load_n(&pcpu[c].in_user, __ATOMIC_SEQ_CST) || pcpu[c].idle))
        send_ipi((int)c, VEC_RESCHED);
}

// Page tables of the address space at `pml4` changed (the caller flushed
// its own TLB). Make every other CPU drop stale entries before returning.
void smp_tlb_shootdown(int64_t pml4) {
    if (ncpu < 2)
        return;
    int me = (int)cpu_id();
    uint64_t want = (uint64_t)pml4 & 0x000FFFFFFFFFF000ull;
    uint32_t sent = 0;
    for (int c = 0; c < ncpu; c++) {
        struct percpu *p = &pcpu[c];
        if (c == me || !p->online || p->cr3 != want)
            continue;
        __atomic_store_n(&p->need_flush, 1, __ATOMIC_SEQ_CST);
        if (__atomic_load_n(&p->in_user, __ATOMIC_SEQ_CST)) {
            send_ipi(c, VEC_TLB);
            sent |= 1u << c;
        }
    }
    for (int c = 0; c < ncpu; c++) {
        if (!(sent & (1u << c)))
            continue;
        struct percpu *p = &pcpu[c];
        // Done once it flushed, or once it entered the kernel: it then
        // flushes when it gets the lock, before touching user memory.
        while (__atomic_load_n(&p->need_flush, __ATOMIC_SEQ_CST) &&
               __atomic_load_n(&p->in_user, __ATOMIC_SEQ_CST))
            __asm__ volatile ("pause");
    }
}

// Kernel-window pages were unmapped: everyone flushes on their next entry.
void smp_kgen_bump(void) {
    uint64_t g = __atomic_add_fetch(&kgen, 1, __ATOMIC_SEQ_CST);
    pcpu[cpu_id()].kgen = g;
}

// ---- bring-up --------------------------------------------------------------

static int have_rdtscp(void) {
    uint32_t a, b, c, d;
    __asm__ volatile ("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(0x80000000), "c"(0));
    if (a < 0x80000001)
        return 0;
    __asm__ volatile ("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(0x80000001), "c"(0));
    return (d >> 27) & 1;
}

// Enumerate CPUs (Limine MP, x2APIC mode only) and set up the BSP's local
// APIC. Returns the CPU count; 1 = uniprocessor (legacy PIC only).
int64_t smp_prepare(int64_t kcr3, int64_t tsc_hz) {
    kernel_cr3 = (uint64_t)kcr3;
    struct limine_mp_response *r = mp_req.response;
    if (!r || !(r->flags & LIMINE_MP_RESPONSE_X86_64_X2APIC) || !have_rdtscp())
        return 1;
    wrmsr_(MSR_TSC_AUX, 0);
    smp_on = 1;
    int n = 1;
    for (uint64_t i = 0; i < r->cpu_count; i++) {
        struct limine_mp_info *info = r->cpus[i];
        if (info->lapic_id == r->bsp_lapic_id) {
            pcpu[0].apic_id = info->lapic_id;
            pcpu[0].info = info;
        } else if (n < MAX_CPUS) {
            pcpu[n].apic_id = info->lapic_id;
            pcpu[n].info = info;
            n++;
        }
    }
    pcpu[0].online = 1;
    pcpu[0].cr3 = (uint64_t)kcr3;
    ncpu = n;
    lapic_init_bsp();
    lapic_calibrate((uint64_t)tsc_hz);
    return ncpu;
}

// Release AP c onto its idle stack.
void smp_start_ap(int64_t c, int64_t stack_top) {
    struct limine_mp_info *info = pcpu[c].info;
    info->extra_argument = (uint64_t)stack_top;
    __atomic_store_n(&info->goto_address, (limine_goto_address)(void *)ap_trampoline, __ATOMIC_SEQ_CST);
}

// AP code paths the PHP side calls once it holds the lock.
void smp_ap_lapic(void) { lapic_init_ap(); }
void smp_set_online(int64_t c) { __atomic_store_n(&pcpu[c].online, 1, __ATOMIC_SEQ_CST); }

void ap_entry_c(struct limine_mp_info *info) {
    int c = 0;
    for (int i = 1; i < ncpu; i++)
        if (pcpu[i].info == info)
            c = i;
    wrmsr_(MSR_TSC_AUX, (uint64_t)c);
    __asm__ volatile ("mov %0, %%cr3" : : "r"(kernel_cr3) : "memory");
    pcpu[c].cr3 = kernel_cr3;
    load_idt();
    bkl_lock(c);
    kenter_php();
    ap_main_php();
}

// A never-run idle task's kernel stack "returns" here (see smp.php).
extern void idle_main_php(void);
static void idle_entry(void) {
    idle_main_php();
    for (;;)
        __asm__ volatile ("cli; hlt");
}
int64_t idle_entry_addr(void) { return (int64_t)idle_entry; }
