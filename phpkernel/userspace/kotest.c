// kotest: exercises the kernel interfaces a Wayland compositor needs.
// Build: gcc -O2 -pthread kotest.c -o kotest
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/signalfd.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/timerfd.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static int fails;
#define CHECK(c, what) do { if (c) printf("  ok    %s\n", what); \
    else { printf("  FAIL  %s (errno %d: %s)\n", what, errno, strerror(errno)); fails++; } } while (0)

static int counter;
static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t cv = PTHREAD_COND_INITIALIZER;
static int ready;

static void *worker(void *arg)
{
    for (int i = 0; i < 100000; i++) {
        pthread_mutex_lock(&mu);
        counter++;
        pthread_mutex_unlock(&mu);
    }
    pthread_mutex_lock(&mu);
    ready++;
    pthread_cond_signal(&cv);
    pthread_mutex_unlock(&mu);
    return arg;
}

static void test_threads(void)
{
    pthread_t t[4];
    for (int i = 0; i < 4; i++)
        pthread_create(&t[i], NULL, worker, (void *)(long)i);
    pthread_mutex_lock(&mu);
    while (ready < 4)
        pthread_cond_wait(&cv, &mu);
    pthread_mutex_unlock(&mu);
    int ok = 1;
    for (int i = 0; i < 4; i++) {
        void *r;
        pthread_join(t[i], &r);
        if ((long)r != i)
            ok = 0;
    }
    CHECK(ok && counter == 400000, "4 threads, mutex + condvar + join");
    CHECK(getpid() == gettid(), "main thread tid == pid");
}

static void test_socketpair(void)
{
    int sv[2];
    CHECK(socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, sv) == 0, "socketpair");
    int p[2];
    pipe(p);
    write(p[1], "via-fd", 6);
    char data[] = "hello";
    struct iovec iov = { data, 5 };
    char cbuf[CMSG_SPACE(sizeof(int))];
    struct msghdr m = { 0 };
    m.msg_iov = &iov;
    m.msg_iovlen = 1;
    m.msg_control = cbuf;
    m.msg_controllen = sizeof cbuf;
    struct cmsghdr *c = CMSG_FIRSTHDR(&m);
    c->cmsg_level = SOL_SOCKET;
    c->cmsg_type = SCM_RIGHTS;
    c->cmsg_len = CMSG_LEN(sizeof(int));
    memcpy(CMSG_DATA(c), &p[0], sizeof(int));
    CHECK(sendmsg(sv[0], &m, 0) == 5, "sendmsg with SCM_RIGHTS");
    close(p[0]);
    char rb[16] = { 0 };
    struct iovec riov = { rb, sizeof rb };
    char rcbuf[CMSG_SPACE(sizeof(int) * 4)];
    struct msghdr rm = { 0 };
    rm.msg_iov = &riov;
    rm.msg_iovlen = 1;
    rm.msg_control = rcbuf;
    rm.msg_controllen = sizeof rcbuf;
    ssize_t n = recvmsg(sv[1], &rm, MSG_CMSG_CLOEXEC);
    struct cmsghdr *rc = CMSG_FIRSTHDR(&rm);
    int got = -1;
    if (rc && rc->cmsg_type == SCM_RIGHTS)
        memcpy(&got, CMSG_DATA(rc), sizeof(int));
    CHECK(n == 5 && memcmp(rb, "hello", 5) == 0, "recvmsg data");
    char fb[8] = { 0 };
    CHECK(got >= 0 && read(got, fb, 6) == 6 && memcmp(fb, "via-fd", 6) == 0, "received fd works");
    CHECK(got >= 0 && (fcntl(got, F_GETFD) & FD_CLOEXEC), "MSG_CMSG_CLOEXEC");
    struct ucred cr;
    socklen_t cl = sizeof cr;
    CHECK(getsockopt(sv[1], SOL_SOCKET, SO_PEERCRED, &cr, &cl) == 0 && cr.pid == getpid(), "SO_PEERCRED");
    struct pollfd pf = { sv[1], POLLIN, 0 };
    CHECK(poll(&pf, 1, 0) == 0, "poll: nothing to read");
    close(sv[0]);
    CHECK(poll(&pf, 1, 0) == 1 && (pf.revents & POLLHUP), "poll: POLLHUP after peer close");
    CHECK(read(sv[1], rb, 1) == 0, "read EOF after peer close");
    close(sv[1]);
    close(got);
    close(p[1]);
}

