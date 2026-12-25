# phpkernel: what's missing

Status as of 2026-12-20. The kernel boots an unmodified static busybox
(1.37.0, glibc) as `/init`. Busybox init reads `/etc/inittab` and hands
the boot to unmodified OpenRC 0.64.4 (static, as on Alpine): `openrc
sysinit` mounts tmpfs on `/run`, the boot and default runlevels start
(hostname, bootmisc, seedrng, local), `start-stop-daemon` and
`supervise-daemon` manage daemons (including respawn), and `poweroff` /
`reboot` / Ctrl-Alt-Del run `openrc shutdown` before SIGTERM/SIGKILL all and
reboot(2). Init then respawns `-/bin/sh` with job control.

Dynamically linked glibc programs run: `PT_INTERP` loads the host's
`ld-linux-x86-64.so.2`, and the libraries live in `/usr/lib`. Threads (NPTL),
futexes, copy-on-write fork and shared mappings work.

**Desktop**: `start-labwc` runs the labwc 0.20 compositor (wlroots 0.20,
GLES2 renderer on Mesa llvmpipe, pixman as fallback) on `/dev/dri/card0`, with libinput reading the PS/2
keyboard and wheel mouse through evdev. It autostarts a wallpaper (swaybg),
a panel with a taskbar, CPU/memory and a clock (yambar), and a foot
terminal running a shell on a pty. Super+Enter opens another terminal,
Super+D (or Alt+F2, or clicking "phpkernel" on the panel) opens the fuzzel
launcher, a right-click opens the root menu, and Alt+Esc returns to the
console. The userspace is built by `userspace/build-wayland.sh` into
`build/wl-root`. `kotest` checks the interfaces it relies on (sockets,
epoll, eventfd, timerfd, signalfd, memfd, DRM dumb buffers), and `ptytest`
checks the pseudo-terminals. DESKTOP.md tracks what a fuller desktop needs.

**GL / Vulkan**: the host's prebuilt Mesa 26 (llvmpipe, JIT through LLVM 23
with AVX2) provides OpenGL 4.6 / GLES 3.2 via glvnd EGL, plus lavapipe for
Vulkan 1.4. Benchmarks: `glmark2-es2-wayland`, `glmark2-wayland`,
`eglgears_wayland`, `es2gears_wayland`, `vkcube --wsi wayland`, `vkgears`, and
`eglinfo`/`es2_info`/`vulkaninfo` (also in the launcher). With several CPUs
llvmpipe runs one worker thread per CPU (see SMP below).

Known OpenRC noise: `localmount` reports "mounting rootfs on / failed"
because of the `rootfs` line in /etc/fstab (rootfs is not a mountable type).
`bootmisc` prints "Could not clean up underlying /run" because it uses a
bind mount (see Filesystem). Nothing is lost either way: `/` is already
mounted, and the `/run` underneath the tmpfs is empty.

## Processes and memory
- Threads, futex (WAIT/WAKE/REQUEUE/WAKE_OP/BITSET; no PI futexes or
  `futex_waitv`), copy-on-write fork, real vfork, demand paging, `MAP_SHARED`
  file mappings, `memfd_create`, `/dev/shm` and `mremap` all work.
  `MAP_SHARED` anonymous memory is shared across fork. Not done: SysV shm,
  `madvise` hints beyond DONTNEED, swap, and `/proc/<pid>/maps`.
- No uids/gids: everyone is root, and chown/setuid are accepted no-ops.
  Permission bits are stored but not enforced. For the same reason,
  capabilities don't exist (`PR_CAPBSET_READ` reports all of them), and
  `PR_SET_NO_NEW_PRIVS` is recorded but has nothing to restrict.
- No rlimits enforcement and no `ptrace` (so no strace or gdb). Nice values,
  scheduling policies/RT priorities (`sched_setscheduler`, `sched_setattr`,
  ...) are validated, stored per thread and inherited, but the scheduler is
  plain round-robin and ignores them. CPU affinity is enforced. As a stand-in,
  `ktrace cmd...` logs every syscall that cmd makes, with arguments, paths and
  results, to the console (private syscall 1000). Its children are not traced.
- `NR_TASKS = 512` tasks (threads count) and `NR_FDS = 256` descriptors per
  process.
- SMP (up to 32 CPUs; `make run` uses `SMP ?= 4`). It needs x2APIC and
  rdtscp, otherwise it falls back to one CPU. User code runs truly in
  parallel, but the kernel is serialized by **one big kernel lock**: every
  trap/syscall takes it, and it is released on return to user mode and in
  idle. Workloads that make a lot of syscalls (futex-heavy threading,
  compositor round trips) stop scaling past a few CPUs; glmark2's light
  scenes get slower going from 4 to 8 CPUs, while heavy ones keep improving.
  Further limits: one global run queue (no load balancing or cache
  affinity); the PIT and all device IRQs only go to CPU 0 (8259 through
  LINT0, no IOAPIC); APs tick with their LAPIC timer at 100 Hz; TLB
  shootdowns are done by IPI for every page-table change in a shared
  address space; no CPU hotplug, no NUMA, and no per-CPU frequency info.
  The plan for removing the lock is in DESKTOP.md, "SMP scaling".
