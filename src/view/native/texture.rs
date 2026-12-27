//! Only the native display changes resolution. Pixel inspection, detection
//! and sky coordinates always use the original frame and the FITS transform.
use eframe::egui::{Color32, ColorImage, Pos2, Rect, TextureOptions};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Level {
    step: usize,
    nearest: bool,
}

impl Level {
    /// Each texture cell at a reduced level spans at most one screen pixel.
    /// Use powers of two to avoid re-uploading a texture on every zoom step.
    pub(super) fn at(zoom: f64, bin: usize, pixels_per_point: f32) -> Self {
        let pitch = zoom * bin as f64 * f64::from(pixels_per_point);
        let mut step = 1;
        while step < 16 && pitch * (2 * step) as f64 <= 1.0 {
            step *= 2;
        }
        Self { step, nearest: zoom >= 2.0 }
    }

    /// Colour the existing greyscale texture, keeping its bin edges. A block
    /// that contains both signs is purple. Clicks still use exact FITS runs.
    pub(super) fn tint(self, img: &mut ColorImage, layer: &super::super::footprints::Layer, bin: usize, h: usize) {
        let w = img.width();
        let stride = self.step * bin;
        let mut mask = vec![0u8; img.pixels().len()];
        for &[y, x, x2, i] in &layer.spans {
            let at = ((h - y) / stride) * w;
            let sign = if layer.regions[i].score > 0. { 1 } else { 2 };
            for cell in &mut mask[at + (x - 1) / stride..=at + (x2 - 1) / stride] {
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
                let mut sum = 0u32;
                let mut count = 0u32;
                for row in y..bottom {
                    for i in row * width + x..row * width + right {
                        if let Some(value) = grey(i) {
                            sum += u32::from(value);
                            count += 1;
                        }
                    }
                }
                let n = ((right - x) * (bottom - y)) as u32;
                let g = ((sum + n / 2) / n) as u8;
                let a = ((255 * count + n / 2) / n) as u8;
                colours.push(Color32::from_rgba_premultiplied(g, g, g, a));
            }
        }
        ColorImage::new([w, h], colours)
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
            (0.001, 1, 1.0, 16),
            (1.0, 1, 1.0, 1),
            (45.0, 1, 1.0, 1),
        ] {
            let level = Level::at(zoom, bin, dpi);
            assert_eq!(level.step, step);
            assert_eq!(level.nearest, zoom >= 2.0);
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
