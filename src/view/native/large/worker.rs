//! Only a few jobs may be in flight. Changing the viewport cancels stale
//! work at strip boundaries, even during a min/max scan.
use super::{Source, Stretch, egui, scale};
use crate::view::native::texture::Level;
use egui::{Color32, ColorImage};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};

pub(super) const TILE: usize = 256;
const RAW_PIXELS: usize = 4 << 20;
const QUEUE: usize = 16;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Display {
    pub how: Stretch,
    pub range: Option<[f32; 2]>,
    pub contrast: f64,
    pub invert: bool,
}

impl Display {
    pub fn grey(&self, map: scale::Mapping<'_>, v: f32) -> Option<u8> {
        map.grey(v).map(|g| if self.invert { 255 - g } else { g })
    }
}

// Top-left cell on the grid at this level. A one-cell apron on every
// internal edge supplies the adjacent texels for linear filtering.
#[derive(Clone, Copy, Eq, PartialEq, Debug, Ord, PartialOrd)]
pub(super) struct Key {
    pub x: usize,
    pub y: usize,
    pub step: usize,
}

impl Key {
    fn bounds(&self, [w, h]: [usize; 2]) -> [usize; 4] {
        let span = |a: usize, n: usize| (a.saturating_sub(1) * self.step, ((a + TILE + 1) * self.step).min(n));
        let ((x0, x1), (top, bottom)) = (span(self.x, w), span(self.y, h));
        [x0, x1, h - bottom, h - top]
    }
}

pub(super) struct Job {
    pub generation: u64,
    pub key: Option<Key>, // None requests the global finite range.
    pub display: Display,
    pub stats: scale::Stats,
}

pub(super) enum ResultData {
    Image(Key, ColorImage),
    Range(Option<[f32; 2]>),
}

pub(super) struct Worker {
    pub generation: Arc<AtomicU64>,
    pub send: SyncSender<Job>,
    pub receive: Receiver<(u64, Result<ResultData, String>)>,
}

