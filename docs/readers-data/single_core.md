
### s_f32_gzip2_lossless.fits.fz, whole image (one logical CPU, f32 physical values, load average 28.11)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 264.97 | 363.34 | 16.93 | 70.4 (3.2+67.2) |
| fits-well-rayon-1 | exact | 32 | 323.59 | 663.34 | 41.39 | 117.5 (3.2+114.3) |
| cfitsio | exact | 32 | 348.14 | 465.4 | 47.72 | 68.3 (3.8+64.5) |
| gnuastro-lib | exact | 32 | 377.1 | 721.7 | 52.93 | 79.4 (15.1+64.3) |
| cfitsio-debian | exact | 32 | 388.11 | 744.96 | 92.88 | 74.8 (10.6+64.2) |
| fitsio-pure | exact | 32 | 454.48 | 617.83 | 70.7 | 113.5 (48.7+64.8) |
| nom-tam-fits | exact | 32 | 848.04 | 1366.19 | 123.38 | 380.4 (339.9+40.5) |
| astropy | exact | 32 | 1281.82 | 2423.43 | 189.62 | 161.6 (51.4+110.2) |
| fitsio-py | exact | 32 | 1448.98 | 4026.62 | 259.42 | 126.0 (36.8+89.2) |
| astropy-nomemmap | exact | 32 | 1559.6 | 2585.11 | 491.75 | 161.7 (51.4+110.3) |

Not ranked in this case: fitsrs: error (panic); wcstools: unsupported (unsupported: tile-compressed image); astrogo-fitsio: unsupported (unsupported: tile-compressed images are not read (the HDU is a binary table for this library))

### s_f32_plain.fits, whole image (one logical CPU, f32 physical values, load average 3.24)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 19.43 | 22.13 | 0.27 | 67.3 (3.1+64.2) |
| astropy | exact | 32 | 20.15 | 21.09 | 0.24 | 179.2 (51.4+127.8) |
| fits-well-rayon-1 | exact | 32 | 20.24 | 23.49 | 0.48 | 68.2 (3.3+64.9) |
| fitsio-py | exact | 32 | 28.29 | 30.54 | 0.57 | 125.4 (36.6+88.8) |
| astropy-nomemmap | exact | 32 | 29.42 | 35.56 | 0.99 | 179.3 (51.2+128.1) |
| cfitsio-debian | exact | 32 | 32.12 | 116.37 | 0.65 | 74.6 (10.5+64.1) |
| cfitsio | exact | 32 | 32.13 | 36.23 | 1.52 | 68.0 (3.8+64.2) |
| gnuastro-lib | exact | 32 | 32.89 | 97.2 | 1.84 | 79.3 (15.0+64.3) |
| wcstools | exact | 32 | 37.12 | 40.25 | 0.63 | 130.0 (1.9+128.1) |
| fitsio-pure | exact | 32 | 48.66 | 54.6 | 1.28 | 131.0 (66.8+64.2) |
| astrogo-fitsio | exact | 32 | 56.41 | 69.19 | 3.01 | 196.6 (68.4+128.2) |
| fitsrs | exact | 32 | 91.75 | 96.62 | 1.26 | 67.0 (3.1+63.9) |
| nom-tam-fits | exact | 32 | 135.21 | 225.17 | 27.49 | 189.7 (59.0+130.7) |

### s_f32_rice_q4.fits.fz, whole image (one logical CPU, f32 physical values, load average 9.23)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 62.82 | 99.35 | 3.65 | 68.0 (3.2+64.8) |
| cfitsio | exact | 32 | 120.75 | 180.02 | 8.37 | 68.1 (3.8+64.3) |
| gnuastro-lib | exact | 32 | 121.12 | 140.15 | 7.32 | 79.5 (15.1+64.4) |
| cfitsio-debian | exact | 32 | 124.87 | 134.85 | 6.33 | 74.8 (10.5+64.3) |
| fits-well-rayon-1 | exact | 32 | 140.64 | 162.57 | 12.34 | 81.6 (3.5+78.1) |
| fitsio-pure | exact | 32 | 158.22 | 200.89 | 13.32 | 77.5 (12.6+64.9) |
| astropy | exact | 32 | 183.92 | 377.11 | 11.94 | 140.8 (51.4+89.4) |
| astropy-nomemmap | exact | 32 | 210.48 | 347.77 | 15.22 | 141.2 (51.4+89.8) |
| fitsio-py | exact | 32 | 351.15 | 434.53 | 13.3 | 126.0 (36.7+89.3) |
| nom-tam-fits | within 1 ulp | 32 | 381.13 | 533.85 | 56.7 | 295.3 (250.9+44.4) |

