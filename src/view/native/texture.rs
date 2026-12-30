//! Only the native display changes resolution. Pixel inspection, detection
//! and sky coordinates always use the original frame and the FITS transform.
use super::super::{Raster, footprints::Layer};
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, TextureOptions, epaint::Vertex};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Level {
    pub(super) step: usize,
    nearest: bool,
}

impl Level {
    /// Each texture cell at a reduced level spans at most one screen pixel.
    /// Use powers of two to avoid re-uploading a texture on every zoom step.
    pub(super) fn at(zoom: f64, bin: usize, pixels_per_point: f32) -> Self {
        let pitch = zoom * bin as f64 * f64::from(pixels_per_point);
        let mut step = 1;
        while step < 1024 && pitch * (2 * step) as f64 <= 1.0 {
            step *= 2;
        }
        Self { step, nearest: pitch >= 1.0 }
    }

    /// Intersect the sparse FITS spans with this tile, including the apron
    /// used by bilinear minification. Never allocate a full-field mask.
    fn tint(self, img: &mut ColorImage, layer: &Layer, r: Raster<'_>, left: usize, top: usize) {
        let w = img.width();
        let stride = self.step * r.bin;
        let mut mask = vec![0u8; img.pixels().len()];
        let bottom = r.h.saturating_sub((top + img.height()) * stride);
        let start = layer.spans.partition_point(|s| s[0] <= bottom);
        for &[y, x, x2, i] in &layer.spans[start..] {
            if y > r.h - top * stride {
                break;
            }
            let col = ((x - 1) / stride).max(left);
            let end = ((x2 - 1) / stride + 1).min(left + w);
            if col >= end {
                continue;
            }
            let at = ((r.h - y) / stride - top) * w;
            let sign = if layer.regions[i].score > 0. { 1 } else { 2 };
            for cell in &mut mask[at + col - left..at + end - left] {
                *cell |= sign;
            }
        }
        for (c, m) in img.pixels_mut().iter_mut().zip(mask) {
            let (r, g, b) = match m {
                1 => (252, 136, 56),
                2 => (24, 204, 242),
                3 => (198, 113, 237),
                _ => continue,
            };
            let v = u16::from(c.r());
            let mix = |a: u16| ((v * 5 + a * 4) / 9) as u8;
            *c = Color32::from_rgb(mix(r), mix(g), mix(b));
        }
    }

    pub(super) fn options(self) -> TextureOptions {
        if self.nearest { TextureOptions::NEAREST } else { TextureOptions::LINEAR }
    }

    /// Clip the last, partial cells rather than stretching them across the
    /// field. A detector coordinate stays in the same position at every level.
    #[cfg(test)]
    pub(super) fn uv(self, width: usize, height: usize) -> Rect {
        let end = |n: usize| n as f32 / (n.div_ceil(self.step) * self.step) as f32;
        Rect::from_min_max(Pos2::ZERO, Pos2::new(end(width), end(height)))
    }

    /// Area average after the stretch. Count every sample in the footprint.
    /// Missing ones contribute transparent black, as at native resolution.
    pub(super) fn image(self, width: usize, height: usize, grey: impl Fn(usize) -> Option<u8>) -> ColorImage {
        let step = self.step;
        if step == 1 {
            let pixels =
                (0..width * height).map(|k| grey(k).map_or(Color32::TRANSPARENT, Color32::from_gray)).collect();
            return ColorImage::new([width, height], pixels);
        }
        let (w, h) = (width.div_ceil(step), height.div_ceil(step));
        let mut colours = Vec::with_capacity(w * h);
        for y in (0..height).step_by(step) {
            let bottom = (y + step).min(height);
            for x in (0..width).step_by(step) {
                let right = (x + step).min(width);
                let mut sum = 0u64;
                let mut count = 0u32;
                for row in y..bottom {
                    for i in row * width + x..row * width + right {
                        if let Some(value) = grey(i) {
                            sum += u64::from(value);
                            count += 1;
                        }
                    }
                }
                let n = ((right - x) * (bottom - y)) as u32;
                let g = ((sum + u64::from(n / 2)) / u64::from(n)) as u8;
                let a = ((255 * count + n / 2) / n) as u8;
                colours.push(Color32::from_rgba_premultiplied(g, g, g, a));
            }
        }
        ColorImage::new([w, h], colours)
    }
}

