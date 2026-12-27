//! Blink is display-only. Project the reference through both WCS solutions.
//! The displayed mesh is checked against independent midpoint projections.
use super::{App, Built, Color32, Level, Pos2, Shape, egui};
use crabfits::Sky;
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_millis(650);
const LIMIT: f64 = 0.05;

struct Warp {
    vertices: Vec<((f64, f64), Pos2)>,
    indices: Vec<u32>,
    maximum: f64,
}

fn warp(from: &Sky, to: &Sky, size: (usize, usize), target: (usize, usize)) -> Result<Warp, String> {
    let project = |u: f64, v: f64| -> Result<(f64, f64), String> {
        let x = 0.5 + size.0 as f64 * u;
        let y = 0.5 + size.1 as f64 * (1. - v);
        let (ra, dec) = from.to_sky(x, y);
        let bad = "Cannot project the reference through both WCS solutions.";
        let (a, b) = to.to_pixel(ra, dec).ok_or(bad)?;
        let (ra, dec) = to.to_sky(a, b);
        let (rx, ry) = from.to_pixel(ra, dec).ok_or(bad)?;
        if !a.is_finite() || !b.is_finite() || !(0.0..0.001).contains(&(rx - x).hypot(ry - y)) {
            return Err(bad.into());
        }
        Ok((a, b))
    };
    for n in [4, 8, 16, 32, 64, 128] {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let mut overlap = false;
        for j in 0..=n {
            for i in 0..=n {
                let u = i as f64 / n as f64;
                let v = j as f64 / n as f64;
                let xy = project(u, v)?;
                overlap |= super::pixel_of(xy.0, xy.1, target.0, target.1).is_some();
                vertices.push((xy, Pos2::new(u as f32, v as f32)));
            }
        }
        let mut maximum = 0.0_f64;
        for j in 0..n {
            for i in 0..n {
                let a = j * (n + 1) + i;
                let b = a + n + 1;
                // Include every triangle edge and both triangle centres.
                for [i, j, k] in [[a, a + 1, b + 1], [a, b + 1, b]] {
                    indices.extend([i as u32, j as u32, k as u32]);
                    for p in [[i, j, i], [j, k, j], [k, i, k], [i, j, k]] {
                        let m = if p[0] == p[2] { 2 } else { 3 };
                        let mut u = 0.;
                        let mut v = 0.;
                        let mut x = 0.;
                        let mut y = 0.;
                        for &key in &p[..m] {
                            let ((xx, yy), uv) = vertices[key];
                            u += f64::from(uv.x) / m as f64;
                            v += f64::from(uv.y) / m as f64;
                            x += xx / m as f64;
                            y += yy / m as f64;
                        }
                        let (px, py) = project(u, v)?;
                        overlap |= super::pixel_of(px, py, target.0, target.1).is_some();
                        maximum = maximum.max((px - x).hypot(py - y));
                    }
                }
            }
        }
        let (ra, dec) = to.to_sky((target.0 as f64 + 1.) * 0.5, (target.1 as f64 + 1.) * 0.5);
        overlap |= from.to_pixel(ra, dec).is_some_and(|(x, y)| super::pixel_of(x, y, size.0, size.1).is_some());
        if !overlap {
            return Err("No reliable overlap in the WCS grids.".into());
        }
        if maximum <= LIMIT {
            return Ok(Warp { vertices, indices, maximum });
        }
    }
    Err("Blink unavailable. WCS reprojection exceeds 0.05 px on the control grid.".into())
}

pub(super) struct Blink {
    map: Warp,
    texture: egui::TextureHandle,
    start: Instant,
    name: String,
    inverted: bool,
    level: Level,
    uv: Pos2,
}

fn dimensions(b: &Built) -> (usize, usize) {
    let d = &b.data["picture"];
    (d["width"].as_u64().unwrap() as usize, d["height"].as_u64().unwrap() as usize)
}

fn texture(b: &Built, level: Level, invert: bool) -> egui::ColorImage {
    let (w, h) = dimensions(b);
    level.image(w, h, |k| {
        if !b.solid.is_empty() && !b.solid[k] { None } else { Some(if invert { 255 - b.grey[k] } else { b.grey[k] }) }
    })
}