impl Worker {
    pub fn new(source: Arc<Source>, ctx: egui::Context) -> Result<Self, String> {
        let (send, jobs) = mpsc::sync_channel::<Job>(QUEUE);
        let (done, receive) = mpsc::sync_channel(QUEUE);
        let generation = Arc::new(AtomicU64::new(0));
        let current = generation.clone();
        std::thread::Builder::new()
            .name("view-regions".into())
            .spawn(move || {
                let mut cache = Cache::default();
                while let Ok(job) = jobs.recv() {
                    let stale = || current.load(Ordering::Relaxed) != job.generation;
                    if stale() {
                        // The front end may have hit a full queue while
                        // replacing a view. Wake it to submit fresh work.
                        ctx.request_repaint();
                        continue;
                    }
                    let result = source
                        .check()
                        .and_then(|_| match job.key {
                            Some(key) => {
                                cache.tile(&source, key, &job, &stale).map(|image| ResultData::Image(key, image))
                            }
                            None => extrema(&source, &stale).map(ResultData::Range),
                        })
                        .and_then(|data| source.check().map(|_| data));
                    if !stale() {
                        if done.send((job.generation, result)).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                }
            })
            .map_err(|e| format!("Could not start FITS region reader: {e}"))?;
        Ok(Self { generation, send, receive })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
}

fn extrema(source: &Source, stale: &impl Fn() -> bool) -> Result<Option<[f32; 2]>, String> {
    let [w, h] = source.size;
    let mut buf = vec![];
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    source.strips(0..w, 0..h, |x, y| {
        if stale() {
            return Err("cancelled".into());
        }
        source.read(x, y, &mut buf)?;
        if let Some([a, b]) = scale::extrema(&buf) {
            lo = lo.min(a);
            hi = hi.max(b);
        }
        Ok(())
    })?;
    Ok((lo <= hi).then_some([lo, hi]))
}

#[derive(Default)]
struct Cache {
    recent: VecDeque<(Key, Vec<f32>)>,
    used: usize,
    strip: Vec<f32>,
}

impl Cache {
    fn raw(&mut self, source: &Source, key: Key) -> Result<&[f32], String> {
        if let Some(i) = self.recent.iter().position(|(k, _)| *k == key) {
            let pair = self.recent.remove(i).unwrap();
            self.recent.push_front(pair);
        } else {
            let [x0, x1, y0, y1] = key.bounds(source.size);
            let len = (x1 - x0) * (y1 - y0);
            while self.used + len > RAW_PIXELS {
                self.used -= self.recent.pop_back().unwrap().1.len();
            }
            let mut values = Vec::with_capacity(len);
            source.read(x0..x1, y0..y1, &mut values)?;
            self.used += values.len();
            self.recent.push_front((key, values));
        }
        Ok(&self.recent[0].1)
    }

    fn tile(&mut self, source: &Source, key: Key, job: &Job, stale: &impl Fn() -> bool) -> Result<ColorImage, String> {
        let [x0, x1, y0, y1] = key.bounds(source.size);
        let (w, h) = (x1 - x0, y1 - y0);
        let step = key.step;
        let display = job.display;
        let map = job.stats.mapping(display.how, display.range, display.contrast);
        if step <= 2 {
            let p = self.raw(source, key)?;
            return Ok(
                Level::at(1. / step as f64, 1, 1.).image(w, h, |k| display.grey(map, p[(h - 1 - k / w) * w + k % w]))
            );
        }
        // Match Level::image: stretch before area averaging. Blank samples
        // contribute transparent black, including in partial edge cells.
        let (nx, ny) = (w.div_ceil(step), h.div_ceil(step));
        let mut sums = vec![(0u64, 0u64); nx * ny];
        source.strips(x0..x1, y0..y1, |x, y| {
            if stale() {
                return Err("cancelled".into());
            }
            let left = x.start - x0;
            let width = x.len();
            let bottom = y.start;
            source.read(x, y, &mut self.strip)?;
            for (j, row) in self.strip.chunks_exact(width).enumerate() {
                let at = (y1 - 1 - bottom - j) / step * nx + left / step;
                // A storage boundary can cut a display cell. Finish this
                // partial cell before collecting complete groups of step.
                let first = (step - left % step).min(width);
                let groups = std::iter::once(&row[..first]).chain(row[first..].chunks(step));
                for ((sum, count), cell) in sums[at..].iter_mut().zip(groups) {
                    for &v in cell {
                        if let Some(g) = display.grey(map, v) {
                            *sum += u64::from(g);
                            *count += 1;
                        }
                    }
                }
            }
            Ok(())
        })?;
        let pixels = sums
            .into_iter()
            .enumerate()
            .map(|(i, (sum, count))| {
                let n = (step.min(w - i % nx * step) * step.min(h - i / nx * step)) as u64;
                let g = ((sum + n / 2) / n) as u8;
                let a = ((255 * count + n / 2) / n) as u8;
                Color32::from_rgba_premultiplied(g, g, g, a)
            })
            .collect();
        Ok(ColorImage::new([nx, ny], pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CHUNK, tests::cube};
    use super::*;

    #[test]
    fn tiles_match_the_eager_renderer_including_masks_partial_edges_and_aprons() {
        let (w, h) = (1031, 1079);
        let (file, _) = cube(w, h);
        let mut source = Source::new(file, 0, 1, super::super::Origin::open("site/sky.fits").unwrap()).unwrap();
        let expected = source.file.image(0).unwrap().region::<f32>(&[0..w, 0..h, 0..1, 0..1]).unwrap();
        assert!(source.pixel(1, 1).unwrap().is_nan());
        assert_eq!(source.pixel(2, 1).unwrap(), 5.5);
        assert_eq!(extrema(&source, &|| false).unwrap(), scale::extrema(&expected));
        assert!(extrema(&source, &|| true).is_err());
        let mut cache = Cache::default();
        for storage in [None, Some(super::super::Storage { x: 513, y: 509, cells: 513 * 509 * 2 })] {
            source.storage = storage;
            for step in [1, 2, 4, 8] {
                let display =
                    Display { how: Stretch::Asinh, range: Some([10., 100.]), contrast: 0.25, invert: step != 2 };
                let job = Job { generation: 0, key: None, display, stats: scale::Stats::new(&expected, w) };
                let map = job.stats.mapping(display.how, display.range, display.contrast);
                let reference = Level::at(1. / step as f64, 1, 1.)
                    .image(w, h, |k| display.grey(map, expected[(h - 1 - k / w) * w + k % w]));
                for y in (0..h.div_ceil(step)).step_by(TILE) {
                    for x in (0..w.div_ceil(step)).step_by(TILE) {
                        let key = Key { x, y, step };
                        let image = cache.tile(&source, key, &job, &|| false).unwrap();
                        for (j, row) in image.pixels().chunks_exact(image.width()).enumerate() {
                            let at = (y.saturating_sub(1) + j) * reference.width() + x.saturating_sub(1);
                            assert_eq!(row, &reference.pixels()[at..at + row.len()]);
                        }
                    }
                }
            }
            assert!(cache.strip.len() <= CHUNK);
        }
    }

    #[test]
    fn raw_cache_survives_recolouring_and_stays_within_budget() {
        let (file, reads) = cube(10000, 10000);
        let source = Source::new(file, 0, 1, super::super::Origin::open("site/sky.fits").unwrap()).unwrap();
        let mut cache = Cache::default();
        for i in 0..80 {
            let key = Key { x: i % 10 * TILE, y: i / 10 * TILE, step: 1 };
            cache.raw(&source, key).unwrap();
            let bytes = reads.load(Ordering::Relaxed);
            cache.raw(&source, key).unwrap();
            assert_eq!(reads.load(Ordering::Relaxed), bytes);
            assert!(cache.used <= RAW_PIXELS);
        }
        assert!(cache.recent.len() < 80);
    }
}