- vDSO: clock_gettime, gettimeofday, time, clock_getres and getcpu (glibc
  and musl find it through AT_SYSINFO_EHDR). The clock parameters are
  fixed at boot (no settimeofday/adjtime), so no seqcount is needed. It
  can't be made writable (mprotect returns EACCES).

## Signals
- Siginfo is minimal (signo plus SI_USER). There is no `sigqueue`/`rt_sigqueueinfo`,
  and real-time signals don't queue (one pending bit per signal).
- No core dumps (core-action signals just kill the process).
- `signalfd`, `timerfd` (MONOTONIC/REALTIME/BOOTTIME, absolute and
  periodic; 10 ms resolution, from the PIT) and `eventfd` (including
  semaphore mode) work. There are no POSIX timers (`timer_create`).
- prctl covers PDEATHSIG, DUMPABLE, KEEPCAPS, NAME, CAPBSET_READ,
  CHILD_SUBREAPER and NO_NEW_PRIVS. Other options return EINVAL.

## Filesystem
- A single in-memory root (the writable initramfs). There is **no block device,
  no disk filesystem and no persistence**: everything is lost on reboot.
- Mounts (`fs/mount.php`) are bookkeeping over the one path-keyed inode table.
  `tmpfs`/`ramfs` can be mounted on any directory, which hides what was there
  until umount. Remount (ro/rw, nosuid, nodev, noexec, atime flags, `mode=`)
  works, as do propagation flags (recorded only). `/proc/mounts`,
  `/proc/<pid>/mountinfo`, per-mount `st_dev`, statfs, EROFS, EXDEV and EBUSY
  all follow the table. What's missing:
  - **No bind mounts and no `MS_MOVE`** (EINVAL), and no `MNT_EXPIRE`.
  - `proc` and `devtmpfs` can only be mounted again at `/proc` and `/dev`,
    where they always are. The boot-time `/`, `/proc` and `/dev` can't be
    unmounted (EBUSY).
  - tmpfs can't be mounted over a directory that has mounts below it (EBUSY).
  - tmpfs `size=`/`nr_inodes=` are accepted but not enforced: all files share RAM.
  - `sysfs` at `/sys` is static. `userspace/mksys.sh` builds it into the
    initramfs, describing the DRM card and the two input devices the way
    libudev expects, and statfs reports SYSFS_MAGIC. There is no udevd and no
    hotplug: an OpenRC service (`udev-db`) copies a ready-made udev database
    to `/run/udev`. `devpts` is synthesized at `/dev/pts` (see TTY) and can
    only be mounted again there. There is no cgroupfs or any other fs type
    (ENODEV).
- **No hard links** (`link` → EPERM); `st_nlink` is always 1 (2 for dirs).
- Named FIFOs work (`mkfifo`, Linux open/blocking rules), and so do Unix
  socket files. Device nodes are fixed: console/tty, ptmx, null, zero,
  random/urandom, `/dev/dri/card0`, and `/dev/input/event0` (keyboard) and
  `event1` (mouse), plus `/dev/pts/N` while a pty exists. `O_PATH` descriptors work, including on symlinks.
- Only mtime is tracked; atime and ctime are copies of it. `flock` is real
  (per open file description, blocking or not), but POSIX `fcntl` locks are
  still fake (F_SETLK always succeeds, F_GETLK reports none).
- Limits: 16384 inodes in total and a 4 KiB path. Directory lookup is a linear scan.
- Files aren't sparse: `ftruncate` and `fallocate` allocate (and zero) RAM
  for the whole size, and a file is at most 256 MiB. `fallocate` punch-hole
  and zero-range zero the bytes without freeing memory. (foot's fast-scroll
  mode, which wants a 512 MiB sparse memfd, is turned off in its config.)
- `rename` doesn't update other processes' cwd strings.
- `/proc` is partial. `/proc/<pid>/fd/N` opens the file behind the
  descriptor (a magic link, as on Linux), but listing `fd/` is empty and
  readlink on those entries fails. There is no `maps` or `cwd`, no `/proc/sys`
  beyond `kernel/random/poolsize`, and no `/proc/interrupts` or `/proc/net`.
  Generated files are capped at 64 KiB. Load average is always 0.

## TTY / console
- The console (COM1 + framebuffer) is the only real terminal: there are no
  `/dev/ttyN` virtual consoles.
