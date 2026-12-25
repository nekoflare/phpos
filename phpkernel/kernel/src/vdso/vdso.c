// The vDSO: clock_gettime, gettimeofday, time, clock_getres and getcpu
// without entering the kernel (or taking the big kernel lock).
//
// Mapped into every process by exec (src/php/kernel/vdso.php) right after
// a read-only "vvar" page holding the clock parameters, which this code
// reaches PC-relatively as vvar_page (see vdso.lds). The arithmetic must
// match time_boot_ns() in src/php/arch/time.php exactly, so a program
// mixing the vDSO and real syscalls never sees time go backwards.

struct vvar {
    unsigned long tsc0;     // TSC at boot
    unsigned long hz;       // TSC ticks per second (0: unusable, use syscalls)
    unsigned long khz;      // hz / 1000, truncated
    long epoch0;            // Unix time at boot, seconds
    unsigned long ncpu;     // > 1: TSC_AUX holds the CPU number (rdtscp)
};

extern const volatile struct vvar vvar_page __attribute__((visibility("hidden")));

struct timespec { long tv_sec; long tv_nsec; };
struct timeval { long tv_sec; long tv_usec; };

static inline long sys2(long n, long a, long b)
{
    long r;
    __asm__ volatile ("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b) : "rcx", "r11", "memory");
    return r;
}

static inline long sys3(long n, long a, long b, long c)
{
    long r;
    __asm__ volatile ("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b), "d"(c) : "rcx", "r11", "memory");
    return r;
}

static inline unsigned long rdtsc(void)
{
    unsigned int lo, hi;
    __asm__ volatile ("rdtsc" : "=a"(lo), "=d"(hi));
    return ((unsigned long)hi << 32) | lo;
}

static inline long boot_ns(const volatile struct vvar *v)
{
    long t = (long)(rdtsc() - v->tsc0);
    long hz = (long)v->hz;
    return (t / hz) * 1000000000L + ((t % hz) * 1000000L) / (long)v->khz;
}

// CLOCK_REALTIME(_COARSE), CLOCK_TAI: wall clock; MONOTONIC(_RAW, _COARSE),
// BOOTTIME: time since boot. Everything else goes to the kernel.
static inline int clock_kind(long clk)
{
    switch (clk) {
    case 0: case 5: case 11: return 2;
    case 1: case 4: case 6: case 7: return 1;
    default: return 0;
    }
}

int __vdso_clock_gettime(long clk, struct timespec *ts)
{
    const volatile struct vvar *v = &vvar_page;
    int k = clock_kind(clk);
    if (k == 0 || v->hz == 0)
        return (int)sys2(228, clk, (long)ts);
    long ns = boot_ns(v);
    ts->tv_sec = ns / 1000000000L + (k == 2 ? v->epoch0 : 0);
    ts->tv_nsec = ns % 1000000000L;
    return 0;
}

int __vdso_gettimeofday(struct timeval *tv, void *tz)
{
    const volatile struct vvar *v = &vvar_page;
    if (v->hz == 0)
        return (int)sys2(96, (long)tv, (long)tz);
    if (tv) {
        long ns = boot_ns(v);
        tv->tv_sec = v->epoch0 + ns / 1000000000L;
        tv->tv_usec = (ns % 1000000000L) / 1000;
    }
    if (tz)
        *(long *)tz = 0;
    return 0;
}

long __vdso_time(long *t)
{
    const volatile struct vvar *v = &vvar_page;
    if (v->hz == 0)
        return sys2(201, (long)t, 0);
    long s = v->epoch0 + boot_ns(v) / 1000000000L;
    if (t)
        *t = s;
    return s;
}

int __vdso_clock_getres(long clk, struct timespec *res)
{
    if (clk < 0 || clk > 11)
        return (int)sys2(229, clk, (long)res);
    if (res) {
        res->tv_sec = 0;
        res->tv_nsec = 1;
    }
    return 0;
}

int __vdso_getcpu(unsigned *cpu, unsigned *node, void *unused)
{
    const volatile struct vvar *v = &vvar_page;
    unsigned c = 0;
    if (v->ncpu > 1) {
        unsigned int lo, hi, aux;
        __asm__ volatile ("rdtscp" : "=a"(lo), "=d"(hi), "=c"(aux));
        c = aux;
    }
    if (cpu)
        *cpu = c;
    if (node)
        *node = 0;
    (void)unused;
    return 0;
}

// The unprefixed names Linux also exports.
int clock_gettime(long, struct timespec *) __attribute__((weak, alias("__vdso_clock_gettime")));
int gettimeofday(struct timeval *, void *) __attribute__((weak, alias("__vdso_gettimeofday")));
long time(long *) __attribute__((weak, alias("__vdso_time")));
int clock_getres(long, struct timespec *) __attribute__((weak, alias("__vdso_clock_getres")));
int getcpu(unsigned *, unsigned *, void *) __attribute__((weak, alias("__vdso_getcpu")));
