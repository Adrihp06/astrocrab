/* Shared by the C runners of the readers study: arguments, timing, checksum of the result, JSON line.
 * Usage: runner FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE|-] [DUMP]   (HDU 0-based; OP header|full|center) */
#define _POSIX_C_SOURCE 200809L
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

typedef struct {
    const char *file, *op, *dump;
    int hdu, is64, reps, warmup, threads;
    long plane; /* -1 when not given */
} Args;

typedef struct {
    long nx, ny;
    int bitpix;
    void *pix; /* float or double array, NULL for header */
    long n;
    int native_region;
    char msg[512];
    int status; /* 0 ok, 1 error, 2 unsupported */
    int borrowed; /* pix belongs to the library: do not free it */
} Got;

static inline int64_t now_ns(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (int64_t)t.tv_sec * 1000000000LL + t.tv_nsec;
}

static Args parse(int argc, char **argv) {
    Args a = {0};
    if (argc < 8) {
        fprintf(stderr, "usage: %s FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE|-] [DUMP]\n", argv[0]);
        exit(2);
    }
    a.file = argv[1];
    a.hdu = atoi(argv[2]);
    a.op = argv[3];
    a.is64 = strcmp(argv[4], "f64") == 0;
    a.reps = atoi(argv[5]);
    a.warmup = atoi(argv[6]);
    a.threads = atoi(argv[7]);
    a.plane = (argc > 8 && strcmp(argv[8], "-") != 0) ? atol(argv[8]) : -1;
    a.dump = argc > 9 ? argv[9] : NULL;
    return a;
}

static void crop(long nx, long ny, long *x0, long *y0, long *w, long *h) {
    *w = nx < 256 ? nx : 256;
    *h = ny < 256 ? ny : 256;
    *x0 = (nx - *w) / 2;
    *y0 = (ny - *h) / 2;
}

/* cut the crop out of a whole image (used by libraries that cannot read a part) */
static void *cut_crop(const void *all, long nx, long ny, int is64) {
    long x0, y0, w, h;
    crop(nx, ny, &x0, &y0, &w, &h);
    size_t sz = is64 ? 8 : 4;
    char *out = malloc((size_t)w * h * sz);
    for (long y = 0; y < h; y++) memcpy(out + (size_t)y * w * sz, (const char *)all + ((size_t)(y0 + y) * nx + x0) * sz, (size_t)w * sz);
    return out;
}

static void report(const char *engine, const char *version, const Args *a, const Got *g, const int64_t *times, int nt) {
    if (g->status) {
        printf("{\"engine\":\"%s\",\"version\":\"%s\",\"status\":\"%s\",\"op\":\"%s\",\"msg\":\"", engine, version, g->status == 2 ? "unsupported" : "error", a->op);
        for (const char *p = g->msg; *p; p++) putchar(*p == '"' || *p == '\\' || *p == '\n' ? '\'' : *p);
        printf("\",\"times_ns\":[]}\n");
        return;
    }
    double sum = 0;
    long nan = 0;
    if (g->pix) {
        for (long i = 0; i < g->n; i++) {
            double v = a->is64 ? ((double *)g->pix)[i] : (double)((float *)g->pix)[i];
            if (v != v) nan++;
            else if (isfinite(v)) sum += v;
        }
        if (a->dump && strcmp(a->op, "header") != 0) {
            FILE *f = fopen(a->dump, "wb");
            if (f) { fwrite(g->pix, a->is64 ? 8 : 4, (size_t)g->n, f); fclose(f); }
        }
    }
    printf("{\"engine\":\"%s\",\"version\":\"%s\",\"status\":\"ok\",\"op\":\"%s\",\"nx\":%ld,\"ny\":%ld,\"bitpix\":%d,\"n\":%ld,\"nan\":%ld,\"sum\":%.10e,\"native_region\":%s,\"times_ns\":[",
           engine, version, a->op, g->nx, g->ny, g->bitpix, g->n, nan, sum, g->native_region ? "true" : "false");
    for (int i = 0; i < nt; i++) printf("%s%lld", i ? "," : "", (long long)times[i]);
    printf("]}\n");
}
