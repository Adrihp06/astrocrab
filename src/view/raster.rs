//! Spatial sampling for display only. All limits and the transfer function are
//! derived from the same frame and stay fixed when the viewport crosses a tile.
use super::{png, scale::Mapping};
use crate::annotate::draw::base64;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(super) struct Raster<'a> {
    pub pixels: &'a [f32],
    pub w: usize,
    pub h: usize,
    pub bin: usize,
    pub map: Mapping<'a>,
}

impl Raster<'_> {
    pub fn size(self) -> (usize, usize) {
        (self.w.div_ceil(self.bin), self.h.div_ceil(self.bin))
    }

    /// Screen columns from left, rows from top. On incomplete edges average
    /// only the actual samples. Non-finite samples never enter the mean.
    #[inline]
    pub fn sample(self, x: usize, y: usize) -> Option<u8> {
        if self.bin == 1 {
            return self.map.grey(self.pixels[(self.h - 1 - y) * self.w + x]);
        }
        let top = self.h - y * self.bin;
        let x0 = x * self.bin;
        let x1 = (x0 + self.bin).min(self.w);
        let mut sum = 0.;
        let mut count = 0usize;
        for row in top.saturating_sub(self.bin)..top {
            for &v in &self.pixels[row * self.w + x0..row * self.w + x1] {
                if v.is_finite() {
                    sum += f64::from(v);
                    count += 1;
                }
            }
        }
        if count == 0 { None } else { self.map.grey((sum / count as f64) as f32) }
    }

    fn png(self, left: usize, top: usize, w: usize, h: usize) -> Result<Value, String> {
        let mut grey = Vec::with_capacity(w * h);
        let mut solid = Vec::with_capacity(w * h);
        for y in top..top + h {
            for x in left..left + w {
                let v = self.sample(x, y);
                grey.push(v.unwrap_or_default());
                solid.push(v.is_some());
            }
        }
        let png = png::grey_alpha(w, h, &grey, &solid).map_err(|e| e.to_string())?;
        Ok(Value::String(base64(&png)))
    }

    /// One overview plus successively finer, independently decodable regions.
    /// No FITS or external tile server is needed to open the result offline.
    pub fn page(mut self) -> Result<Value, String> {
        const TILE: usize = 512;
        let (w, h) = self.size();
        if w * h > 256_000_000 {
            return Err("the HTML would contain over 256 million display samples. Use --bin to reduce the page or open the native window".into());
        }
        let mut description = json!({"bin":self.bin,"width":w,"height":h,"tile":TILE});
        let mut levels = vec![];
        loop {
            let (w, h) = self.size();
            if w * h <= 4_000_000 && w.max(h) <= 4096 {
                description["overview"] = json!({"width":w,"height":h,"bin":self.bin});
                description["png"] = self.png(0, 0, w, h)?;
                break;
            }
            let mut cells = vec![];
            for y in (0..h).step_by(TILE) {
                for x in (0..w).step_by(TILE) {
                    cells.push(self.png(x, y, (w - x).min(TILE), (h - y).min(TILE))?);
                }
            }
            let mut level = json!({"width":w,"height":h,"bin":self.bin});
            level["cells"] = Value::Array(cells);
            levels.push(level);
            self.bin *= 2;
        }
        description["levels"] = Value::Array(levels);
        Ok(description)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::scale::{CONTRAST, Stats, Stretch};
    #[test]
    fn exact_edges_blank_and_orientation() {
        let p = [0., 1., 2., 3., 4., f32::NAN, 6., 7., 8.];
        let s = Stats::new(&p, 3);
        let map = s.mapping(Stretch::Linear, Some([0., 255.]), CONTRAST);
        let a = Raster { pixels: &p, w: 3, h: 3, bin: 1, map };
        assert_eq!(a.sample(0, 0), Some(6));
        assert_eq!(a.sample(2, 1), None);
        assert_eq!(a.sample(2, 2), Some(2));
        let b = Raster { bin: 2, ..a };
        assert_eq!(b.size(), (2, 2));
        assert_eq!(b.sample(0, 0), Some(5));
        assert_eq!(b.sample(1, 0), Some(8));
        assert_eq!(b.sample(1, 1), Some(2));
    }
    #[test]
    fn wide_frames_keep_full_detail_with_a_small_overview() {
        let p = vec![42.; 8193];
        let stats = Stats::new(&p, 8193);
        let a = Raster { pixels: &p, w: 8193, h: 1, bin: 1, map: stats.mapping(Stretch::Auto, None, CONTRAST) };
        let d = a.page().unwrap();
        assert_eq!(d["bin"], 1);
        assert_eq!(d["overview"]["bin"], 4);
        assert_eq!(d["levels"][0]["cells"].as_array().unwrap().len(), 17);
        assert_eq!(d["levels"][1]["cells"].as_array().unwrap().len(), 9);
        let d = Raster { bin: 3, ..a }.page().unwrap();
        assert_eq!(d["bin"], 3);
        assert_eq!(d["overview"]["bin"], 3);
        assert!(d["levels"].as_array().unwrap().is_empty());
    }
}
