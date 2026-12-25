# phpkernel: road to a desktop environment

Starting point (2026-12-20): labwc 0.20 runs on `/dev/dri/card0` (legacy
KMS, pixman) with libinput over evdev, and `wl-hello` as the only client.
See MISSING.md for the full gap list. Tiers are ordered by what unblocks
the most for the least kernel work.

## Tier 1: minimal usable desktop (labwc + terminal + panel)
- [x] **PTYs**: `/dev/ptmx` + devpts at `/dev/pts` (TIOCGPTN, TIOCSPTLCK,
      TIOCSCTTY, termios/winsize on both ends, job control on the slave,
      EIO/hangup semantics when either side closes).
- [x] **Terminal emulator**: foot (wl_shm + fontconfig/freetype, timerfd,
      epoll, signalfd).
- [x] **Mouse wheel**: ImPS/2 wheel enable (rates 200/100/80), REL_WHEEL in
      evdev (no REL_WHEEL_HI_RES or horizontal scrolling yet).
- [x] **Panel / wallpaper / launcher**: swaybg, fuzzel, and a light bar
      (layer-shell; avoid GTK for now).
- [x] **Limits**: MAX_INODES 4096 -> 16384, NR_TASKS 128 -> 512, /proc
      files 4 KiB -> 64 KiB.

Tier 1 status (2026-12-20): done. `start-labwc` brings up swaybg + yambar
(taskbar, CPU, memory, clock) + foot; Super+D opens fuzzel. `ptytest`
covers the pty semantics. Follow-ups found along the way:
- Sparse files: ramfs allocates the whole size on ftruncate/fallocate, so
  foot's fast-scroll pool is disabled in its config (`max-shm-pool-size-mb=0`).
- No Compose tables (xkbcommon warns; dead keys don't work).
- No terminfo database: foot claims `TERM=xterm-256color`.

GL (2026-12-20): Mesa llvmpipe + lavapipe from the host packages; labwc
renders with GLES2 on llvmpipe. Added sched_{get,set}affinity,
get/setpriority, sched_* policy calls and mincore for it. glmark2-es2 scores
~460 with a pixman compositor, ~370 with a GLES2 one (one vCPU, KVM).

SMP (2026-12-20): big-kernel-lock SMP, 4 CPUs by default. glmark2-es2 on the
GLES2 labwc compositor: 1 CPU → 4 CPUs: build 450→744, texture 549→929,
phong 107→311, terrain 4→12 FPS (score 498). At 8 CPUs the heavy scenes
improve further (phong 346, terrain 14), but light ones drop (build 585),
because of lock contention. Fine-grained locking is the next wall.

## Tier 2: GTK/Qt applications
- [ ] D-Bus session bus (dbus-daemon): SCM_CREDENTIALS / SO_PASSCRED.
- [ ] inotify (GIO file monitors, fontconfig, file managers).
- [ ] /proc: `maps`, listing `fd/` + readlink, `cwd`, more of `/proc/sys`.
- [ ] timer_create, SEQPACKET/DGRAM
      message boundaries, SysV shm (only for Xwayland/MIT-SHM).
- [ ] Userspace data: gdk-pixbuf loaders, GSettings schemas,
      shared-mime-info, icon theme, `GSK_RENDERER=cairo` for GTK4.

## Tier 3: a real system
- [ ] PCI + virtio-blk (or AHCI) + a disk filesystem (ext2): persistence.
- [ ] virtio-net + TCP/IP (AF_INET/AF_INET6).
- [ ] Sound (virtio-snd or HDA, then PipeWire).
- [x] SMP with a big kernel lock (2026-12-20; see "SMP scaling" below).
- [ ] Faster timer (LAPIC/HPET), virtio-gpu for faster scanout.
- [ ] Optional: atomic KMS, uid/permission enforcement, logind/polkit.

## SMP scaling: getting past the big kernel lock

**Resume here (planned for 2026-12-21):** step 1, measurement. In
src/c/smp.c, have bkl_lock record per-CPU spin cycles, and record lock hold
cycles keyed by what took it (syscall number / page fault / IRQ vector /
TLB IPI). Also count TLB shootdown IPIs and how long senders wait for
them. Expose it all as /proc/lockstat, with a reset on write. Then run
glmark2-es2 `build` under labwc at 4 vs 8 CPUs and read the table. Fix
whatever dominates before starting step 3.
Today every syscall, fault and IRQ takes one lock (src/c/smp.c), and only
user code runs in parallel. glmark2's light scenes slow down going from 4 to 8
CPUs. Steps, cheapest and highest-payoff first:

1. [ ] **Measure.** Count spin time per CPU and lock hold time per syscall
   number / fault / IRQ, and expose it in `/proc/lockstat` (or through
   ktrace). Run glmark2 build/texture at 8 CPUs to rank the hot paths.
   Everything below is ordered by guess until this exists.
2. [x] **vDSO** (2026-12-20). src/vdso/vdso.c, mapped by exec with a vvar
   page (src/php/kernel/vdso.php); clock_gettime/gettimeofday/time/
   clock_getres/getcpu. clock_gettime takes 8 ns instead of ~165 ns as a
   syscall. glmark2 didn't change, though (4 CPUs: 484 vs 498; 8 CPUs:
   ~445 vs 424, both within noise): its clock calls weren't the
   bottleneck. Findings from that round:
   - A 3 s ktrace of glmark2 build showed only ~3000 syscalls/s, mostly
     getpid (!), then futex and read. Syscall lock traffic from the
     client is small.
   - At 8 CPUs, capping llvmpipe with `LP_NUM_THREADS=4` does *not* bring
     back the 4-CPU numbers (build 576, texture 731). So the slowdown
     comes from having more CPUs, not from llvmpipe's threading. Suspects:
     TLB shootdowns waiting on more CPUs, page faults and IRQs (all on
     CPU 0), and labwc's own syscalls (not traced).
   - Idle kicks now wake one idle CPU per newly runnable task (counted in
     task_wakeup and on preemption) instead of every idle CPU. That's
     more correct, but not a measurable glmark2 change.
   Step 1 (measurement) is now the real next step.