// A tile holds at most 512² output cells plus a one-cell apron. Its key is
// the upper left cell on the dyadic grid, not a viewport-dependent offset.
const SIDE: usize = 512;
type Key = (usize, usize);

#[derive(Default)]
pub(super) struct Tiles {
    level: Option<Level>,
    gap: Option<Color32>,
    textures: BTreeMap<Key, egui::TextureHandle>,
}

pub(super) struct Field<'a> {
    pub raster: Raster<'a>,
    pub invert: bool,
    pub diffuse: Option<&'a Layer>,
}

impl Field<'_> {
    fn tile(&self, level: Level, x: usize, y: usize) -> ColorImage {
        let r = self.raster;
        let (w, h) = r.size();
        let left = x.saturating_sub(1);
        let top = y.saturating_sub(1);
        let width = ((x + SIDE + 1) * level.step).min(w) - left * level.step;
        let height = ((y + SIDE + 1) * level.step).min(h) - top * level.step;
        let mut image = level.image(width, height, |k| {
            let v = r.sample(left * level.step + k % width, top * level.step + k / width)?;
            Some(if self.invert { 255 - v } else { v })
        });
        if let Some(layer) = self.diffuse {
            level.tint(&mut image, layer, r, left, top);
        }
        image
    }
}

// Clip both an unwarped field and the WCS blink triangles. Interpolating
// both coordinates at a cut retains the verified piecewise linear mapping.
fn clip(mut polygon: Vec<Vertex>, bounds: Rect, screen: bool) -> Vec<Vertex> {
    for axis in 0..2 {
        let coord = |p: Vertex| if screen { p.pos[axis] } else { p.uv[axis] };
        for (edge, lower) in [(bounds.min[axis], true), (bounds.max[axis], false)] {
            let Some(mut a) = polygon.last().copied() else { return polygon };
            let inside = |v: Vertex| if lower { coord(v) >= edge } else { coord(v) <= edge };
            if polygon.iter().copied().all(inside) {
                continue;
            }
            let mut output = Vec::with_capacity(polygon.len() + 1);
            for b in polygon {
                if inside(a) != inside(b) {
                    let t = (edge - coord(a)) / (coord(b) - coord(a));
                    output.push(Vertex { pos: a.pos.lerp(b.pos, t), uv: a.uv.lerp(b.uv, t), color: Color32::WHITE });
                }
                if inside(b) {
                    output.push(b);
                }
                a = b;
            }
            polygon = output;
        }
    }
    polygon
}

fn split(triangle: Vec<Vertex>, clip_rect: Rect, pieces: &mut BTreeMap<Key, egui::Mesh>) {
    let polygon = clip(triangle, clip_rect, true);
    if polygon.len() < 3 {
        return;
    }
    let mut bounds = Rect::NOTHING;
    for v in &polygon {
        bounds.extend_with(v.uv);
    }
    let start = |p: f32| p.floor() as usize / SIDE * SIDE;
    for y in (start(bounds.min.y)..bounds.max.y.ceil() as usize).step_by(SIDE) {
        for x in (start(bounds.min.x)..bounds.max.x.ceil() as usize).step_by(SIDE) {
            let r = Rect::from_min_size(Pos2::new(x as f32, y as f32), egui::Vec2::splat(SIDE as f32));
            let part = clip(polygon.clone(), r, false);
            if part.len() < 3 {
                continue;
            }
            let mesh = pieces.entry((x, y)).or_default();
            let start = mesh.vertices.len() as u32;
            for k in 2..part.len() as u32 {
                mesh.indices.extend([start, start + k - 1, start + k]);
            }
            mesh.vertices.extend(part);
        }
    }
}

