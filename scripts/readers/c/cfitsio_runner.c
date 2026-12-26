/* CFITSIO (C, HEASARC): fits_read_img / fits_read_subset. Built twice: against our own -O3 libcfitsio.a, and against the
 * Debian shared library that Gnuastro uses (same version number, different build). */
#include "common.h"
#include "fitsio.h"

#ifndef ENGINE
#define ENGINE "cfitsio"
#endif

static Got once(const Args *a) {
    Got g = {0};
    g.native_region = 1;
    fitsfile *fp = NULL;
    int st = 0, hdutype = 0, bitpix = 0, naxis = 0, any = 0;
    long naxes[9] = {1, 1, 1, 1, 1, 1, 1, 1, 1};
#define FAIL(what)                                         \
    do {                                                   \
        char t[FLEN_ERRMSG] = "";                          \
        fits_get_errstatus(st, t);                         \
        snprintf(g.msg, sizeof g.msg, "%s: %s", what, t);  \
        g.status = 1;                                      \
        if (fp) { int s2 = 0; fits_close_file(fp, &s2); } \
        return g;                                          \
    } while (0)
    if (fits_open_file(&fp, a->file, READONLY, &st)) FAIL("open");
    if (fits_movabs_hdu(fp, a->hdu + 1, &hdutype, &st)) FAIL("move to HDU");
    if (hdutype != IMAGE_HDU) { snprintf(g.msg, sizeof g.msg, "not an image HDU"); g.status = 1; int s2 = 0; fits_close_file(fp, &s2); return g; }
    if (fits_get_img_param(fp, 9, &bitpix, &naxis, naxes, &st)) FAIL("image parameters");
    g.nx = naxes[0];
    g.ny = naxis > 1 ? naxes[1] : 1;
    g.bitpix = bitpix;
    if (strcmp(a->op, "check") == 0) {
        int dataok = 0, hduok = 0;
        if (fits_verify_chksum(fp, &dataok, &hduok, &st)) FAIL("verify checksum");
        snprintf(g.msg, sizeof g.msg, "%d,%d", dataok, hduok);
        g.status = 3; /* a result, reported by main */
        int s2 = 0; fits_close_file(fp, &s2);
        return g;
    }
    if (naxis < 1 || g.nx == 0 || g.ny == 0) { snprintf(g.msg, sizeof g.msg, "the HDU has no pixels (NAXIS=%d)", naxis); g.status = 1; int s2 = 0; fits_close_file(fp, &s2); return g; }
    if (strcmp(a->op, "header") != 0) {
        int type = a->is64 ? TDOUBLE : TFLOAT;
        float nanf = NAN;
        double nand = NAN;
        void *nul = a->is64 ? (void *)&nand : (void *)&nanf;
        long long first = 1;
        if (naxis > 2 && a->plane >= 0) first += (long long)a->plane * g.nx * g.ny;
        if (strcmp(a->op, "full") == 0) {
            g.n = g.nx * g.ny;
            g.pix = malloc((size_t)g.n * (a->is64 ? 8 : 4));
            if (fits_read_img(fp, type, first, g.n, nul, g.pix, &any, &st)) FAIL("read");
        } else {
            long x0, y0, w, h;
            crop(g.nx, g.ny, &x0, &y0, &w, &h);
            long fpix[9] = {x0 + 1, y0 + 1, 1, 1, 1, 1, 1, 1, 1}, lpix[9] = {x0 + w, y0 + h, 1, 1, 1, 1, 1, 1, 1}, inc[9] = {1, 1, 1, 1, 1, 1, 1, 1, 1};
            if (naxis > 2) { long p = a->plane >= 0 ? a->plane : 0; fpix[2] = lpix[2] = p + 1; }
            g.n = w * h;
            g.pix = malloc((size_t)g.n * (a->is64 ? 8 : 4));
            if (fits_read_subset(fp, type, fpix, lpix, inc, nul, g.pix, &any, &st)) FAIL("read subset");
        }
    }
    if (fits_close_file(fp, &st)) FAIL("close");
    return g;
}

int main(int argc, char **argv) {
    Args a = parse(argc, argv);
    int64_t *times = malloc(sizeof(int64_t) * (a.reps + 1));
    int nt = 0;
    Got last = {0};
    /* READERS_DROP=1: release the previous result BEFORE the next read starts (default: it stays alive until the next
       read has finished, like the Rust and Python runners). */
    const char *drop = getenv("READERS_DROP");
    int drop_previous = drop && drop[0] == '1';
    for (int i = 0; i < a.warmup + a.reps; i++) {
        if (drop_previous && last.pix && !last.borrowed) { free(last.pix); last.pix = NULL; }
        int64_t t0 = now_ns();
        Got g = once(&a);
        int64_t dt = now_ns() - t0;
        if (i >= a.warmup) times[nt++] = dt;
        if (last.pix && !last.borrowed) free(last.pix);
        last = g;
        if (g.status == 1 || g.status == 2) break;
    }
    float v;
    char ver[32];
    fits_get_version(&v);
    snprintf(ver, sizeof ver, "CFITSIO %.3f", v);
    if (last.status == 3) { /* checksum op: "data,hdu" with 1 = agrees, 0 = no keyword, -1 = disagrees */
        int d = 0, h = 0; sscanf(last.msg, "%d,%d", &d, &h);
        printf("{\"engine\":\"%s\",\"version\":\"%s\",\"status\":\"ok\",\"op\":\"check\",\"data\":%d,\"whole\":%d,\"times_ns\":[", ENGINE, ver, d, h);
        for (int i = 0; i < nt; i++) printf("%s%lld", i ? "," : "", (long long)times[i]);
        printf("]}\n");
        return 0;
    }
    report(ENGINE, ver, &a, &last, times, nt);
    return 0;
}
