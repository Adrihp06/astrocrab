/* Gnuastro 0.23 library: gal_fits_img_read_to_type (the function that every Gnuastro program uses to load an image).
 * Gnuastro reads through CFITSIO, so this is the CFITSIO family, not an independent engine. It has no part-of-an-image
 * read in its library, so `center` reads the whole image and the harness cuts the crop (native_region = false). */
#include "common.h"
#include <gnuastro/fits.h>
#include <gnuastro/data.h>
#include <gnuastro/type.h>

static gal_data_t *keep = NULL; /* the image of the last repetition stays alive until the next one: no extra copy is made */

static Got once(const Args *a) {
    Got g = {0};
    if (keep) { gal_data_free(keep); keep = NULL; }
    char hdu[32];
    snprintf(hdu, sizeof hdu, "%d", a->hdu);
    if (strcmp(a->op, "header") == 0) {
        size_t ndim = 0;
        size_t *dsize = gal_fits_img_info_dim((char *)a->file, hdu, &ndim, NULL);
        g.nx = dsize[ndim - 1];
        g.ny = ndim > 1 ? dsize[ndim - 2] : 1;
        g.bitpix = 0;
        free(dsize);
        return g;
    }
    gal_data_t *d = gal_fits_img_read_to_type((char *)a->file, hdu, a->is64 ? GAL_TYPE_FLOAT64 : GAL_TYPE_FLOAT32, (size_t)-1, 1, NULL);
    if (!d) { snprintf(g.msg, sizeof g.msg, "no data returned"); g.status = 1; return g; }
    g.nx = d->dsize[d->ndim - 1];
    g.ny = d->ndim > 1 ? d->dsize[d->ndim - 2] : 1;
    long plane_px = g.nx * g.ny;
    long plane = (d->ndim > 2 && a->plane >= 0) ? a->plane : 0;
    const char *base = (const char *)d->array + (size_t)plane * plane_px * (a->is64 ? 8 : 4);
    if (strcmp(a->op, "full") == 0) {
        g.n = plane_px;
        g.pix = (void *)base; /* used where it is: no copy */
        g.borrowed = 1;
        keep = d;
        return g;
    } else {
        long x0, y0, w, h;
        crop(g.nx, g.ny, &x0, &y0, &w, &h);
        g.n = w * h;
        g.pix = cut_crop(base, g.nx, g.ny, a->is64);
    }
    gal_data_free(d);
    return g;
}

int main(int argc, char **argv) {
    Args a = parse(argc, argv);
    int64_t *times = malloc(sizeof(int64_t) * (a.reps + 1));
    int nt = 0;
    Got last = {0};
    /* With READERS_DROP=1 charge no reader the cost of disposing of the
       previous result. Keep the original protocol for the 0.6.3 study. */
    const char *drop = getenv("READERS_DROP");
    int drop_previous = drop && drop[0] == '1';
    for (int i = 0; i < a.warmup + a.reps; i++) {
        if (drop_previous) {
            if (keep) { gal_data_free(keep); keep = NULL; }
            if (last.pix && !last.borrowed) free(last.pix);
            last.pix = NULL;
        }
        int64_t t0 = now_ns();
        Got g = once(&a);
        int64_t dt = now_ns() - t0;
        if (i >= a.warmup) times[nt++] = dt;
        if (last.pix && !last.borrowed) free(last.pix);
        last = g;
        if (g.status == 1 || g.status == 2) break;
    }
    last.native_region = 0;
    report("gnuastro-lib", "Gnuastro 0.23 libgnuastro.so.21 (Debian 0.23-2+b3)", &a, &last, times, nt);
    return 0;
}