impl App {
    pub(super) fn stop_blink(&mut self) {
        if self.series.blink.take().is_some() {
            self.message = None;
        }
    }

    pub(super) fn toggle_blink(&mut self, ctx: &egui::Context) {
        if self.series.blink.is_some() {
            self.stop_blink();
            return;
        }
        let result = (|| -> Result<Blink, String> {
            let (name, b) = self.series.previous.as_ref().ok_or("Open a second frame first (Page Down or ]).")?;
            let a = b.image.as_ref().zip(self.built.image.as_ref()).ok_or("Both frames need a usable WCS.")?;
            let map = warp(a.0.sky(), a.1.sky(), (a.0.width as usize, a.0.height as usize), self.size())?;
            let level = Level::at(self.view.zoom, b.bin, ctx.pixels_per_point());
            let image = texture(b, level, self.invert);
            let tex = ctx.load_texture("blink", image, level.options());
            let (w, h) = dimensions(b);
            Ok(Blink {
                map,
                texture: tex,
                start: Instant::now(),
                name: format!("{name} · HDU {} · Plane {}", b.part, b.plane),
                inverted: self.invert,
                level,
                uv: level.uv(w, h).max,
            })
        })();
        match result {
            Err(why) => self.message = Some(why),
            Ok(blink) => {
                let text = format!(
                    "WCS blink · grid error {:.4} px. Positions and marks refer to the current frame.",
                    blink.map.maximum
                );
                if self.series.verbose {
                    eprintln!("{text}")
                }
                self.message = Some(text);
                self.series.blink = Some(blink);
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn blink_frame(&mut self, painter: &egui::Painter, ctx: &egui::Context, centre: (f64, f64)) -> bool {
        let Some(blink) = &mut self.series.blink else { return false };
        let Some((_, b)) = &self.series.previous else { return false };
        let elapsed = blink.start.elapsed().as_millis() as u64;
        let period = INTERVAL.as_millis() as u64;
        ctx.request_repaint_after(Duration::from_millis(period - elapsed % period));
        if (elapsed / period) % 2 == 1 {
            return false;
        }
        let level = Level::at(self.view.zoom, b.bin, ctx.pixels_per_point());
        if blink.level != level || blink.inverted != self.invert {
            blink.texture.set(texture(b, level, self.invert), level.options());
            let (w, h) = dimensions(b);
            blink.uv = level.uv(w, h).max;
            blink.inverted = self.invert;
            blink.level = level;
        }
        let mut mesh = egui::Mesh::with_texture(blink.texture.id());
        mesh.vertices.extend(blink.map.vertices.iter().map(|(xy, uv)| {
            let (a, b) = self.view.to_screen(centre, *xy);
            egui::epaint::Vertex {
                pos: Pos2::new(a as f32, b as f32),
                uv: Pos2::new(uv.x * blink.uv.x, uv.y * blink.uv.y),
                color: Color32::WHITE,
            }
        }));
        mesh.indices.clone_from(&blink.map.indices);
        painter.add(Shape::mesh(mesh));
        let p = painter.clip_rect().left_top() + egui::vec2(12., 10.);
        let galley = painter.layout_no_wrap(
            format!("Reference   {}", blink.name),
            egui::FontId::monospace(13.),
            super::STRIP_TEXT,
        );
        painter.rect_filled(egui::Rect::from_min_size(p, galley.size()).expand(5.), 2., super::STRIP);
        painter.galley(p, galley, Color32::WHITE);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_projection_agrees_with_the_rectified_display() {
        let a = crabfits::open("site/sky.fits").unwrap().sky(0).unwrap();
        let same = warp(&a, &a, (256, 256), (256, 256)).unwrap();
        assert!(same.maximum < 1e-5);
        for ((x, y), uv) in same.vertices {
            assert!((x - 0.5 - 256. * f64::from(uv.x)).abs() < 1e-5);
            assert!((y - 256.5 + 256. * f64::from(uv.y)).abs() < 1e-5);
        }
        let b = crabfits::open("crabfits/tests/samples/ztf_sky.fits").unwrap().sky(0).unwrap();
        assert!(warp(&a, &b, (256, 256), (3072, 3080)).is_err());
    }
}
