# crabfits

A fast reader of [FITS](https://fits.gsfc.nasa.gov/), the file format of astronomy, in safe Rust. It only reads.

```rust,no_run
# fn main() -> crabfits::Result<()> {
let fits = crabfits::open("image.fits.fz")?;            // .fits, .fits.fz, .fits.gz
let image = fits.first_image()?;
let pixels: Vec<f32> = image.read()?;                   // scale applied, NaN where there is no data
let corner: Vec<f32> = image.region(&[0..100, 0..50])?; // reads and unpacks only what it needs

let table = fits.table(fits.find("CATALOG").unwrap_or(1))?;
let ra: Vec<f64> = table.read("RA")?;

let (ra0, dec0) = fits.sky(0)?.to_sky(1024.0, 1024.0);
# Ok(()) }
```

## CPU support

In development after 0.6.3, the default `runtime-dispatch` feature lets
x86-64 builds use LZCNT for Rice residuals and AVX2 for linearly scaled
16-bit integers and restoring quantized images when the CPU supports them.
Both paths use the same Rust conversion code as the portable build.
Other targets use the portable code. Set `default-features = false` on
`crabfits` to build only that version. The thread count is independent of
this setting. Use `crabfits::open(path)?.threads(1)` for a single reader thread.

A cutout can be requested in a narrower integer type when every selected
value fits that type. Values outside the cutout no longer cause conversion
errors in compressed tiles. Codecs that require the full tile still decompress
it. External gzip files still have to be inflated in full when opened.
The decoder now reads consecutive gzip members from a file or pipe directly
into the growing output buffer. It checks every member, including the last
one. A corrupt trailer or a truncated stream fails the read.

## What it reads

- **Images** of every type and number of axes, whole or in part, into the type you ask for. An integer type is refused if a
  number does not fit: nothing is cut in silence.
- **Compressed images** with all the codecs of the standard: Rice, GZIP 1 and 2, HCOMPRESS (smoothing included), PLIO and none,
  with both kinds of dithering.
- **Tables**, binary (every type, cells of variable length) and ASCII.
- **Positions**, from pixel to sky and back, for TAN, SIN (WISE), SIP and TPV. Other projections are refused.
- **Checksums**, `HIERARCH` and `CONTINUE` keywords, files that come through a pipe, and your own source of bytes
  (an object store, for instance) with the `ReadAt` trait.

It does not write, and it does not read tables compressed with `fpack`, `NULL_PIXEL_MASK` or random groups. If you need
to write, or more projections, look at [fits-well](https://crates.io/crates/fits-well), which covers much more of the standard.

## Is it right?

939 files with every mix of codec, type, tile shape and dithering were written with CFITSIO 4.6 and Astropy 8, and read
whole and in random parts: 1,878 reads. In 1,870 every pixel is the same, to the last bit, as in CFITSIO (or in Astropy, for
the few files that CFITSIO cannot read). The other 8 are known:

- 6, in four 8-bit images packed with losses: a pixel comes out as 256. Here it is 255; Astropy gives 0, and CFITSIO an error.
- 2, in images with `BLANK` and a scale: here the pixel is NaN, and CFITSIO only does that if asked.

Earlier robustness checks read more than 350,000 deliberately damaged files, some with overflow checks enabled. A small set of these samples runs with the tests.

## Reading speed

The current [one-thread study](../docs/reader-latency.md) compares physical
float32 images, checks the restored pixels and reports medians, p95 and peak
memory. On the plain INT16 field crabfits and fits-well were within 3% of
each other. The gap was larger for compressed inputs. The development
reader uses Sirocco for gzip tiles and streams.

### Earlier measurements from 24 December

These historical timings used another input size, decoder and protocol.
Milliseconds to open and read an image of 8192 × 8192 into a new vector. Best of several, files already in memory, on a laptop
processor (Ryzen 7 7735U) that was also doing other work, on 24 December 2026. In bold, the best of each row and number of threads.

| | crabfits, 1 thread | fits-well 0.5, 1 thread | CFITSIO | Astropy | crabfits, 8 threads | fits-well, 8 threads |
|---|--:|--:|--:|--:|--:|--:|
| 16-bit, plain | **87** | 91 | 356 | 328 | **32** | 96 |
| 32-bit real, plain | 172 | **166** | 783 | 615 | **54** | 173 |
| Rice, 16-bit | **298** | 431 | 1750 | 1342 | **63** | 158 |
| Rice, real with dithering | **352** | 627 | 1860 | 1779 | **92** | 240 |
| GZIP 1, 16-bit | **429** | 596 | 1724 | 1047 | **98** | 205 |
| GZIP 2, real without loss | **1006** | 1321 | 4623 | 3603 | **218** | 557 |
| HCOMPRESS, 16-bit | **979** | 1384 | 4241 | 2664 | **179** | 366 |
| PLIO, mask | 121 | **104** | 460 | 1031 | **29** | 74 |
| 100 × 100 pixels of a Rice image | **1.5** | 5.8 | 17 | 14 | **0.5** | 1.7 |
| 3 columns of 3 million rows | **126** | 219 | 522 | 197 | **45** | 220 |

CFITSIO (through the Python package fitsio 1.4) and Astropy were used from Python and with their usual settings. `fits-well` was
used with its default features. These builds used `zlib-rs` for gzip. The time saved by reusing the output vector with `read_into` depends on the cost of allocating memory on the host.

The reader takes up to eight bytes of bits at a time and decodes several numbers per refill. HCOMPRESS reconstructs levels row by row. Workers take the next tile as they finish each one. The Rice and PLIO decoders can stop at the last requested pixel.

## Credits

The formats of the codecs follow CFITSIO (NASA/HEASARC) and the FITS standard: Rice and HCOMPRESS come from R. White (STScI), and PLIO from
D. Tody (NOAO). MIT license. It was made for [Astrocrab](https://github.com/Adrihp06/astrocrab).
