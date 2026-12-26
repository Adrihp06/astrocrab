/* WCSTools 3.9.7 (SAO/TDC) own FITS reader: fitsrhead + fitsrimage + getvec. It reads plain (not tile-compressed) images
 * and returns STORED values scaled with BSCALE/BZERO by getvec; BLANK is not handled by the library. The extension is
 * chosen with "file,N" (N counts from 1 for the first extension, as in WCSTools). */
#include "common.h"
#include "fitsfile.h"
#include "fitshead.h"

static Got once(const Args *a) {
    Got g = {0};
    char name[2048];
    if (a->hdu > 0) snprintf(name, sizeof name, "%s,%d", a->file, a->hdu); else snprintf(name, sizeof name, "%s", a->file);
    int lhead = 0, nbhead = 0;
    char *header = fitsrhead(name, &lhead, &nbhead);
    if (!header) { snprintf(g.msg, sizeof g.msg, "fitsrhead failed"); g.status = 1; return g; }
    int bitpix = 0, nx = 0, ny = 1, naxis = 0;
    double bz = 0, bs = 1;
    char zim[8];
    hgeti4(header, "BITPIX", &bitpix);
    hgeti4(header, "NAXIS", &naxis);
    hgeti4(header, "NAXIS1", &nx);
    if (naxis > 1) hgeti4(header, "NAXIS2", &ny);
    if (!hgetr8(header, "BSCALE", &bs)) bs = 1;
    if (!hgetr8(header, "BZERO", &bz)) bz = 0;
    int blank = 0;
    int isblank = hgeti4(header, "BLANK", &blank);
    if (hgets(header, "ZIMAGE", 7, zim)) { snprintf(g.msg, sizeof g.msg, "unsupported: tile-compressed image"); g.status = 2; free(header); return g; }
    g.nx = nx; g.ny = ny; g.bitpix = bitpix;
    if (strcmp(a->op, "header") == 0) { free(header); return g; }
    if (isblank) { snprintf(g.msg, sizeof g.msg, "unsupported: the library has no BLANK handling (BLANK=%d)", blank); g.status = 2; free(header); return g; }
    if (naxis > 2) { snprintf(g.msg, sizeof g.msg, "unsupported: harness reads 2-D images only for this library"); g.status = 2; free(header); return g; }
    char *image = fitsrimage(name, nbhead, header);
    if (!image) { snprintf(g.msg, sizeof g.msg, "fitsrimage failed (damaged or truncated file, or unsupported)"); g.status = 1; free(header); return g; }
    long x0, y0, w, h;
    long rows0 = 0, rows = ny, cols0 = 0, cols = nx;
    if (strcmp(a->op, "center") == 0) { crop(nx, ny, &x0, &y0, &w, &h); rows0 = y0; rows = h; cols0 = x0; cols = w; }
    g.n = rows * cols;
    g.pix = malloc((size_t)g.n * (a->is64 ? 8 : 4));
    double *vec = malloc(sizeof(double) * cols);
    for (long y = 0; y < rows; y++) {
        getvec(image, bitpix, bz, bs, (int)((rows0 + y) * nx + cols0), (int)cols, vec);
        if (a->is64) memcpy((double *)g.pix + y * cols, vec, sizeof(double) * cols);
        else for (long x = 0; x < cols; x++) ((float *)g.pix)[y * cols + x] = (float)vec[x];
    }
    free(vec); free(image); free(header);
    g.native_region = 0;
    return g;
}

int main(int argc, char **argv) {
    Args a = parse(argc, argv);
    int64_t *times = malloc(sizeof(int64_t) * (a.reps + 1));
    int nt = 0;
    Got last = {0};
    for (int i = 0; i < a.warmup + a.reps; i++) {
        int64_t t0 = now_ns();
        Got g = once(&a);
        int64_t dt = now_ns() - t0;
        if (i >= a.warmup) times[nt++] = dt;
        if (last.pix) free(last.pix);
        last = g;
        if (g.status == 1 || g.status == 2) break;
    }
    last.native_region = 0;
    report("wcstools", "WCSTools 3.9.7 libwcs", &a, &last, times, nt);
    return 0;
}
