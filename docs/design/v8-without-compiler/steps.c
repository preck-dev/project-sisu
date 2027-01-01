// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// steps.so: loaded into Boa's measuring program or into V8's shell with LD_PRELOAD, it writes down
//  - at each `RESULT` line that the program prints: the clock, the processor time of the main thread and of the whole
//    process, and the page faults so far (so each step has its own);
//  - with STEPS_US=N: for each N microseconds of processor time of the main thread, where it is, by frame pointers.
// It needs no rights and no change of either program. The file STEPS_OUT is written through a shared mapping, so
// nothing is lost however the program ends. Words of 8 bytes:
//   1, clock ns, thread ns, process ns, minor faults, system time us of the thread, 12 words of text   a line
//   2, clock ns, weight, count, addresses...                                                          a sample
//   0                                                                                                 the end
// STEPS_OUT.maps is /proc/self/maps at the start.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <time.h>
#include <ucontext.h>
#include <unistd.h>

#define DEPTH 400
static uint64_t *data, limit;
static volatile uint64_t used;
static uintptr_t stack_end;
static timer_t timer;
static pid_t main_thread;

static uint64_t now(clockid_t clock) {
    struct timespec t;
    clock_gettime(clock, &t);
    return (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec;
}

static void mark(const char *text, size_t length) {
    int saved_length = length > 95 ? 95 : (int)length;
    struct rusage use;
    sigset_t all, old;
    if (!data) return;
    sigemptyset(&all);
    sigaddset(&all, SIGPROF);
    pthread_sigmask(SIG_BLOCK, &all, &old);
    if (used + 18 < limit) {
        uint64_t *at = data + used;
        getrusage(RUSAGE_THREAD, &use);
        at[1] = now(CLOCK_MONOTONIC);
        at[2] = now(CLOCK_THREAD_CPUTIME_ID);
        at[3] = now(CLOCK_PROCESS_CPUTIME_ID);
        at[4] = (uint64_t)use.ru_minflt;
        at[5] = (uint64_t)use.ru_stime.tv_sec * 1000000u + (uint64_t)use.ru_stime.tv_usec;
        memcpy(at + 6, text, (size_t)saved_length);
        at[0] = 1;
        used += 18;
    }
    pthread_sigmask(SIG_SETMASK, &old, NULL);
}

static void sample(int signal, siginfo_t *info, void *context) {
    const greg_t *regs = ((ucontext_t *)context)->uc_mcontext.gregs;
    uint64_t *at = data + used, count = 0;
    uintptr_t frame = (uintptr_t)regs[REG_RBP], low = (uintptr_t)regs[REG_RSP];
    (void)signal;
    if (used + DEPTH + 5 > limit) return;
    at[1] = now(CLOCK_MONOTONIC);
    at[2] = 1 + (uint64_t)(info->si_overrun > 0 ? info->si_overrun : 0);
    at[4 + count++] = (uint64_t)regs[REG_RIP];
    while (count < DEPTH && frame >= low && frame + 16 <= stack_end && !(frame & 7)) {
        const uintptr_t *words = (const uintptr_t *)frame;
        at[4 + count++] = words[1];
        if (words[0] <= frame) break;
        frame = words[0];
    }
    at[3] = count;
    at[0] = 2;
    used += 4 + count;
}

ssize_t write(int file, const void *text, size_t length) {
    if (file == 1 && length > 7 && !memcmp(text, "RESULT\t", 7)) mark(text, length);
    if (file == 1 && length > 7 && !memcmp(text, "ENGINE\t", 7)) mark(text, length);
    return syscall(SYS_write, file, text, length);
}

size_t fwrite(const void *text, size_t size, size_t number, FILE *file) {
    static size_t (*real)(const void *, size_t, size_t, FILE *);
    size_t length = size * number;
    if (!real) real = (size_t(*)(const void *, size_t, size_t, FILE *))dlsym(RTLD_NEXT, "fwrite");
    if (file == stdout && length > 7 && (!memcmp(text, "RESULT\t", 7) || !memcmp(text, "ENGINE\t", 7))) mark(text, length);
    return real(text, size, number, file);
}

__attribute__((constructor)) static void start(void) {
    const char *name = getenv("STEPS_OUT"), *period = getenv("STEPS_US");
    char path[4096], line[4096];
    int file;
    FILE *from, *to;
    if (!name) return;
    limit = (period ? 1u << 27 : 1u << 20);
    snprintf(path, sizeof path, "%s.maps", name);
    from = fopen("/proc/self/maps", "r");
    to = fopen(path, "w");
    while (from && to && fgets(line, sizeof line, from)) {
        unsigned long low, high;
        fputs(line, to);
        if (strstr(line, "[stack]") && sscanf(line, "%lx-%lx", &low, &high) == 2) stack_end = high;
    }
    if (from) fclose(from);
    if (to) fclose(to);
    file = open(name, O_RDWR | O_CREAT | O_TRUNC, 0644);
    if (file < 0 || ftruncate(file, (off_t)(limit * 8))) return;
    data = mmap(NULL, limit * 8, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_NORESERVE, file, 0);
    close(file);
    if (data == MAP_FAILED) { data = NULL; return; }
    unsetenv("LD_PRELOAD");
    unsetenv("STEPS_OUT");
    main_thread = (pid_t)syscall(SYS_gettid);
    if (period) {
        struct sigaction action = {0};
        struct sigevent event = {0};
        struct itimerspec every = {0};
        action.sa_sigaction = sample;
        action.sa_flags = SA_SIGINFO | SA_RESTART;
        sigaction(SIGPROF, &action, NULL);
        event.sigev_notify = SIGEV_THREAD_ID;
        event.sigev_signo = SIGPROF;
        event._sigev_un._tid = main_thread;
        timer_create(CLOCK_THREAD_CPUTIME_ID, &event, &timer);
        every.it_interval.tv_nsec = every.it_value.tv_nsec = atol(period) * 1000;
        timer_settime(timer, 0, &every, NULL);
    }
}
