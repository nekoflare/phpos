// evdump: print input events from an evdev node for a few seconds.
#include <fcntl.h>
#include <linux/input.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
int main(int argc, char **argv)
{
    int fd = open(argc > 1 ? argv[1] : "/dev/input/event1", O_RDONLY | O_NONBLOCK);
    if (fd < 0) { perror("open"); return 1; }
    int secs = argc > 2 ? atoi(argv[2]) : 5;
    time_t end = time(NULL) + secs;
    while (time(NULL) < end) {
        struct pollfd p = { fd, POLLIN, 0 };
        if (poll(&p, 1, 200) <= 0) continue;
        struct input_event e[16];
        ssize_t n = read(fd, e, sizeof e);
        for (int i = 0; i < n / (ssize_t)sizeof e[0]; i++)
            printf("type %d code %d value %d\n", e[i].type, e[i].code, e[i].value);
    }
    return 0;
}
