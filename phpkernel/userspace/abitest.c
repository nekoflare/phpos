// abitest: an ordinary static glibc program that checks a slice of the
// Linux ABI as implemented by phpkernel. Exit status = number of failures.

#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <signal.h>
#include <sys/file.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <sys/mount.h>
#include <sys/statfs.h>
#include <sys/statvfs.h>
#include <sys/wait.h>
#include <poll.h>
#include <sys/random.h>
#include <sys/stat.h>
#include <sys/utsname.h>
#include <time.h>
#include <sched.h>
#include <sys/auxv.h>
#include <sys/time.h>
#include <unistd.h>

static int fails;

#define CHECK(cond, what)                                                   \
    do {                                                                    \
        errno = 0;                                                          \
        if (cond) {                                                         \
            printf("  ok    %s\n", what);                                   \
        } else {                                                            \
            printf("  FAIL  %s (errno %d: %s)\n", what, errno, strerror(errno)); \
            fails++;                                                        \
        }                                                                   \
    } while (0)

static int deep(int n)
{
    volatile char pad[4096];
    pad[0] = (char)n;
    return n ? deep(n - 1) + pad[0] - (char)n : 0;
}

static volatile sig_atomic_t got_sig, got_alarm;
static void on_usr1(int sig, siginfo_t *si, void *uc)
{
    (void)si;
    (void)uc;
    got_sig = sig;
}
static void on_alarm(int sig) { got_alarm = sig; }

static long ts_ns(const struct timespec *t) { return t->tv_sec * 1000000000L + t->tv_nsec; }

// The vDSO: present, agrees with the real syscalls, never goes backwards,
// and is fast.
static void vdso_tests(void)
{
    CHECK(getauxval(AT_SYSINFO_EHDR) != 0, "vDSO mapped (AT_SYSINFO_EHDR)");
    int ok = 1;
    for (int clk = 0; clk <= 7 && ok; clk++) {
        if (clk == 2 || clk == 3)
            continue;
        struct timespec a, b, c;
        clock_gettime(clk, &a);
        syscall(SYS_clock_gettime, clk, &b);
        clock_gettime(clk, &c);
        ok = ts_ns(&a) <= ts_ns(&b) && ts_ns(&b) <= ts_ns(&c) && b.tv_nsec < 1000000000L;
    }
    CHECK(ok, "vDSO clocks agree with clock_gettime syscall");
    struct timeval tv;
    struct timespec rt;
    CHECK(gettimeofday(&tv, NULL) == 0 && clock_gettime(CLOCK_REALTIME, &rt) == 0
          && rt.tv_sec - tv.tv_sec <= 1 && time(NULL) - tv.tv_sec <= 1, "gettimeofday/time agree");
    unsigned cpu = 99, node = 99;
    long n = sysconf(_SC_NPROCESSORS_ONLN);
    CHECK(syscall(SYS_getcpu, &cpu, &node, NULL) == 0 && (long)cpu < n && node == 0,
          "getcpu syscall");
    int c = sched_getcpu();
    CHECK(c >= 0 && c < n, "sched_getcpu (vDSO)");
    struct timespec t0, t1, x;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    for (int i = 0; i < 200000; i++)
        clock_gettime(CLOCK_MONOTONIC, &x);
    clock_gettime(CLOCK_MONOTONIC, &t1);
    long v = (ts_ns(&t1) - ts_ns(&t0)) / 200000;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    for (int i = 0; i < 20000; i++)
        syscall(SYS_clock_gettime, CLOCK_MONOTONIC, &x);
    clock_gettime(CLOCK_MONOTONIC, &t1);
    long s = (ts_ns(&t1) - ts_ns(&t0)) / 20000;
    printf("        clock_gettime: %ld ns via vDSO, %ld ns via syscall\n", v, s);
}

static int has_line(const char *path, const char *needle)
{
    char buf[4096];
    int fd = open(path, O_RDONLY);
    if (fd < 0)
        return 0;
    ssize_t n = read(fd, buf, sizeof buf - 1);
    close(fd);
    if (n < 0)
        return 0;
    buf[n] = 0;
    return strstr(buf, needle) != NULL;
}