impl Tiles {
    pub(super) fn comparison() -> Self {
        Self { gap: Some(Color32::from_rgb(27, 39, 58)), ..Self::default() }
    }

    pub(super) fn clear(&mut self) {
        self.textures.clear();
    }

    /// Geometry is in FITS pixel coordinates, UVs cover the *exact* extent
    /// of the input including the shorter bottom and right cells.
    pub(super) fn paint(
        &mut self,
        painter: &egui::Painter,
        field: Field<'_>,
        view: super::View,
        centre: (f64, f64),
        vertices: &[((f64, f64), Pos2)],
        indices: &[u32],
    ) {
        let r = field.raster;
        let level = Level::at(view.zoom, r.bin, painter.ctx().pixels_per_point());
        if self.level != Some(level) {
            self.clear();
            self.level = Some(level);
        }
        let mut pieces = BTreeMap::new();
        let scale = egui::vec2(r.w as f32, r.h as f32) / ((r.bin * level.step) as f32);
        let vertex = |i: u32| {
            let (xy, uv) = vertices[i as usize];
            let (x, y) = view.to_screen(centre, xy);
            Vertex { pos: Pos2::new(x as f32, y as f32), uv: (uv.to_vec2() * scale).to_pos2(), color: Color32::WHITE }
        };
        let rect = painter.clip_rect();
        for tri in indices.as_chunks::<3>().0 {
            let a = vertex(tri[0]);
            let b = vertex(tri[1]);
            let c = vertex(tri[2]);
            let mut bounds = Rect::from_two_pos(a.pos, b.pos);
            bounds.extend_with(c.pos);
            if bounds.intersects(rect) {
                split(vec![a, b, c], rect, &mut pieces);
            }
        }
        self.textures.retain(|key, _| pieces.contains_key(key));
        for ((x, y), mut mesh) in pieces {
            let tile = self.textures.entry((x, y)).or_insert_with(|| {
                let mut image = field.tile(level, x, y);
                if let Some(gap) = self.gap {
                    // Fill the missing fraction once, before applying the blend opacity.
                    for px in image.pixels_mut() {
                        if px.a() < 255 {
                            let mix = |a: u8, b: u8| {
                                a.saturating_add(((u16::from(b) * u16::from(255 - px.a()) + 127) / 255) as u8)
                            };
                            *px = Color32::from_rgb(mix(px.r(), gap.r()), mix(px.g(), gap.g()), mix(px.b(), gap.b()));
                        }
                    }
                }
                painter.ctx().load_texture(format!("frame-{x}-{y}"), image, level.options())
            });
            let start = Pos2::new(x.saturating_sub(1) as f32, y.saturating_sub(1) as f32);
            for v in &mut mesh.vertices {
                v.uv = ((v.uv - start) / tile.resolution_vec2()).to_pos2();
            }
            mesh.texture_id = tile.id();
            painter.add(egui::Shape::mesh(mesh));
        }
    }
}

#[cfg(test)]
mod tile_tests {
    use super::*;
    use crate::view::scale::{CONTRAST, Stats, Stretch};

    #[test]
    fn neighbouring_tiles_share_a_border_and_the_final_sample_is_not_padded() {
        let p: Vec<_> = (0..2051 * 3).map(|i| (i % 251) as f32).collect();
        let stats = Stats::new(&p, 2051);
        let map = stats.mapping(Stretch::Linear, Some([0., 255.]), CONTRAST);
        let f = Field { raster: Raster { pixels: &p, w: 2051, h: 3, bin: 1, map }, invert: false, diffuse: None };
        let native = Level::at(0.5, 1, 2.);
        let first = f.tile(native, 0, 0);
        let second = f.tile(native, 512, 0);
        assert!(native.nearest);
        assert_eq!(first.pixels()[512], second.pixels()[1]);
        assert_eq!(first.pixels()[511], second.pixels()[0]);
        assert_ne!(second.pixels()[0], second.pixels()[1]);
        let last = f.tile(native, 2048, 0);
        assert_eq!(last.resolution(), [4, 3]);
        assert_eq!(last.pixels().last().unwrap().r(), p[2050] as u8);
        let half = f.tile(Level::at(0.5, 1, 1.), 1024, 0);
        assert_eq!(half.resolution(), [3, 2]);
        assert_eq!(half.pixels().last().unwrap().r(), p[2050] as u8);
    }

