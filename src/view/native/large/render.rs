//! Texture coordinates are in the full detector grid. Draw the preview
//! only over missing tiles, so holes in finished tiles stay transparent.
use super::worker::{Display, Job, Key, ResultData, TILE, Worker};
use super::{Large, Stretch, View, egui, scale};
use crate::view::native::texture::Level;
use egui::{Color32, ColorImage, Pos2, Rect, TextureHandle};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{TryRecvError, TrySendError};
use std::time::{Duration, Instant};

const MAX_TILES: usize = 256;

fn visible(view: View, centre: (f64, f64), rect: Rect, [w, h]: [usize; 2], mut step: usize) -> Vec<Key> {
    let fits = |p: Pos2| view.to_fits(centre, (p.x as f64, p.y as f64));
    let ((x0, y1), (x1, y0)) = (fits(rect.min), fits(rect.max));
    loop {
        let span = |a: f64, b: f64, n: usize| {
            let from = (a.floor() as usize).min(n);
            let end = (b.ceil() as usize).min(n);
            if from >= end {
                return 0..0;
            }
            from / (step * TILE)..end.div_ceil(step * TILE)
        };
        let xs = span(x0 - 0.5, x1 - 0.5, w);
        let ys = span(h as f64 + 0.5 - y1, h as f64 + 0.5 - y0, h);
        if xs.len().saturating_mul(ys.len()) <= MAX_TILES {
            let mut keys = Vec::with_capacity(xs.len() * ys.len());
            for y in ys {
                for x in xs.clone() {
                    keys.push(Key { x: x * TILE, y: y * TILE, step });
                }
            }
            return keys;
        }
        step *= 2;
    }
}

#[derive(Default)]
pub(super) struct Renderer {
    worker: Option<Worker>,
    preview: Option<TextureHandle>,
    display: Option<(Display, Level)>,
    tiles: BTreeMap<Key, TextureHandle>,
    needed: Vec<Key>,
    pending: BTreeSet<Option<Key>>,
    scanning: bool,
    scanned: bool,
    generation: u64,
    pub(super) error: Option<String>,
    since: Option<Instant>,
}

impl Renderer {
    pub(super) fn ready(&self) -> bool {
        self.display.is_some() && self.since.is_none() && self.error.is_none()
    }

    fn cancel(&mut self, worker: &Worker) {
        self.generation += 1;
        worker.generation.store(self.generation, Ordering::Relaxed);
        self.pending.clear();
    }

    fn update(
        &mut self,
        worker: &Worker,
        ctx: &egui::Context,
        stats: &mut scale::Stats,
        keys: Vec<Key>,
        display: Display,
        level: Level,
    ) -> Result<(), String> {
        let settings = Some((display, level));
        let scanning = display.how == Stretch::MinMax && !self.scanned;
        let changed = self.display != settings;
        if changed || self.needed != keys {
            if !self.scanning || !scanning {
                self.cancel(worker);
            }
            if changed {
                self.preview = None;
                self.tiles.clear();
                self.display = settings;
            }
            self.scanning = scanning;
            self.needed = keys;
            self.since = Some(Instant::now());
            // Keep neighbouring tiles for backtracking without letting a
            // long drag grow the texture cache.
            let keep: BTreeSet<_> = self.needed.iter().copied().collect();
            let limit = (keep.len() + 32).min(MAX_TILES);
            let mut extra = self.tiles.len().saturating_sub(limit.saturating_sub(keep.len()));
            self.tiles.retain(|key, _| {
                if keep.contains(key) || extra == 0 {
                    true
                } else {
                    extra -= 1;
                    false
                }
            });
        }
        loop {
            let (generation, result) = match worker.receive.try_recv() {
                Ok(pair) => pair,
                Err(TryRecvError::Disconnected) => return Err("FITS region reader stopped".into()),
                Err(TryRecvError::Empty) => break,
            };
            if generation != self.generation {
                continue;
            }
            match result? {
                ResultData::Range(range) => {
                    stats.full = range;
                    self.scanned = true;
                    self.scanning = false;
                    self.preview = None;
                    self.pending.remove(&None);
                }
                ResultData::Image(key, image) => {
                    self.pending.remove(&Some(key));
                    let texture = ctx.load_texture("region", image, level.options());
                    self.tiles.insert(key, texture);
                }
            }
        }
        let mut request = |key| {
            if self.pending.contains(&key) {
                return Ok(true);
            }
            let job = Job { key, display, generation: self.generation, stats: stats.clone() };
            match worker.send.try_send(job) {
                Ok(()) => {
                    self.pending.insert(key);
                    Ok(true)
                }
                Err(TrySendError::Full(_)) => Ok(false),
                Err(TrySendError::Disconnected(_)) => Err("FITS region reader stopped".to_string()),
            }
        };
        if self.scanning {
            request(None)?;
        } else {
            for &key in &self.needed {
                if !self.tiles.contains_key(&key) && !request(Some(key))? {
                    break;
                }
            }
        }
        Ok(())
    }
}

