// ktrace: log a program's syscalls to the console (phpkernel syscall 1000).
#include <stdio.h>
#include <unistd.h>
#include <sys/syscall.h>
int main(int argc, char **argv)
{
    if (argc < 2) {
        fprintf(stderr, "usage: ktrace cmd [args...]\n");
        return 2;
    }
    syscall(1000, (long)getpid());
    execvp(argv[1], argv + 1);
    perror(argv[1]);
    return 127;
}