static void test_listen(void)
{
    unlink("/tmp/kotest.sock");
    int l = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);
    struct sockaddr_un a = { AF_UNIX, "/tmp/kotest.sock" };
    CHECK(bind(l, (void *)&a, sizeof a) == 0, "bind path");
    struct stat st;
    CHECK(stat("/tmp/kotest.sock", &st) == 0 && S_ISSOCK(st.st_mode), "socket inode");
    CHECK(listen(l, 8) == 0, "listen");
    CHECK(accept4(l, NULL, NULL, 0) < 0 && errno == EAGAIN, "accept: EAGAIN when empty");
    pid_t pid = fork();
    if (pid == 0) {
        int c = socket(AF_UNIX, SOCK_STREAM, 0);
        if (connect(c, (void *)&a, sizeof a) != 0)
            _exit(1);
        write(c, "ping", 4);
        char b[4];
        if (read(c, b, 4) != 4 || memcmp(b, "pong", 4))
            _exit(2);
        _exit(0);
    }
    int ep = epoll_create1(EPOLL_CLOEXEC);
    struct epoll_event ev = { EPOLLIN, { .u64 = 42 } };
    epoll_ctl(ep, EPOLL_CTL_ADD, l, &ev);
    struct epoll_event out[4];
    int n = epoll_wait(ep, out, 4, 5000);
    CHECK(n == 1 && out[0].data.u64 == 42, "epoll_wait on listener");
    int s = accept4(l, NULL, NULL, SOCK_CLOEXEC);
    CHECK(s >= 0, "accept4");
    ev.data.u64 = 7;
    epoll_ctl(ep, EPOLL_CTL_ADD, s, &ev);
    n = epoll_wait(ep, out, 4, 5000);
    char b[4];
    CHECK(n >= 1 && read(s, b, 4) == 4 && memcmp(b, "ping", 4) == 0, "server reads");
    write(s, "pong", 4);
    int st2;
    waitpid(pid, &st2, 0);
    CHECK(WIFEXITED(st2) && WEXITSTATUS(st2) == 0, "client round trip");
    close(s);
    close(l);
    close(ep);
}

