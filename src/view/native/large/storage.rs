//! Plan work in physical FITS tiles. A request for only one line may touch
//! a gigabyte of packed data. Keep cuts on storage tile boundaries so the
//! decompressor visits each tile only once per scan or preview.
use super::{CHUNK, Overview, SIDE, Source};
use std::ops::Range;

const MAX_TILE: usize = 1 << 20;
const PREVIEW: usize = 8 << 20;

#[derive(Clone, Copy)]
pub(super) struct Storage {
    pub(super) cells: usize,
    pub(super) x: usize,
    pub(super) y: usize,
}

impl Storage {
    pub(super) fn new(header: &crabfits::Header, shape: &[usize]) -> Result<Self, String> {
        let mut tile = Self { cells: 1, x: 1, y: 1 };
        for (i, &n) in shape.iter().enumerate() {
            let side = header
                .int(&format!("ZTILE{}", i + 1))
                .map_err(|e| e.to_string())?
                .map_or(if i == 0 { n } else { 1 }, |v| (v as usize).min(n.max(1)));
            match i {
                0 => tile.x = side,
                1 => tile.y = side,
                _ => (),
            }
            tile.cells = tile.cells.saturating_mul(side);
        }
        if tile.cells > MAX_TILE {
            return Err("A FITS compression tile exceeds 1048576 pixels. Unpack the file for region reads.".into());
        }
        if header.int("NAXIS1").map_err(|e| e.to_string())?.is_some_and(|n| n > 1 << 20) {
            return Err("The compression table row exceeds 1 MiB. Unpack the file for region reads.".into());
        }
        Ok(tile)
    }

    fn preview_size(self, [w, h]: [usize; 2]) -> [usize; 2] {
        let (cols, rows) = (w.div_ceil(self.x), h.div_ceil(self.y));
        let (mut nx, mut ny) = (w.min(SIDE), h.min(SIDE));
        // A regular grid visits at most one tile per sample, and never
        // more distinct tiles than there are in that dimension.
        while nx.min(cols) * ny.min(rows) > PREVIEW / self.cells {
            if nx.min(cols) >= ny.min(rows) {
                nx = nx.min(cols).div_ceil(2);
            } else {
                ny = ny.min(rows).div_ceil(2);
            }
        }
        [nx, ny]
    }

    pub(super) fn overview(self, source: &Source) -> Result<Overview, String> {
        let [w, h] = source.size;
        let [nx, ny] = self.preview_size(source.size);
        let samples = |n, len| (0..n).map(|i| (i, centre(i, n, len))).collect::<Vec<_>>();
        let (xs, ys) = (samples(nx, w), samples(ny, h));
        let mut pixels = vec![0.; nx * ny];
        let mut distribution = vec![];
        let mut tile = vec![];
        for yy in ys.chunk_by(|a, b| a.1 / self.y == b.1 / self.y) {
            let y = yy[0].1 / self.y * self.y;
            for xx in xs.chunk_by(|a, b| a.1 / self.x == b.1 / self.x) {
                let x = xx[0].1 / self.x * self.x;
                let end = (x + self.x).min(w);
                source.read(x..end, y..(y + self.y).min(h), &mut tile)?;
                for &(j, row) in yy {
                    for &(i, col) in xx {
                        pixels[j * nx + i] = tile[(row - y) * (end - x) + col - x];
                    }
                }
                // A coarse preview may have very few pixels. Retain a
                // denser sample from these same tiles for display levels.
                if nx * ny < 16_384 && (nx < w.min(SIDE) || ny < h.min(SIDE)) {
                    distribution.extend(tile.iter().step_by(33).take(SIDE * SIDE - distribution.len()));
                }
            }
        }
        source.check()?;
        Ok(Overview { width: nx, pixels, distribution })
    }
}

pub(super) fn centre(k: usize, n: usize, len: usize) -> usize {
    (((2 * k + 1) as u64 * len as u64) / (2 * n) as u64) as usize
}

impl Source {
    pub(super) fn strips(
        &self,
        x: Range<usize>,
        y: Range<usize>,
        mut visit: impl FnMut(Range<usize>, Range<usize>) -> Result<(), String>,
    ) -> Result<(), String> {
        let (dx, dy) = if let Some(t) = self.storage {
            let batch = (CHUNK / t.cells).max(1);
            let across = (x.end.div_ceil(t.x) - x.start / t.x).min(batch);
            (across * t.x, (batch / across) * t.y)
        } else {
            (CHUNK, (CHUNK / x.len()).max(1))
        };
        let mut bottom = y.start;
        while bottom < y.end {
            let top = (bottom + dy - self.storage.map_or(0, |t| bottom % t.y)).min(y.end);
            let mut left = x.start;
            while left < x.end {
                let right = (left + dx - self.storage.map_or(0, |t| left % t.x)).min(x.end);
                visit(left..right, bottom..top)?;
                left = right;
            }
            bottom = top;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Origin, tests::cube};
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn overview_and_scans_count_storage_pixels_even_for_one_panoramic_row() {
        let [w, h] = [262144, 1024];
        let (file, bytes) = cube(w, h);
        let mut source = Source::new(file, 0, 1, Origin::open("site/sky.fits").unwrap()).unwrap();
        // Exercise the identical planner over virtual uncompressed pixels,
        // keeping a count of the actual bytes requested from storage.
        source.storage = Some(Storage { x: 1024, y: 1024, cells: MAX_TILE });
        let before = bytes.load(Ordering::Relaxed);
        let preview = source.overview().unwrap();
        assert_eq!(preview.width, 8);
        assert!(preview.sample().0.len() > 200000);
        assert_eq!(bytes.load(Ordering::Relaxed) - before, 2 * PREVIEW);
        for (i, &v) in preview.pixels.iter().enumerate() {
            let at = centre(i / 8, SIDE, h) * w + centre(i % 8, 8, w);
            if at.is_multiple_of(251) {
                assert!(v.is_nan());
            } else {
                assert_eq!(v, 5. + 0.5 * (at % 251) as f32);
            }
        }
        let mut count = 0;
        source
            .strips(0..w, 27..28, |x, y| {
                assert_eq!(x, count * 1024..(count + 1) * 1024);
                assert_eq!(y, 27..28);
                count += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(count, 256);
    }

    #[test]
    fn compressed_cube_batches_include_all_planes_and_preserve_irregular_edges() {
        let (file, _) = cube(3517, 2503);
        let mut source = Source::new(file, 0, 1, Origin::open("site/sky.fits").unwrap()).unwrap();
        let tile = Storage { x: 113, y: 21, cells: 113 * 21 * 3 };
        source.storage = Some(tile);
        for width in [65, 1100, 3499] {
            let mut cells = 0;
            source
                .strips(17..17 + width, 7..2489, |x, y| {
                    let nx = x.end.div_ceil(tile.x) - x.start / tile.x;
                    let ny = y.end.div_ceil(tile.y) - y.start / tile.y;
                    assert!(nx * ny * tile.cells <= CHUNK);
                    assert!(x.start == 17 || x.start.is_multiple_of(tile.x));
                    assert!(y.start == 7 || y.start.is_multiple_of(tile.y));
                    cells += x.len() * y.len();
                    Ok(())
                })
                .unwrap();
            assert_eq!(cells, width * (2489 - 7));
        }
    }
}
