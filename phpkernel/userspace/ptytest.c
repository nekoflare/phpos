// ptytest: Unix98 pseudo-terminals (/dev/ptmx, /dev/pts/N) the way a
// terminal emulator uses them. Build: gcc -O2 ptytest.c -o ptytest
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <sys/wait.h>
#include <termios.h>
#include <unistd.h>

static int fails;
#define CHECK(c, what) do { if (c) printf("  ok    %s\n", what); \
    else { printf("  FAIL  %s (errno %d: %s)\n", what, errno, strerror(errno)); fails++; } } while (0)

// Read from the master until $want appears or it times out / ends.
static int drain(int m, char *buf, int cap, const char *want, int ms)
{
    int n = 0;
    buf[0] = 0;
    while (n < cap - 1) {
        struct pollfd p = { m, POLLIN, 0 };
        if (poll(&p, 1, ms) <= 0 || !(p.revents & POLLIN))
            break;
        int r = read(m, buf + n, cap - 1 - n);
        if (r <= 0)
            break;
        n += r;
        buf[n] = 0;
        if (want && strstr(buf, want))
            break;
    }
    return n;
}

static int openpty_pair(int *m, char *name)
{
    *m = posix_openpt(O_RDWR | O_NOCTTY);
    if (*m < 0)
        return -1;
    if (grantpt(*m) || unlockpt(*m))
        return -1;
    if (ptsname_r(*m, name, 64))
        return -1;
    return 0;
}

static void test_basic(void)
{
    int m;
    char name[64], buf[256];
    CHECK(openpty_pair(&m, name) == 0, "posix_openpt + grantpt + unlockpt + ptsname");
    printf("        slave is %s\n", name);
    struct stat st;
    CHECK(stat(name, &st) == 0 && S_ISCHR(st.st_mode) && major(st.st_rdev) == 136, "slave node is char 136:N");

    struct pollfd p = { m, POLLIN | POLLOUT, 0 };
    CHECK(poll(&p, 1, 0) == 1 && !(p.revents & POLLHUP), "master: no POLLHUP before the slave opens");

    int s = open(name, O_RDWR | O_NOCTTY);
    CHECK(s >= 0, "open slave");
    CHECK(isatty(s) && isatty(m), "isatty on both ends");
    char tn[64] = "";
    CHECK(ttyname_r(s, tn, sizeof tn) == 0 && strcmp(tn, name) == 0, "ttyname(slave)");

    CHECK(write(s, "hi\n", 3) == 3, "slave write");
    int n = drain(m, buf, sizeof buf, "\r\n", 500);
    CHECK(n == 4 && memcmp(buf, "hi\r\n", 4) == 0, "master reads ONLCR output");

    CHECK(write(m, "abc\n", 4) == 4, "master write");
    n = read(s, buf, sizeof buf);
    CHECK(n == 4 && memcmp(buf, "abc\n", 4) == 0, "slave reads a canonical line");
    n = drain(m, buf, sizeof buf, "\r\n", 500);
    CHECK(n == 5 && memcmp(buf, "abc\r\n", 5) == 0, "master sees the echo");

    // Line editing: erase and kill.
    write(m, "xy\x7fz\n", 5);
    n = read(s, buf, sizeof buf);
    CHECK(n == 3 && memcmp(buf, "xz\n", 3) == 0, "VERASE edits the line");
    drain(m, buf, sizeof buf, NULL, 100);

    struct termios t;
    CHECK(tcgetattr(s, &t) == 0, "tcgetattr");
    cfmakeraw(&t);
    CHECK(tcsetattr(s, TCSANOW, &t) == 0, "tcsetattr raw");
    write(m, "\r", 1);
    n = read(s, buf, 1);
    CHECK(n == 1 && buf[0] == '\r', "raw: CR passes through");
    p = (struct pollfd){ m, POLLIN, 0 };
    CHECK(poll(&p, 1, 50) == 0, "raw: no echo");
    write(s, "\n", 1);
    n = read(m, buf, sizeof buf);
    CHECK(n == 1 && buf[0] == '\n', "raw: no ONLCR");

    struct termios mt;
    CHECK(tcgetattr(m, &mt) == 0 && !(mt.c_lflag & ICANON), "termios via the master is the slave's");

    struct winsize ws = { 30, 100, 800, 600 }, ws2 = { 0 };
    CHECK(ioctl(m, TIOCSWINSZ, &ws) == 0 && ioctl(s, TIOCGWINSZ, &ws2) == 0
          && ws2.ws_row == 30 && ws2.ws_col == 100 && ws2.ws_xpixel == 800, "TIOCSWINSZ on master, TIOCGWINSZ on slave");

    int peer = ioctl(m, TIOCGPTPEER, O_RDWR | O_NOCTTY);
    CHECK(peer >= 0 && isatty(peer), "TIOCGPTPEER");
    if (peer >= 0)
        close(peer);

    close(s);
    p = (struct pollfd){ m, POLLIN, 0 };
    CHECK(poll(&p, 1, 100) == 1 && (p.revents & POLLHUP), "master: POLLHUP after the slave closes");
    CHECK(read(m, buf, 1) < 0 && errno == EIO, "master: EIO after the slave closes");
    close(m);
    CHECK(access(name, F_OK) < 0, "slave node is gone after the master closes");

    m = posix_openpt(O_RDWR | O_NOCTTY);
    char nm2[64];
    ptsname_r(m, nm2, sizeof nm2);
    CHECK(open(nm2, O_RDWR | O_NOCTTY) < 0 && errno == EIO, "locked slave: EIO");
    close(m);
}