Not ranked in this case: fitsrs: unsupported (unsupported: the library returns stored numbers only (BSCALE=1, BZERO=0, BLANK=true)); wcstools: unsupported (unsupported: tile-compressed image); astrogo-fitsio: unsupported (unsupported: tile-compressed images are not read (the HDU is a binary table for this library))

### s_i16_bscale_blank.fits, whole image (one logical CPU, f32 physical values, load average 8.53)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 21.02 | 45.76 | 0.78 | 67.5 (3.2+64.3) |
| cfitsio | exact | 32 | 26.73 | 30.68 | 1.05 | 68.0 (3.8+64.2) |
| cfitsio-debian | exact | 32 | 27.12 | 31.59 | 1.15 | 74.6 (10.4+64.2) |
| gnuastro-lib | exact | 32 | 30.65 | 38.88 | 3.8 | 79.0 (15.0+64.0) |
| fitsio-pure | exact | 32 | 35.74 | 45.25 | 2.59 | 98.9 (35.1+63.8) |
| astropy-nomemmap | exact | 32 | 47.03 | 362.08 | 3.81 | 147.6 (51.3+96.3) |
| fits-well-rayon-1 | exact | 32 | 58.48 | 66.07 | 3.75 | 68.1 (3.2+64.9) |
| nom-tam-fits | exact | 32 | 481.21 | 614.52 | 63.78 | 236.1 (47.4+188.7) |

Not ranked in this case: astropy: error (ValueError: Cannot load a memory-mapped image: BZERO/BSCALE/BLANK header keywords present. Set memmap=False.); fitsio-py: different; fitsrs: unsupported (unsupported: the library returns stored numbers only (BSCALE=1.5, BZERO=250.25, BLANK=true)); wcstools: unsupported (unsupported: the library has no BLANK handling (BLANK=-32768)); astrogo-fitsio: unsupported (unsupported: the library returns stored numbers only (BSCALE, BZERO or BLANK in the header))

### s_i16_gzip1.fits.fz, whole image (one logical CPU, f32 physical values, load average 24.91)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 186.98 | 222.56 | 16.37 | 68.8 (3.2+65.6) |
| fits-well-rayon-1 | exact | 32 | 224.8 | 447.53 | 26.8 | 92.2 (3.2+89.0) |
| cfitsio | exact | 32 | 234.12 | 384.06 | 17.36 | 68.1 (3.8+64.3) |
| cfitsio-debian | exact | 32 | 285.25 | 380.34 | 14.51 | 74.9 (10.6+64.3) |
| fitsio-pure | exact | 32 | 294.36 | 488.65 | 52.7 | 88.1 (23.4+64.7) |
| gnuastro-lib | exact | 32 | 315.04 | 428.97 | 45.81 | 110.3 (15.0+95.3) |
| nom-tam-fits | exact | 32 | 657.67 | 991.82 | 88.66 | 317.3 (219.8+97.5) |
| astropy | exact | 32 | 662.94 | 1289.22 | 72.54 | 168.2 (51.4+116.8) |
| astropy-nomemmap | exact | 32 | 670.34 | 1460.71 | 151.3 | 148.0 (51.4+96.6) |
| fitsio-py | exact | 32 | 1036.18 | 1512.76 | 102.82 | 132.9 (36.8+96.1) |

Not ranked in this case: fitsrs: wrong size; wcstools: unsupported (unsupported: tile-compressed image); astrogo-fitsio: unsupported (unsupported: tile-compressed images are not read (the HDU is a binary table for this library))

### s_i16_plain.fits, whole image (one logical CPU, f32 physical values, load average 3.64)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 13.47 | 14.41 | 0.32 | 67.5 (3.1+64.4) |
| fits-well-rayon-1 | exact | 32 | 13.63 | 15.77 | 0.29 | 68.2 (3.3+64.9) |
| cfitsio | exact | 32 | 14.8 | 18.07 | 0.37 | 68.0 (3.8+64.2) |
| astropy | exact | 32 | 15.32 | 16.7 | 0.27 | 147.2 (51.2+96.0) |
| astropy-nomemmap | exact | 32 | 19.82 | 21.97 | 0.78 | 147.3 (51.2+96.1) |
| cfitsio-debian | exact | 32 | 20.13 | 22.03 | 0.53 | 74.7 (10.4+64.3) |
| wcstools | exact | 32 | 23.25 | 24.2 | 0.61 | 98.0 (1.9+96.1) |
| gnuastro-lib | exact | 32 | 26.81 | 27.95 | 0.25 | 110.1 (15.0+95.1) |
| fitsio-pure | exact | 32 | 29.39 | 31.4 | 0.46 | 99.0 (35.0+64.0) |
| fitsio-py | exact | 32 | 33.3 | 34.74 | 0.45 | 132.5 (36.6+95.9) |
| astrogo-fitsio | exact | 32 | 45.73 | 49.02 | 0.66 | 132.6 (36.3+96.3) |
| fitsrs | exact | 32 | 142.73 | 145.54 | 0.48 | 67.1 (3.1+64.0) |
| nom-tam-fits | exact | 32 | 168.66 | 222.8 | 30.23 | 237.9 (58.9+179.0) |