3. [ ] **Make "current task" per-CPU.** This prerequisite blocks any real
   lock splitting: two CPUs can't run PHP at once while Sched::$cur,
   Proc::* and Fd::$tab are single PHP statics. kenter/kexit_php swap them
   today. Replace them with accessors that index a per-CPU block by
   cpu_id() (or a %gs-relative C helper), and drop task_load_globals.
   Then audit the other ~190 statics in 28 files for scratch state that
   isn't per-task: Gen:: (procfs), Exec::$args, Mnt::$tname, path-walk
   buffers, kwin cursors, and any global buffers the aphp runtime itself
   uses (cstr_ptr, string temporaries). Make them per-CPU or
   caller-allocated.
4. [ ] **Split out the hot paths**, each under its own spinlock, with the
   rest still under the BKL (Linux 2.4-style). Code that doesn't hold the
   BKL may only call code that is safe without it.
   - Page allocator (kpage_alloc/page_put): one lock, plus per-CPU free
     page caches.
   - Page faults: one lock per mm (demand zero, COW, file pages). llvmpipe's
     threads fault in big buffers at the same time.
   - futex: a hashed bucket lock, plus the scheduler's wake path.
   - Scheduler: a run-queue lock around T_STATE/T_ONCPU, task_wakeup,
     pick_next and task_switch. sleep_on must recheck its condition under
     that lock (no lost wakeups).
   - mmap/munmap/mprotect: the per-mm lock.
   - Pipes, Unix sockets, eventfd, epoll/poll: one lock per object. This
     covers Wayland protocol traffic between labwc and its clients.
   - Later: fd tables (per process), ramfs/VFS (one lock first), tty/pty,
     DRM dumb buffers/KMS.
   Lock order: BKL → mm → object → run queue → page allocator. Taking the
   BKL while holding any other lock is forbidden.
5. [ ] **Scheduler.** Per-CPU run queues with idle-time stealing instead
   of one global round robin, keeping tasks on the CPU they last ran on
   (cache affinity), and making nice/policy count for something.
6. [ ] **Interrupts and time.** Add an IOAPIC and spread device IRQs
   across CPUs. Replace the PIT with the boot CPU's LAPIC timer (all CPUs
   tick the same way), then go tickless when idle. Timers move to
   per-CPU lists.
7. [ ] **TLB.** Shoot down only the CPUs that actually ran the mm (a
   per-mm CPU mask), and batch munmap ranges. Use PCID to avoid full
   flushes on switch_mm.

Checks after each step: abitest/kotest/ptytest at -smp 1/4/8; the 8-way
`echo x | cat | wc -c` fork/pipe stress; glmark2-es2 under labwc at 1/4/8
CPUs, against the numbers in Tier 1 above.