static void test_fds(void)
{
    int e = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
    uint64_t v = 3;
    write(e, &v, 8);
    v = 4;
    write(e, &v, 8);
    v = 0;
    CHECK(read(e, &v, 8) == 8 && v == 7, "eventfd counts");
    CHECK(read(e, &v, 8) < 0 && errno == EAGAIN, "eventfd empty: EAGAIN");

    int t = timerfd_create(CLOCK_MONOTONIC, TFD_CLOEXEC);
    struct itimerspec its = { { 0, 20000000 }, { 0, 20000000 } };
    timerfd_settime(t, 0, &its, NULL);
    int ep = epoll_create1(0);
    struct epoll_event ev = { EPOLLIN, { .fd = t } };
    epoll_ctl(ep, EPOLL_CTL_ADD, t, &ev);
    ev.data.fd = e;
    epoll_ctl(ep, EPOLL_CTL_ADD, e, &ev);
    struct epoll_event out[2];
    struct timespec t0, t1;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    int n = epoll_wait(ep, out, 2, 2000);
    usleep(70000);
    uint64_t ticks = 0;
    read(t, &ticks, 8);
    clock_gettime(CLOCK_MONOTONIC, &t1);
    CHECK(n == 1 && out[0].data.fd == t && ticks >= 3, "timerfd periodic via epoll");

    sigset_t m;
    sigemptyset(&m);
    sigaddset(&m, SIGUSR1);
    sigprocmask(SIG_BLOCK, &m, NULL);
    int sf = signalfd(-1, &m, SFD_CLOEXEC | SFD_NONBLOCK);
    ev.data.fd = sf;
    epoll_ctl(ep, EPOLL_CTL_ADD, sf, &ev);
    kill(getpid(), SIGUSR1);
    n = epoll_wait(ep, out, 2, 1000);
    struct signalfd_siginfo si;
    CHECK(read(sf, &si, sizeof si) == sizeof si && si.ssi_signo == SIGUSR1, "signalfd");
    close(sf);
    close(t);
    close(e);
    close(ep);

    int mf = memfd_create("kotest", MFD_CLOEXEC | MFD_ALLOW_SEALING);
    CHECK(mf >= 0 && ftruncate(mf, 65536) == 0, "memfd_create + ftruncate");
    char *a = mmap(NULL, 65536, PROT_READ | PROT_WRITE, MAP_SHARED, mf, 0);
    char *b = mmap(NULL, 65536, PROT_READ | PROT_WRITE, MAP_SHARED, mf, 0);
    a[100] = 'x';
    CHECK(b[100] == 'x', "two MAP_SHARED views agree");
    pid_t pid = fork();
    if (pid == 0) {
        a[200] = 'y';
        _exit(0);
    }
    waitpid(pid, NULL, 0);
    CHECK(b[200] == 'y', "shared mapping across fork");
    char c;
    pread(mf, &c, 1, 200);
    CHECK(c == 'y', "pread sees mapped writes");
    char *r = mremap(a, 65536, 131072, MREMAP_MAYMOVE);
    CHECK(r != MAP_FAILED && r[100] == 'x', "mremap");
    close(mf);

    pid_t wp = fork();
    if (wp == 0)
        _exit(7);
    siginfo_t wi = { 0 };
    CHECK(waitid(P_PID, wp, &wi, WEXITED) == 0 && wi.si_pid == wp && wi.si_code == CLD_EXITED && wi.si_status == 7, "waitid");

    struct statx sx;
    CHECK(statx(AT_FDCWD, "/dev/null", 0, STATX_BASIC_STATS, &sx) == 0 && S_ISCHR(sx.stx_mode) && sx.stx_rdev_major == 1 && sx.stx_rdev_minor == 3, "statx");
}

struct drm_mode_card_res { uint64_t fb, crtc, conn, enc; uint32_t nfb, ncrtc, nconn, nenc, minw, maxw, minh, maxh; };
struct drm_mode_create_dumb { uint32_t h, w, bpp, flags, handle, pitch; uint64_t size; };
struct drm_mode_map_dumb { uint32_t handle, pad; uint64_t off; };

static void test_drm(void)
{
    int fd = open("/dev/dri/card0", O_RDWR | O_CLOEXEC | O_NONBLOCK | O_NOFOLLOW);
    CHECK(fd >= 0, "open /dev/dri/card0");
    if (fd < 0)
        return;
    struct drm_mode_card_res r = { 0 };
    CHECK(ioctl(fd, 0xC04064A0, &r) == 0 && r.ncrtc == 1 && r.nconn == 1, "DRM GETRESOURCES");
    struct drm_mode_create_dumb d = { 64, 64, 32, 0 };
    CHECK(ioctl(fd, 0xC02064B2, &d) == 0 && d.handle && d.pitch >= 256, "CREATE_DUMB");
    struct drm_mode_map_dumb md = { d.handle };
    CHECK(ioctl(fd, 0xC01064B3, &md) == 0, "MAP_DUMB");
    uint32_t *px = mmap(NULL, d.size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, md.off);
    CHECK(px != MAP_FAILED, "mmap dumb buffer");
    if (px != MAP_FAILED) {
        px[0] = 0x123456;
        CHECK(px[0] == 0x123456, "dumb buffer writable");
    }
    close(fd);
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("kotest: threads, sockets, epoll & friends\n");
    test_threads();
    test_socketpair();
    test_listen();
    test_fds();
    test_drm();
    printf(fails ? "%d failure(s)\n" : "all passed\n", fails);
    return fails != 0;
}