### s_i16_plain.fits.gz, whole image (one logical CPU, f32 physical values, load average 8.67)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 136.38 | 172.41 | 16.43 | 99.7 (35.6+64.1) |
| cfitsio-debian | exact | 32 | 136.78 | 159.92 | 3.32 | 106.3 (42.1+64.2) |
| cfitsio | exact | 32 | 139.02 | 179.4 | 13.52 | 99.9 (35.8+64.1) |
| gnuastro-lib | exact | 32 | 148.28 | 159.93 | 5.2 | 110.1 (45.8+64.3) |
| fitsio-pure | exact | 32 | 150.76 | 177.98 | 8.61 | 104.9 (59.5+45.4) |
| astropy-nomemmap | exact | 32 | 285.64 | 371.95 | 18.8 | 148.1 (52.1+96.0) |
| astropy | exact | 32 | 286.5 | 374.42 | 11.36 | 148.3 (52.1+96.2) |
| nom-tam-fits | exact | 32 | 366.72 | 588.84 | 55.62 | 239.2 (86.9+152.3) |
| fitsio-py | exact | 32 | 405.11 | 710.64 | 46.54 | 164.8 (68.6+96.2) |

Not ranked in this case: fitsrs: unsupported (unsupported: no .fits.gz in the API used (the gz module exists but the plain reader needs a seekable file)); wcstools: error (fitsrhead failed); astrogo-fitsio: unsupported (unsupported: no .fits.gz); fits-well-rayon-1: unsupported (unsupported: the library reads no .fits.gz (its documentation says to inflate first))

### s_i16_rice_rows.fits.fz, whole image (one logical CPU, f32 physical values, load average 10.26)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 66.07 | 82.61 | 6.64 | 68.3 (3.2+65.1) |
| cfitsio | exact | 32 | 104.31 | 125.21 | 6.36 | 68.1 (3.9+64.2) |
| fits-well-rayon-1 | exact | 32 | 113.69 | 154.12 | 12.53 | 87.1 (3.2+83.9) |
| fitsio-pure | exact | 32 | 123.28 | 175.05 | 15.01 | 83.1 (18.4+64.7) |
| cfitsio-debian | exact | 32 | 123.81 | 146.38 | 10.92 | 74.9 (10.6+64.3) |
| gnuastro-lib | exact | 32 | 135.15 | 199.43 | 16.98 | 110.3 (15.0+95.3) |
| astropy | exact | 32 | 136.91 | 217.9 | 8.62 | 162.8 (51.3+111.5) |
| astropy-nomemmap | exact | 32 | 187.34 | 991.98 | 59.02 | 147.6 (51.3+96.3) |
| fitsio-py | exact | 32 | 333.07 | 1050.84 | 38.85 | 132.8 (36.7+96.1) |
| nom-tam-fits | exact | 32 | 393.67 | 558.82 | 49.42 | 265.0 (154.0+111.0) |

Not ranked in this case: fitsrs: wrong size; wcstools: unsupported (unsupported: tile-compressed image); astrogo-fitsio: unsupported (unsupported: tile-compressed images are not read (the HDU is a binary table for this library))

### s_i16_rice_t128.fits.fz, whole image (one logical CPU, f32 physical values, load average 13.18)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 72.68 | 101.86 | 7.97 | 68.1 (3.1+65.0) |
| cfitsio-debian | exact | 32 | 132.19 | 205.29 | 14.16 | 76.4 (10.5+65.9) |
| cfitsio | exact | 32 | 146.39 | 169.07 | 13.83 | 70.1 (3.8+66.3) |
| gnuastro-lib | exact | 32 | 146.92 | 169.79 | 14.88 | 110.3 (14.9+95.4) |
| fitsio-pure | exact | 32 | 147.54 | 184.47 | 16.21 | 82.4 (18.2+64.2) |
| fits-well-rayon-1 | exact | 32 | 151.34 | 204.69 | 26.24 | 87.3 (3.3+84.0) |
| astropy | exact | 32 | 164.21 | 441.81 | 35.43 | 162.8 (51.2+111.6) |
| astropy-nomemmap | exact | 32 | 311.82 | 519.03 | 121.24 | 147.6 (51.3+96.3) |
| nom-tam-fits | exact | 32 | 370.21 | 579.58 | 35.82 | 304.6 (226.9+77.7) |
| fitsio-py | exact | 32 | 385.72 | 748.33 | 87.26 | 132.9 (36.8+96.1) |