// A shell on the pty, the way a terminal emulator starts one.
static pid_t spawn(int m, const char *name, char *const argv[])
{
    pid_t pid = fork();
    if (pid == 0) {
        setsid();
        int s = open(name, O_RDWR);        // acquires the controlling tty
        dup2(s, 0);
        dup2(s, 1);
        dup2(s, 2);
        if (s > 2)
            close(s);
        close(m);
        execv(argv[0], argv);
        _exit(127);
    }
    return pid;
}

static void test_session(void)
{
    int m, st;
    char name[64], buf[1024];
    openpty_pair(&m, name);

    char script[512];
    snprintf(script, sizeof script,
             "echo sum=$((6*7)); "
             "[ \"$(tty)\" = %s ] && echo tty-ok; "
             "[ \"$(cut -d' ' -f7 /proc/self/stat)\" = %d ] && echo nr-ok; "
             "[ \"$(cut -d' ' -f8 /proc/self/stat)\" = $$ ] || true; "
             "exec 3</dev/tty && echo devtty-ok",
             name, (136 << 8) | atoi(name + 9));
    char *sh[] = { "/bin/sh", "-c", script, NULL };
    pid_t pid = spawn(m, name, sh);
    int n = drain(m, buf, sizeof buf, "devtty-ok", 3000);
    (void)n;
    CHECK(strstr(buf, "sum=42") != NULL, "shell output arrives on the master");
    CHECK(strstr(buf, "tty-ok") != NULL, "tty(1) names the slave");
    CHECK(strstr(buf, "nr-ok") != NULL, "/proc/self/stat tty_nr");
    CHECK(strstr(buf, "devtty-ok") != NULL, "/dev/tty opens the controlling pty");
    waitpid(pid, &st, 0);
    CHECK(WIFEXITED(st) && WEXITSTATUS(st) == 0, "shell exits cleanly");
    drain(m, buf, sizeof buf, NULL, 50);
    CHECK(read(m, buf, 1) < 0 && errno == EIO, "master: EIO once the shell is gone");
    close(m);

    // ^C from the master kills the foreground job.
    openpty_pair(&m, name);
    char *sl[] = { "/bin/sleep", "10", NULL };
    pid = spawn(m, name, sl);
    usleep(200000);
    write(m, "\x03", 1);
    waitpid(pid, &st, 0);
    CHECK(WIFSIGNALED(st) && WTERMSIG(st) == SIGINT, "^C sends SIGINT to the foreground group");
    close(m);

    // Closing the master hangs up the session.
    openpty_pair(&m, name);
    pid = spawn(m, name, sl);
    usleep(200000);
    close(m);
    waitpid(pid, &st, 0);
    CHECK(WIFSIGNALED(st) && WTERMSIG(st) == SIGHUP, "master close sends SIGHUP");

    // An interactive shell: job control and line input.
    openpty_pair(&m, name);
    char *ish[] = { "/bin/sh", "-i", NULL };
    pid = spawn(m, name, ish);
    drain(m, buf, sizeof buf, "# ", 2000);
    write(m, "echo $((1+2))zz\n", 16);
    drain(m, buf, sizeof buf, "3zz\r\n", 2000);
    CHECK(strstr(buf, "3zz\r\n") != NULL, "interactive shell runs a typed command");
    write(m, "exit\n", 5);
    waitpid(pid, &st, 0);
    CHECK(WIFEXITED(st), "interactive shell exits");
    close(m);

    int fd = open("/dev/tty", O_RDWR);
    pid = fork();
    if (pid == 0) {
        setsid();
        _exit(open("/dev/tty", O_RDWR) < 0 && errno == ENXIO ? 0 : 1);
    }
    waitpid(pid, &st, 0);
    CHECK(WIFEXITED(st) && WEXITSTATUS(st) == 0, "/dev/tty without a controlling tty: ENXIO");
    if (fd >= 0)
        close(fd);
}

int main(void)
{
    printf("ptytest:\n");
    test_basic();
    test_session();
    FILE *f = fopen("/proc/self/mountinfo", "r");
    char line[512];
    int dp = 0;
    while (f && fgets(line, sizeof line, f))
        if (strstr(line, " /dev/pts ") && strstr(line, " devpts "))
            dp = 1;
    if (f)
        fclose(f);
    CHECK(dp, "devpts listed at /dev/pts");
    printf("ptytest: %s (%d failures)\n", fails ? "FAILED" : "all passed", fails);
    return fails != 0;
}