static void fs_tests(void)
{
    struct stat a, b;
    struct statfs sf;
    char buf[64];

    mkdir("/tmp/mnt", 0755);
    int fd = open("/tmp/mnt/under", O_CREAT | O_WRONLY, 0644);
    CHECK(fd >= 0 && write(fd, "old", 3) == 3, "file under the future mountpoint");
    CHECK(mount("none", "/tmp/mnt", "tmpfs", MS_NOSUID, "mode=0700,size=1m") == 0, "mount tmpfs");
    CHECK(access("/tmp/mnt/under", F_OK) != 0 && errno == ENOENT, "mount hides what was there");
    CHECK(write(fd, "!", 1) == 1, "open file on the hidden inode still works");
    close(fd);
    CHECK(stat("/tmp/mnt", &a) == 0 && stat("/tmp", &b) == 0 && a.st_dev != b.st_dev, "mount has its own st_dev");
    CHECK((a.st_mode & 07777) == 0700, "mode= sets the root mode");
    CHECK(statfs("/tmp/mnt", &sf) == 0 && sf.f_type == 0x01021994 && (sf.f_flags & ST_NOSUID), "statfs: tmpfs, nosuid");
    CHECK(has_line("/proc/mounts", "none /tmp/mnt tmpfs rw,nosuid,relatime,mode=700 0 0"), "/proc/mounts entry");
    CHECK(has_line("/proc/self/mountinfo", " / /tmp/mnt rw,nosuid,relatime - tmpfs none rw,mode=700\n"), "mountinfo entry");
    CHECK(rename("/tmp/x-not-there", "/tmp/mnt/y") != 0 && errno == ENOENT, "rename of a missing file");
    fd = open("/tmp/xdev", O_CREAT | O_WRONLY, 0644);
    close(fd);
    CHECK(rename("/tmp/xdev", "/tmp/mnt/xdev") != 0 && errno == EXDEV, "rename across mounts is EXDEV");
    unlink("/tmp/xdev");
    CHECK(rmdir("/tmp/mnt") != 0 && errno == EBUSY, "rmdir of a mountpoint is EBUSY");

    int dfd = open("/tmp/mnt", O_RDONLY | O_DIRECTORY);
    CHECK(dfd >= 0 && mkdirat(dfd, "sub", 0755) == 0, "mkdirat in the mount");
    int sfd = openat(dfd, "sub", O_RDONLY | O_DIRECTORY);
    CHECK(sfd >= 0 && symlinkat("/etc/passwd", sfd, "link") == 0, "symlinkat via dirfd");
    char name[] = "link";   // on the stack: above 2 GiB, unlike a literal
    CHECK(faccessat(sfd, name, F_OK, 0) == 0, "faccessat via dirfd, path on the stack");
    CHECK(unlinkat(sfd, "link", 0) == 0 && faccessat(sfd, "link", F_OK, AT_SYMLINK_NOFOLLOW) != 0,
          "unlinkat via dirfd");
    CHECK(umount("/tmp/mnt") != 0 && errno == EBUSY, "umount while a dir is open is EBUSY");
    close(sfd);
    close(dfd);

    CHECK(mount(NULL, "/tmp/mnt", NULL, MS_REMOUNT | MS_RDONLY, NULL) == 0, "remount read-only");
    CHECK(open("/tmp/mnt/new", O_CREAT | O_WRONLY, 0644) < 0 && errno == EROFS, "create on ro mount is EROFS");
    CHECK(mount(NULL, "/tmp/mnt", NULL, MS_REMOUNT, NULL) == 0, "remount read-write");
    CHECK(umount("/tmp/mnt") == 0, "umount");
    fd = open("/tmp/mnt/under", O_RDONLY);
    CHECK(fd >= 0 && read(fd, buf, sizeof buf) == 4 && memcmp(buf, "old!", 4) == 0, "umount brings back the hidden file");
    close(fd);
    CHECK(stat("/tmp/mnt", &a) == 0 && (a.st_mode & 07777) == 0755 && a.st_dev == b.st_dev, "mountpoint mode and dev restored");
    unlink("/tmp/mnt/under");
    rmdir("/tmp/mnt");
    CHECK(mount("x", "/tmp", "nosuchfs", 0, NULL) != 0 && errno == ENODEV, "unknown fs type is ENODEV");
    CHECK(umount("/tmp") != 0 && errno == EINVAL, "umount of a non-mountpoint is EINVAL");

    int f1 = open("/tmp/lock", O_CREAT | O_RDWR, 0644);
    int f2 = open("/tmp/lock", O_RDWR);
    int f3 = dup(f1);
    CHECK(flock(f1, LOCK_EX | LOCK_NB) == 0, "flock LOCK_EX");
    CHECK(flock(f2, LOCK_SH | LOCK_NB) != 0 && errno == EWOULDBLOCK, "conflicting flock is EWOULDBLOCK");
    CHECK(flock(f3, LOCK_EX | LOCK_NB) == 0, "dup shares the lock");
    pid_t p = fork();
    int st = 0;
    if (p == 0) {
        // Blocks until the parent's lock goes away.
        _exit(flock(f2, LOCK_EX) == 0 ? 7 : 1);
    }
    usleep(50000);
    close(f3);
    CHECK(flock(f1, LOCK_UN) == 0, "flock LOCK_UN");
    CHECK(waitpid(p, &st, 0) == p && WIFEXITED(st) && WEXITSTATUS(st) == 7, "blocked flock wakes on unlock");
    // The child locked f2's description, which the parent shares.
    CHECK(flock(f1, LOCK_SH | LOCK_NB) != 0 && errno == EWOULDBLOCK, "lock outlives the child (shared description)");
    close(f2);
    CHECK(flock(f1, LOCK_SH | LOCK_NB) == 0, "lock goes with its description's last close");
    close(f1);
    unlink("/tmp/lock");

    CHECK(mkfifo("/tmp/fifo", 0600) == 0 && stat("/tmp/fifo", &a) == 0 && S_ISFIFO(a.st_mode), "mkfifo");
    CHECK(open("/tmp/fifo", O_WRONLY | O_NONBLOCK) < 0 && errno == ENXIO, "fifo: nonblocking writer without reader is ENXIO");
    int r = open("/tmp/fifo", O_RDONLY | O_NONBLOCK);
    int w = open("/tmp/fifo", O_WRONLY | O_NONBLOCK);
    CHECK(r >= 0 && w >= 0 && write(w, "fifo", 4) == 4 && read(r, buf, sizeof buf) == 4, "fifo: data through a named pipe");
    close(w);
    CHECK(read(r, buf, sizeof buf) == 0, "fifo: EOF after the last writer");
    close(r);
    p = fork();
    if (p == 0) {
        // Blocks until the parent opens the read end.
        int cw = open("/tmp/fifo", O_WRONLY);
        _exit(cw >= 0 && write(cw, "hi", 2) == 2 ? 0 : 1);
    }
    r = open("/tmp/fifo", O_RDONLY);
    CHECK(r >= 0 && read(r, buf, 2) == 2 && memcmp(buf, "hi", 2) == 0, "fifo: blocking open meets the other end");
    CHECK(waitpid(p, &st, 0) == p && WIFEXITED(st) && WEXITSTATUS(st) == 0, "fifo: writer child");
    close(r);
    CHECK(unlink("/tmp/fifo") == 0, "unlink fifo");

    CHECK(prctl(PR_SET_NAME, "renamed", 0, 0, 0) == 0 && prctl(PR_GET_NAME, buf, 0, 0, 0) == 0
          && strcmp(buf, "renamed") == 0, "prctl PR_SET_NAME / PR_GET_NAME");
    CHECK(has_line("/proc/self/comm", "renamed\n"), "/proc/self/comm follows PR_SET_NAME");
    CHECK(prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 && prctl(PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) == 1,
          "prctl no_new_privs");
    CHECK(prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) == 0, "prctl PR_SET_CHILD_SUBREAPER");
    int pfd[2];
    CHECK(pipe(pfd) == 0, "pipe for the grandchild");
    p = fork();
    if (p == 0) {
        if (fork() == 0) {
            usleep(100000);         // let the middle process exit first
            int pp = getppid();
            write(pfd[1], &pp, sizeof pp);
            _exit(0);
        }
        _exit(0);
    }
    waitpid(p, &st, 0);
    int gp = 0;
    CHECK(read(pfd[0], &gp, sizeof gp) == sizeof gp && gp == getpid(), "orphan goes to the subreaper");
    CHECK(wait(&st) > 0, "subreaper reaps the orphan");
    close(pfd[0]);
    close(pfd[1]);
    prctl(PR_SET_CHILD_SUBREAPER, 0, 0, 0, 0);

    fd = open("/dev/null", O_RDONLY);
    CHECK(fd >= 0 && syscall(SYS_close_range, fd, ~0U, 4 /* CLOSE_RANGE_CLOEXEC */) == 0
          && fcntl(fd, F_GETFD) == FD_CLOEXEC, "close_range CLOSE_RANGE_CLOEXEC");
    CHECK(syscall(SYS_close_range, fd, fd, 0) == 0 && fcntl(fd, F_GETFD) < 0 && errno == EBADF, "close_range closes");

    fd = open("/proc/self/environ", O_RDONLY);
    ssize_t n = fd >= 0 ? read(fd, buf, sizeof buf) : -1;
    CHECK(n > 0 && memchr(buf, '=', n) != NULL, "/proc/self/environ");
    close(fd);
}