impl Large {
    pub(in crate::view::native) fn ready(&self) -> bool {
        self.renderer.ready()
    }

    pub(in crate::view::native) fn status(&self) -> &str {
        if let Some(err) = &self.renderer.error {
            err
        } else if self.renderer.scanning {
            "Scanning min / max"
        } else if self.ready() {
            "Region reads"
        } else {
            "Preview · loading tiles"
        }
    }

    pub(super) fn paint(
        &mut self,
        painter: &egui::Painter,
        view: View,
        centre: (f64, f64),
        stats: &mut scale::Stats,
        display: Display,
        verbose: bool,
    ) {
        let ctx = painter.ctx();
        let size = self.source.size;
        let [w, h] = size;
        let level = Level::at(view.zoom, 1, ctx.pixels_per_point());
        let keys = visible(view, centre, painter.clip_rect(), size, level.step);
        let r = &mut self.renderer;
        let result = (|| {
            if r.error.is_some() {
                return Ok(());
            }
            let worker = match r.worker.take() {
                Some(worker) => worker,
                None => Worker::new(self.source.clone(), ctx.clone())?,
            };
            r.update(&worker, ctx, stats, keys, display, level)?;
            r.worker = Some(worker);
            Ok::<_, String>(())
        })();
        if let Err(why) = result {
            eprintln!("Region read failed: {why}");
            r.error = Some(why);
            ctx.request_repaint();
        }
        if r.error.is_some() {
            return;
        }
        let mut missing = r.scanning;
        for &Key { x, y, step } in &r.needed {
            let (x0, y0) = (x * step, y * step);
            let (x1, y1) = (((x + TILE) * step).min(w), ((y + TILE) * step).min(h));
            let position = |x: usize, y: usize| {
                let (sx, sy) = view.to_screen(centre, (x as f64 + 0.5, (h - y) as f64 + 0.5));
                Pos2::new(sx as f32, sy as f32)
            };
            let rect = Rect::from_min_max(position(x0, y0), position(x1, y1));
            let (tex, uv) = if let Some(tile) = r.tiles.get(&Key { x, y, step }) {
                let uv = |i: usize, j: usize| {
                    let u = (i - x.saturating_sub(1) * step) as f32;
                    let v = (j - y.saturating_sub(1) * step) as f32;
                    (egui::vec2(u, v) / step as f32 / tile.resolution_vec2()).to_pos2()
                };
                (tile.id(), Rect::from_min_max(uv(x0, y0), uv(x1, y1)))
            } else {
                missing = true;
                let preview = r.preview.get_or_insert_with(|| {
                    let o = &self.overview;
                    let map = stats.mapping(display.how, display.range, display.contrast);
                    let pixels = o
                        .pixels
                        .chunks_exact(o.width)
                        .rev()
                        .flatten()
                        .map(|&v| display.grey(map, v).map_or(Color32::TRANSPARENT, Color32::from_gray))
                        .collect();
                    let image = ColorImage::new([o.width, o.pixels.len() / o.width], pixels);
                    ctx.load_texture("region-preview", image, egui::TextureOptions::LINEAR)
                });
                let uv = |i: usize, j: usize| Pos2::new(i as f32 / w as f32, j as f32 / h as f32);
                (preview.id(), Rect::from_min_max(uv(x0, y0), uv(x1, y1)))
            };
            let mut mesh = egui::Mesh::with_texture(tex);
            mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
            painter.add(egui::Shape::mesh(mesh));
        }
        if missing {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else if let Some(start) = r.since.take() {
            if verbose {
                eprintln!(
                    "region view ready: {} tiles at step {} in {:.1} ms",
                    r.needed.len(),
                    r.needed.first().map_or(level.step, |k| k.step),
                    start.elapsed().as_secs_f64() * 1000.
                );
            }
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_work_to_intersecting_tiles_and_bound_the_queue() {
        let rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(768., 512.));
        let centre = (384., 256.);
        let view = View { cx: 384.5, cy: 9744.5, zoom: 1. };
        let keys = visible(view, centre, rect, [10000, 10000], 1);
        assert_eq!(keys.len(), 6);
        assert_eq!(keys[0], Key { x: 0, y: 0, step: 1 });
        assert_eq!(keys[5], Key { x: 512, y: 256, step: 1 });
        let away = View { cx: -500., ..view };
        assert!(visible(away, centre, rect, [10000, 10000], 1).is_empty());
        let huge = Rect::from_min_max(Pos2::ZERO, Pos2::new(20000., 20000.));
        let grid = visible(view, centre, huge, [10000, 10000], 1);
        assert!(grid.len() <= MAX_TILES);
        assert!(grid[0].step > 1);
    }
}