- Unix98 ptys work: `/dev/ptmx` creates up to 64 pairs, each with a
  `/dev/pts/N` node (`grantpt`/`unlockpt`/`ptsname`, TIOCGPTN, TIOCSPTLCK,
  TIOCGPTPEER, TIOCPKT, TIOCSIG). Each side has its own line discipline
  state, a slave can be a controlling tty (job control, ^C/^Z), and closing
  the master hangs up the session (SIGHUP; slave reads return 0 and writes
  EIO). The master sees EIO/POLLHUP once every slave is closed. `/dev/tty`
  opens the controlling terminal, or fails with ENXIO without one. Packet
  mode only ever sends TIOCPKT_DATA, and output flow control (^S/^Q) is
  ignored, as on the console. There are no BSD-style `/dev/ptyXX` ptys.
- The console becomes the controlling tty of a session leader on open (a
  deliberate deviation from Linux, so init's `-/bin/sh` gets job control).
- Keyboard: US layout only, no `loadkeys`. While an evdev reader has the
  keyboard open (a compositor), keys go to it rather than the console. The
  serial console keeps working.
- Graphics: the boot framebuffer is exposed as a DRM device (see below), but
  not as `/dev/fb0`. While a DRM master holds the screen, fbcon keeps drawing
  into a shadow copy that is put back when the master exits.

## DRM / input
- `/dev/dri/card0` (`phpdrm`) uses **legacy KMS only**: one connector, encoder,
  CRTC and primary plane, and one mode (the framebuffer's size at 60 Hz). It
  supports dumb buffers, PRIME export/import, ADDFB/ADDFB2
  (XRGB/ARGB8888, linear), SETCRTC, PAGE_FLIP with flip events at the next
  60 Hz tick, DIRTYFB, DPMS and master/auth-magic. There is no atomic API,
  no hardware cursor, no gamma, no property blobs and no leases. Scanout is
  a CPU copy of the buffer into the boot framebuffer. There is no GPU and no
  render node: Mesa opens the primary node with `kms_swrast` (llvmpipe), and
  wlroots needs `WLR_RENDERER_ALLOW_SOFTWARE=1` to accept it (start-labwc
  sets it).
- evdev: there are two devices, the PS/2 keyboard (Linux keycodes from set 1
  scancodes) and an ImPS/2 mouse (relative motion, three buttons and the
  wheel as REL_WHEEL; no high-resolution or horizontal scrolling). Grabs are accepted but have no effect. There are no
  absolute axes, LEDs aren't driven, and there's no force feedback.

## Hardware / drivers
- PIT timer at 100 Hz, PS/2 keyboard and mouse, COM1, and the boot
  framebuffer. Nothing else: **no PCI, no
  storage (AHCI/NVMe/virtio-blk), no network, no USB, no sound, no ACPI**
  (poweroff uses QEMU's port 0x604, and reboot uses the 0xCF9 / 8042 reset).
- No RTC writes (`hwclock -w`), `settimeofday` or `adjtimex`.
- The random generator is a xorshift seeded from the TSC. It isn't
  cryptographic. Writes and `RNDADDENTROPY` mix into it, and the entropy
  count always reads as full.

## Networking
- **AF_UNIX** works: stream sockets with path or abstract addresses,
  socketpair, listen/accept, `SCM_RIGHTS` fd passing, `SO_PEERCRED`,
  `MSG_PEEK`/`DONTWAIT`/`CMSG_CLOEXEC`, shutdown, and a 128 KiB buffer per
  direction. `SOCK_SEQPACKET` and `SOCK_DGRAM` are treated as streams, so
  message boundaries aren't kept. There is no `SCM_CREDENTIALS` delivery.
- `AF_NETLINK` sockets can be created and bound (enough for libudev's
  monitor), but they never deliver anything.
- Everything else, including **AF_INET/AF_INET6**, returns EAFNOSUPPORT.
  There is no network stack.

## Syscalls known to be missing or stubbed
`clone3` (ENOSYS, glibc falls back), `sendfile` (EINVAL, callers fall back),
`pivot_root`, `chroot`, `link`/`linkat`, `inotify*`, `timer_*`, `pidfd_*`,
`io_uring*`, `futex_waitv`,
`ptrace`, `capget`/`capset`,
`personality`, `shmget` and friends, `msgget`, `semget`.
Any syscall that isn't implemented logs
`unimplemented syscall N` once per number, so `dmesg` shows what a program
tried to use.

epoll is level-triggered only: `EPOLLET` is treated as level-triggered,
which is correct for programs that drain their fds. `EPOLLONESHOT` works.

## Compiler-side notes (aphp)
- An undefined constant compiles without any error or warning (that is how
  `EXDEV` went missing once). A grep for UPPER_CASE names with no `const`
  catches it.
- Fixed: `&&`/`||` now short-circuit (they used to evaluate both sides).
- `??` still evaluates both sides (`NullCoalesce` is not short-circuit).
- Kernel pointers (HHDM, kernel windows) are negative ints, so a
  "pointer or -errno" return must be tested with `is_err()` (-4095..-1),
  never with `< 0`.
- Ints are 61-bit tagged values, so full 64-bit values (register dumps, MSRs,
  PTEs with NX) have to go through C helpers.