static void process_tests(void)
{
    int st = -1;
    pid_t p = fork();
    if (p == 0)
        _exit(42);
    CHECK(p > 0 && waitpid(p, &st, 0) == p && WIFEXITED(st) && WEXITSTATUS(st) == 42,
          "fork + waitpid exit status");

    int fds[2];
    char b[64] = {0};
    CHECK(pipe(fds) == 0, "pipe");
    p = fork();
    if (p == 0) {
        close(fds[0]);
        dup2(fds[1], 1);
        execl("/bin/echo", "echo", "through", "a", "pipe", (char *)0);
        _exit(127);
    }
    close(fds[1]);
    ssize_t n = 0, k;
    while ((k = read(fds[0], b + n, sizeof b - 1 - n)) > 0)
        n += k;
    close(fds[0]);
    waitpid(p, &st, 0);
    CHECK(n == 15 && memcmp(b, "through a pipe\n", 15) == 0 && WIFEXITED(st) && WEXITSTATUS(st) == 0,
          "fork + execve + pipe (echo through a pipe)");

    struct sigaction sa = {0};
    sa.sa_sigaction = on_usr1;
    sa.sa_flags = SA_SIGINFO;
    sigaction(SIGUSR1, &sa, NULL);
    double x = 1.5;
    raise(SIGUSR1);
    CHECK(got_sig == SIGUSR1 && x * 2 == 3.0, "signal handler + sigreturn");

    sigset_t m, old;
    sigemptyset(&m);
    sigaddset(&m, SIGUSR1);
    got_sig = 0;
    sigprocmask(SIG_BLOCK, &m, &old);
    raise(SIGUSR1);
    int blocked_ok = got_sig == 0;
    sigprocmask(SIG_SETMASK, &old, NULL);
    CHECK(blocked_ok && got_sig == SIGUSR1, "blocked signal delivered on unblock");

    p = fork();
    if (p == 0) {
        for (;;)
            pause();
    }
    kill(p, SIGTERM);
    CHECK(waitpid(p, &st, 0) == p && WIFSIGNALED(st) && WTERMSIG(st) == SIGTERM, "kill(SIGTERM) a paused child");

    p = fork();
    if (p == 0) {
        volatile unsigned long bad = 8;
        *(volatile int *)bad = 1;
        _exit(0);
    }
    CHECK(waitpid(p, &st, 0) == p && WIFSIGNALED(st) && WTERMSIG(st) == SIGSEGV, "SIGSEGV kills the child");

    p = fork();
    if (p == 0) {
        for (;;)
            ;
    }
    usleep(20000);
    kill(p, SIGSTOP);
    int stopped = waitpid(p, &st, WUNTRACED) == p && WIFSTOPPED(st);
    kill(p, SIGKILL);
    CHECK(stopped && waitpid(p, &st, 0) == p && WTERMSIG(st) == SIGKILL, "preempt a busy loop, SIGSTOP, SIGKILL");

    signal(SIGALRM, on_alarm);
    alarm(1);
    struct timespec t0, t1;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    pause();
    clock_gettime(CLOCK_MONOTONIC, &t1);
    CHECK(got_alarm == SIGALRM && t1.tv_sec - t0.tv_sec <= 2, "alarm + pause");

    pipe(fds);
    struct pollfd pf = {fds[0], POLLIN, 0};
    int r0 = poll(&pf, 1, 50);
    write(fds[1], "x", 1);
    int r1 = poll(&pf, 1, 50);
    close(fds[0]);
    close(fds[1]);
    CHECK(r0 == 0 && r1 == 1 && (pf.revents & POLLIN), "poll timeout + readiness");

    p = fork();
    if (p == 0) {
        setpgid(0, 0);
        for (;;)
            pause();
    }
    int spg = setpgid(p, p);
    usleep(10000);
    int gpg = getpgid(p);
    int kr = kill(-p, SIGTERM);
    CHECK(gpg == p && kr == 0 && waitpid(p, &st, 0) == p && WIFSIGNALED(st),
          "setpgid + kill(-pgrp)");
    if (gpg != p || kr != 0)
        printf("        setpgid=%d getpgid=%d (want %d) kill=%d errno=%d\n", spg, gpg, p, kr, errno);

    p = vfork();
    if (p == 0)
        _exit(7);
    CHECK(p > 0 && waitpid(p, &st, 0) == p && WEXITSTATUS(st) == 7, "vfork");
}

