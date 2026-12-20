# phpkernel: what's missing

Status as of 2026-12-20. The kernel boots an unmodified static busybox
(1.37.0, glibc) as `/init`. Busybox init reads `/etc/inittab` and hands
the boot to unmodified OpenRC 0.64.4 (static, as on Alpine): `openrc
sysinit` mounts tmpfs on `/run`, the boot and default runlevels start
(hostname, bootmisc, seedrng, local), `start-stop-daemon` and
`supervise-daemon` manage daemons (including respawn), and `poweroff` /
`reboot` / Ctrl-Alt-Del run `openrc shutdown` before SIGTERM/SIGKILL all and
reboot(2). Init then respawns `-/bin/sh` with job control.

Known OpenRC noise: `bootmisc` prints "Could not clean up underlying /run"
because it uses a bind mount (see Filesystem). Nothing is lost: the `/run`
underneath the tmpfs is empty.

## Processes and memory
- **Threads** (`CLONE_THREAD`, `CLONE_VM` without vfork): rejected. pthreads,
  and anything that uses them, fail. Futex is only a stub.
- **No copy-on-write fork.** The whole address space is copied up front.
  This works, but it is slow and uses a lot of memory for large processes.
- **vfork is a copy**: the parent blocks until the child execs or exits.
  Programs that rely on sharing memory with a vfork child don't work.
- **mmap is anonymous / private-copy only.** There is no `MAP_SHARED` on files
  and no shared memory (`shm*`, `memfd`, `/dev/shm`). `mremap` returns ENOMEM
  (glibc falls back to malloc+copy).
- No ELF interpreter (`PT_INTERP`): **dynamically linked programs can't run**,
  only static ones.
- No uids/gids: everyone is root, and chown/setuid are accepted no-ops.
  Permission bits are stored but not enforced. For the same reason,
  capabilities don't exist (`PR_CAPBSET_READ` reports all of them), and
  `PR_SET_NO_NEW_PRIVS` is recorded but has nothing to restrict.
- No rlimits enforcement, no `nice`/priorities, no `sched_*` beyond yield,
  no CPU affinity, no `ptrace` (so no strace or gdb).
- `NR_TASKS = 64` process limit and `NR_FDS = 256` descriptors per process.
- Single CPU only (no SMP, no APIC; the LAPIC is turned off at boot).

## Signals
- Siginfo is minimal (signo plus SI_USER). There is no `sigqueue`/`rt_sigqueueinfo`,
  and real-time signals don't queue (one pending bit per signal).
- No core dumps (core-action signals just kill the process).
- No `signalfd`, `timerfd` or `eventfd`. No POSIX timers (`timer_create`).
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
  - There is no sysfs (`/sys`), cgroupfs, devpts or any other fs type (ENODEV).
- **No hard links** (`link` → EPERM); `st_nlink` is always 1 (2 for dirs).
- Named FIFOs work (`mkfifo`, Linux open/blocking rules). There are no
  sockets in the fs. Device nodes are fixed: console/tty, null, zero,
  random/urandom.
- Only mtime is tracked; atime and ctime are copies of it. `flock` is real
  (per open file description, blocking or not), but POSIX `fcntl` locks are
  still fake (F_SETLK always succeeds, F_GETLK reports none).
- Limits: 4096 inodes in total and a 4 KiB path. Directory lookup is a linear scan.
- `rename` doesn't update other processes' cwd strings.
- `/proc` is partial: no `/proc/<pid>/fd`, `maps` or `cwd`, no `/proc/sys`
  beyond `kernel/random/poolsize`, and no `/proc/interrupts` or `/proc/net`.
  Generated files are capped at 4 KiB, so a long `environ` or `cmdline` is
  cut off. Load average is always 0.

## TTY / console
- One terminal only (the console = COM1 + framebuffer). No `/dev/ttyN`
  virtual consoles, no pty (`/dev/ptmx`), so no `telnetd`, `script` or `screen`.
- The console becomes the controlling tty of a session leader on open (a
  deliberate deviation from Linux, so init's `-/bin/sh` gets job control).
- Keyboard: US layout only, no `loadkeys`. No mouse.
- Framebuffer: text console only. `/dev/fb0` is not exposed.

## Hardware / drivers
- PIT timer at 100 Hz, PS/2 keyboard and COM1. Nothing else: **no PCI, no
  storage (AHCI/NVMe/virtio-blk), no network, no USB, no sound, no ACPI**
  (poweroff uses QEMU's port 0x604, and reboot uses the 0xCF9 / 8042 reset).
- No RTC writes (`hwclock -w`), `settimeofday` or `adjtimex`.
- The random generator is a xorshift seeded from the TSC. It isn't
  cryptographic. Writes and `RNDADDENTROPY` mix into it, and the entropy
  count always reads as full.

## Networking
- None. `socket()` returns EAFNOSUPPORT. That also means no Unix domain
  sockets, so `syslogd`/`logger` and anything that uses `AF_UNIX` won't work.

## Syscalls known to be missing or stubbed
`clone3` (ENOSYS, glibc falls back), `sendfile` (EINVAL, callers fall back),
`mremap`, `futex` (stub), `socket` and the rest of the socket API,
`pivot_root`, `chroot`, `link`/`linkat`,
`inotify*`, `epoll*`, `eventfd`, `signalfd`, `timerfd*`, `timer_*`,
`ptrace`, `setpriority`/`getpriority`, `sched_setaffinity`, `capget`/`capset`,
`personality`, `shmget` and friends, `msgget`, `semget`.
Any syscall that isn't implemented logs
`unimplemented syscall N` once per number, so `dmesg` shows what a program
tried to use.

## Compiler-side notes (aphp)
- An undefined constant compiles without any error or warning (that is how
  `EXDEV` went missing once). A grep for UPPER_CASE names with no `const`
  catches it.
- Fixed: `&&`/`||` now short-circuit (they used to evaluate both sides).
- `??` still evaluates both sides (`NullCoalesce` is not short-circuit).
- Ints are 61-bit tagged values, so full 64-bit values (register dumps, MSRs,
  PTEs with NX) have to go through C helpers.