Not ranked in this case: fitsrs: wrong size; wcstools: unsupported (unsupported: tile-compressed image); astrogo-fitsio: unsupported (unsupported: tile-compressed images are not read (the HDU is a binary table for this library))

### s_u16_bzero.fits, whole image (one logical CPU, f32 physical values, load average 9.59)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 16.92 | 24.51 | 1.91 | 67.3 (3.2+64.1) |
| cfitsio | exact | 32 | 22.42 | 41.23 | 2.88 | 67.9 (3.8+64.1) |
| cfitsio-debian | exact | 32 | 26.88 | 45.77 | 3.0 | 74.7 (10.5+64.2) |
| fitsio-pure | exact | 32 | 31.72 | 36.22 | 1.17 | 99.0 (35.0+64.0) |
| wcstools | exact | 32 | 32.37 | 40.33 | 4.15 | 97.9 (2.0+95.9) |
| gnuastro-lib | exact | 32 | 35.4 | 42.64 | 1.3 | 110.0 (15.0+95.0) |
| astropy-nomemmap | exact | 32 | 40.26 | 53.62 | 2.52 | 147.4 (51.2+96.2) |
| fits-well-rayon-1 | exact | 32 | 55.01 | 77.53 | 5.23 | 68.3 (3.2+65.1) |
| fitsio-py | exact | 32 | 66.98 | 110.31 | 8.18 | 132.5 (36.6+95.9) |
| nom-tam-fits | exact | 32 | 443.11 | 716.4 | 45.5 | 239.0 (59.0+180.0) |

Not ranked in this case: astropy: error (ValueError: Cannot load a memory-mapped image: BZERO/BSCALE/BLANK header keywords present. Set memmap=False.); fitsrs: unsupported (unsupported: the library returns stored numbers only (BSCALE=1, BZERO=32768, BLANK=false)); astrogo-fitsio: unsupported (unsupported: the library returns stored numbers only (BSCALE, BZERO or BLANK in the header))

### s_f32_plain.fits, central 256x256 (one logical CPU, f32 physical values, load average 14.15)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 0.29 | 0.35 | 0.01 |  |
| fits-well-rayon-1 | exact | 32 | 0.32 | 0.45 | 0.06 |  |
| cfitsio | exact | 32 | 0.78 | 1.02 | 0.07 |  |
| fitsio-py | exact | 32 | 0.91 | 1.16 | 0.09 |  |
| astropy | exact | 32 | 3.62 | 3.99 | 0.17 |  |
| astropy-nomemmap | exact | 32 | 4.97 | 5.88 | 0.21 |  |
| gnuastro-lib | exact | 32 | 51.84 | 66.68 | 4.39 |  |
| fitsio-pure | exact | 32 | 53.47 | 72.68 | 7.89 |  |

### s_i16_plain.fits, central 256x256 (one logical CPU, f32 physical values, load average 16.26)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 0.26 | 0.29 | 0.01 |  |
| fits-well-rayon-1 | exact | 32 | 0.26 | 0.44 | 0.04 |  |
| cfitsio | exact | 32 | 0.62 | 0.97 | 0.09 |  |
| fitsio-py | exact | 32 | 0.93 | 1.14 | 0.09 |  |
| astropy | exact | 32 | 3.68 | 4.81 | 0.5 |  |
| astropy-nomemmap | exact | 32 | 4.7 | 5.67 | 0.18 |  |
| fitsio-pure | exact | 32 | 21.99 | 25.11 | 0.64 |  |
| gnuastro-lib | exact | 32 | 34.58 | 43.66 | 1.04 |  |

### s_i16_rice_t128.fits.fz, central 256x256 (one logical CPU, f32 physical values, load average 15.25)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 0.37 | 0.47 | 0.05 |  |
| cfitsio | exact | 32 | 0.42 | 0.56 | 0.01 |  |
| fits-well-rayon-1 | exact | 32 | 0.69 | 0.81 | 0.03 |  |
| fitsio-py | exact | 32 | 1.43 | 1.89 | 0.1 |  |
| fitsio-pure | exact | 32 | 4.33 | 5.44 | 0.36 |  |
| astropy-nomemmap | exact | 32 | 4.35 | 5.25 | 0.23 |  |
| astropy | exact | 32 | 5.22 | 6.33 | 0.61 |  |
| gnuastro-lib | exact | 32 | 162.8 | 205.79 | 12.84 |  |