int main(int argc, char **argv)
{
    char buf[512];
    struct stat st;

    printf("Hello from %s (static glibc) on phpkernel! argc=%d\n", argv[0], argc);

    struct utsname u;
    CHECK(uname(&u) == 0, "uname");
    printf("        %s %s %s %s\n", u.sysname, u.nodename, u.release, u.machine);
    CHECK(getpid() > 1 && getppid() > 0, "getpid/getppid");
    CHECK(getenv("HOME") != NULL, "HOME in environment");

    struct timespec ts;
    CHECK(clock_gettime(CLOCK_MONOTONIC, &ts) == 0, "clock_gettime(MONOTONIC)");
    time_t now = time(NULL);
    CHECK(now > 1700000000, "time() is past 2023 (RTC)");
    printf("        %s", ctime(&now));

    vdso_tests();

    char *small = malloc(100);
    CHECK(small != NULL, "malloc(100) via brk");
    char *big = malloc(16 << 20);
    CHECK(big != NULL, "malloc(16 MiB) via mmap");
    if (big) {
        memset(big, 0x5a, 16 << 20);
        CHECK(big[(16 << 20) - 1] == 0x5a, "touch all of it");
        free(big);
    }
    void *m = mmap(NULL, 8192, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    CHECK(m != MAP_FAILED && ((char *)m)[4000] == 0, "anonymous mmap is zeroed");
    CHECK(munmap(m, 8192) == 0, "munmap");
    CHECK(deep(512) == 0, "stack grows on demand (2 MiB of recursion)");

    int fd = open("/etc/motd", O_RDONLY);
    CHECK(fd >= 0, "open /etc/motd");
    ssize_t n = read(fd, buf, sizeof buf - 1);
    CHECK(n > 0, "read /etc/motd");
    if (n > 0) {
        buf[n] = 0;
        printf("        %s", buf);
    }
    CHECK(lseek(fd, 8, SEEK_SET) == 8 && read(fd, buf, 10) == 10, "lseek + read");
    close(fd);

    FILE *f = fopen("/etc/motd-link", "r");
    CHECK(f && fgets(buf, sizeof buf, f), "fopen through a symlink");
    if (f)
        fclose(f);
    CHECK(open("/nope", O_RDONLY) < 0 && errno == ENOENT, "ENOENT for a missing file");
    {
        char rb[32] = {0};
        int w = open("/tmp/abitest.txt", O_CREAT | O_TRUNC | O_RDWR, 0644);
        int ok = w >= 0 && write(w, "hello ", 6) == 6 && write(w, "ramfs\n", 6) == 6;
        ok = ok && lseek(w, 0, SEEK_SET) == 0 && read(w, rb, sizeof rb) == 12 && memcmp(rb, "hello ramfs\n", 12) == 0;
        ok = ok && ftruncate(w, 5) == 0 && fstat(w, &st) == 0 && st.st_size == 5;
        close(w);
        ok = ok && mkdir("/tmp/d", 0755) == 0 && rename("/tmp/abitest.txt", "/tmp/d/f") == 0;
        ok = ok && stat("/tmp/d/f", &st) == 0 && st.st_size == 5 && access("/tmp/abitest.txt", F_OK) < 0;
        ok = ok && rename("/tmp/d", "/tmp/e") == 0 && stat("/tmp/e/f", &st) == 0;
        ok = ok && rmdir("/tmp/e") < 0 && errno == ENOTEMPTY;
        ok = ok && unlink("/tmp/e/f") == 0 && rmdir("/tmp/e") == 0;
        CHECK(ok, "create/write/truncate/rename/unlink in /tmp");
        CHECK(open("/proc/uptime", O_WRONLY) < 0 && errno == EACCES, "EACCES writing a /proc file");
    }
    CHECK(stat("/init", &st) == 0 && S_ISREG(st.st_mode) && st.st_size > 0, "stat /init");
    CHECK(stat("/bin/hello", &st) == 0 && S_ISREG(st.st_mode), "stat through /bin -> usr/bin");
    CHECK(lstat("/bin", &st) == 0 && S_ISLNK(st.st_mode), "lstat sees the symlink");
    n = readlink("/proc/self/exe", buf, sizeof buf - 1);
    CHECK(n > 0, "readlink /proc/self/exe");
    if (n > 0) {
        buf[n] = 0;
        printf("        -> %s\n", buf);
    }
    CHECK(chdir("/usr/bin") == 0 && getcwd(buf, sizeof buf) && strcmp(buf, "/usr/bin") == 0,
          "chdir + getcwd");
    CHECK(access("hello", X_OK) == 0, "relative path after chdir");
    CHECK(chdir("../..") == 0 && getcwd(buf, sizeof buf) && strcmp(buf, "/") == 0, "chdir ..");

    DIR *d = opendir("/");
    CHECK(d != NULL, "opendir /");
    if (d) {
        struct dirent *e;
        printf("        /:");
        while ((e = readdir(d)))
            printf(" %s", e->d_name);
        printf("\n");
        closedir(d);
    }

    unsigned char rnd[16] = {0};
    CHECK(getrandom(rnd, sizeof rnd, 0) == sizeof rnd, "getrandom");
    CHECK(isatty(0) && isatty(1), "stdin/stdout are a tty");
    fd = open("/dev/null", O_WRONLY);
    CHECK(fd >= 0 && write(fd, "x", 1) == 1, "write to /dev/null");
    close(fd);

    process_tests();
    fs_tests();

    printf("        colours:");
    for (int c = 0; c < 16; c++)
        printf("\033[%d;%dm %X \033[0m", c == 0 || c == 8 ? 97 : 30, (c < 8 ? 40 : 100) + c % 8, c);
    printf("\n        \033[1;32mbold green\033[0m \033[7mreverse\033[0m \033[38;5;208m256-colour\033[0m \033[38;2;80;160;255mtruecolour\033[0m \u2502\u2500\u2588\u2591 UTF-8\n");
    printf("%s%d failure(s)\033[0m\n\n", fails ? "\033[1;31m" : "\033[1;32m", fails);

    return fails;
}