    #[test]
    fn only_a_visible_region_of_a_large_field_is_uploaded() {
        let v = |x, y| Vertex { pos: Pos2::new(x, y), uv: Pos2::new(x, y), color: Color32::WHITE };
        let screen = Rect::from_min_max(Pos2::new(2047., 903.), Pos2::new(2069., 926.));
        let mut meshes = BTreeMap::new();
        split(vec![v(0., 0.), v(4096., 0.), v(4096., 4112.)], screen, &mut meshes);
        assert_eq!(meshes.keys().copied().collect::<Vec<_>>(), [(1536, 512), (2048, 512)]);
        for mesh in meshes.values() {
            assert!(mesh.vertices.iter().all(|v| v.uv == v.pos && screen.expand(0.001).contains(v.pos)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_tracks_physical_pixels_and_the_existing_display_bin() {
        for (zoom, bin, dpi, step) in [
            (0.17, 1, 1.0, 4),
            (0.17, 2, 1.0, 2),
            (0.17, 2, 2.0, 1),
            (0.51, 1, 1.0, 1),
            (0.5, 1, 1.0, 2),
            (0.001, 1, 1.0, 512),
            (1.0, 1, 1.0, 1),
            (45.0, 1, 1.0, 1),
        ] {
            let level = Level::at(zoom, bin, dpi);
            assert_eq!(level.step, step);
            assert_eq!(level.nearest, zoom * bin as f64 * f64::from(dpi) >= 1.0);
        }
    }

    #[test]
    fn the_edge_has_its_true_extent_and_a_mask_is_never_an_opaque_zero() {
        let cells = [Some(255), None, Some(10), Some(1), Some(0), Some(30), None, None, Some(199)];
        let level = Level::at(0.5, 1, 1.0);
        let im = level.image(3, 3, |i| cells[i]);
        assert_eq!(im.resolution(), [2, 2]);
        assert_eq!(im.pixels()[0].to_array(), [64, 64, 64, 191]);
        assert_eq!(im.pixels()[1], Color32::from_gray(20));
        assert_eq!(im.pixels()[2], Color32::TRANSPARENT);
        assert_eq!(im.pixels()[3], Color32::from_gray(199));
        assert_eq!(level.uv(3, 3).max, Pos2::new(0.75, 0.75));
        let full = Level::at(1.0, 1, 1.0).image(3, 3, |i| cells[i]);
        for (&c, &v) in full.pixels().iter().zip(&cells) {
            assert_eq!(c, v.map_or(Color32::TRANSPARENT, Color32::from_gray));
        }
    }

    #[test]
    fn every_input_sample_contributes_once_even_on_long_thin_fields() {
        for (w, h) in [(31, 33), (17, 1), (1, 13), (2048, 1024)] {
            for step in [1, 2, 4, 8, 16] {
                let level = Level { step, nearest: false };
                let seen = std::cell::RefCell::new(vec![false; w * h]);
                let im = level.image(w, h, |k| {
                    assert!(!std::mem::replace(&mut seen.borrow_mut()[k], true));
                    Some(93)
                });
                assert!(seen.into_inner().iter().all(|v| *v));
                assert!(im.pixels().iter().all(|v| *v == Color32::from_gray(93)));
                let [tw, th] = im.resolution();
                let uv = level.uv(w, h);
                assert_eq!(uv.max.x * tw as f32 * step as f32, w as f32);
                assert_eq!(uv.max.y * th as f32 * step as f32, h as f32);
            }
        }
    }
}
