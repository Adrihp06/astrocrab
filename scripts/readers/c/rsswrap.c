/* Runs a command and reports the peak resident memory (KB) of THAT process tree member, plus user and system CPU.
 * Why it exists: ru_maxrss of a child is inherited from the process that forked it, so a big parent (a Python driver of
 * 35 MB) would put a floor under every number. This wrapper is tiny, so what it inherits is about 1 MB. */
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    pid_t p = fork();
    if (p == 0) { execvp(argv[1], argv + 1); _exit(127); }
    int st = 0;
    struct rusage ru;
    wait4(p, &st, 0, &ru);
    fprintf(stderr, "@@RSS %ld %ld.%06ld %ld.%06ld\n", ru.ru_maxrss, (long)ru.ru_utime.tv_sec, (long)ru.ru_utime.tv_usec, (long)ru.ru_stime.tv_sec, (long)ru.ru_stime.tv_usec);
    return WIFEXITED(st) ? WEXITSTATUS(st) : 1;
}
