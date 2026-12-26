//! The picture, as PNG and as SVG, from one scene. Both place every mark and label at the points that `layout` gives.
use super::layout::{Box2, LABEL_HEIGHT, Label, View};
use super::marks::{Class, Glyph};
use crate::cutout::picture::{Canvas, Colour, Tone, tone};
use std::fmt::Write;

pub const DETECTION: Colour = [60, 230, 120];
pub const CATALOGUE: Colour = [255, 160, 40];
pub const AMBIGUOUS: Colour = [240, 90, 240];
const NO_DATA: [Colour; 2] = [[120, 40, 40], [70, 20, 24]];
const TEXT: Colour = [245, 245, 245];
/// How much of the picture shows through the box of a label, over 100
const BOX_ALPHA: f32 = 0.55;

pub fn colour(class: Class) -> Colour {
    match class {
        Class::Detection => DETECTION,
        Class::Catalogue => CATALOGUE,
        Class::Ambiguous => AMBIGUOUS,
    }
}

pub fn hex(c: Colour) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// A mark in points of the picture. The angle of an ellipse is from the x axis towards the y axis of the picture, that
/// is downwards.
pub struct Shown {
    pub id: usize,
    pub class: Class,
    pub name: String,
    pub centre: (f64, f64),
    pub glyph: Glyph,
    pub label: Option<Label>,
}

/// The picture under the marks: the stretch of `cutout`, nearest pixel for each point, stripes where there is no data.
pub fn background(pixels: &[f32], width: usize, height: usize, view: &View) -> Vec<Colour> {
    let (w, h) = (view.width(), view.height());
    let at = |px: f64, py: f64| -> Option<f32> {
        let (x, y) = view.pixel(px, py);
        let (i, j) = ((x + 0.5).floor() as i64 - 1, (y + 0.5).floor() as i64 - 1);
        (i >= 0 && j >= 0 && (i as usize) < width && (j as usize) < height)
            .then(|| pixels[j as usize * width + i as usize])
    };
    // The stretch is that of the part that is drawn.
    let mut seen: Vec<f32> = vec![];
    let step = (w * h / 60_000).max(1);
    for k in (0..w * h).step_by(step) {
        if let Some(v) = at((k % w) as f64 + 0.5, (k / w) as f64 + 0.5) {
            seen.push(v);
        }
    }
    let tone: Option<Tone> = tone(&seen);
    let mut out = Vec::with_capacity(w * h);
    for j in 0..h {
        for i in 0..w {
            out.push(match (at(i as f64 + 0.5, j as f64 + 0.5), &tone) {
                (Some(v), Some(t)) if v.is_finite() => [t.grey(v); 3],
                _ => NO_DATA[(i + j) / 8 % 2],
            });
        }
    }
    out
}

fn blend(under: &mut Colour, over: Colour, alpha: f32) {
    for (u, o) in under.iter_mut().zip(over) {
        *u = (*u as f32 * (1.0 - alpha) + o as f32 * alpha).round() as u8;
    }
}

/// How far a point is from the outline of a mark, in points of the picture, positive outside and negative inside. Close
/// to the outline it is the distance itself.
fn distance(g: &Glyph, centre: (f64, f64)) -> impl Fn(f64, f64) -> f64 {
    let (cx, cy) = centre;
    let g = g.clone();
    move |x: f64, y: f64| {
        let (dx, dy) = (x - cx, y - cy);
        match &g {
            Glyph::Circle { r } => dx.hypot(dy) - r,
            Glyph::Square { half } => dx.abs().max(dy.abs()) - half,
            Glyph::Diamond { half } => ((dx.abs() + dy.abs()) - half) / std::f64::consts::SQRT_2,
            Glyph::Ellipse { a, b, angle } => {
                let (s, c) = angle.to_radians().sin_cos();
                let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
                let e = ((u / a).powi(2) + (v / b).powi(2)).sqrt();
                let g = ((u / (a * a)).powi(2) + (v / (b * b)).powi(2)).sqrt() / e.max(1e-12);
                if e > 0.0 && g > 0.0 { (e - 1.0) / g } else { -a.min(*b) }
            }
        }
    }
}

/// Width of the line of a mark, in points
const LINE: f64 = 1.6;
/// Samples across each point of the picture, for the edge of a line to take part of a point
const SAMPLES: usize = 4;

/// Draws the marks and their labels on the picture. Everything is clipped to the picture.
pub fn paint(points: Vec<Colour>, width: usize, height: usize, shown: &[Shown]) -> Canvas {
    let mut c = Canvas { width, height, points };
    for s in shown {
        let reach = s.glyph.reach().ceil() as i64 + 2;
        let (cx, cy) = s.centre;
        let away = distance(&s.glyph, s.centre);
        let (i0, i1) = ((cx.floor() as i64 - reach).max(0), (cx.floor() as i64 + reach).min(width as i64 - 1));
        let (j0, j1) = ((cy.floor() as i64 - reach).max(0), (cy.floor() as i64 + reach).min(height as i64 - 1));
        for j in j0..=j1 {
            for i in i0..=i1 {
                // The share of the point that the line covers: the edge of the line is soft, so that its centre is where
                // the mark is, not where the nearest points happen to be.
                let mut covered = 0;
                for k in 0..SAMPLES * SAMPLES {
                    let (x, y) = (
                        i as f64 + (k % SAMPLES) as f64 / SAMPLES as f64 + 0.5 / SAMPLES as f64,
                        j as f64 + (k / SAMPLES) as f64 / SAMPLES as f64 + 0.5 / SAMPLES as f64,
                    );
                    covered += (away(x, y).abs() < LINE / 2.0) as usize;
                }
                if covered > 0 {
                    blend(
                        &mut c.points[j as usize * width + i as usize],
                        colour(s.class),
                        covered as f32 / (SAMPLES * SAMPLES) as f32,
                    );
                }
            }
        }
    }
    for s in shown {
        let Some(l) = &s.label else { continue };
        if let Some(((x0, y0), (x1, y1))) = l.leader {
            let steps = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0) as usize;
            for k in 0..=steps {
                let (x, y) = (x0 + (x1 - x0) * k as f64 / steps as f64, y0 + (y1 - y0) * k as f64 / steps as f64);
                if x >= 0.0 && y >= 0.0 && (x as usize) < width && (y as usize) < height {
                    c.points[y as usize * width + x as usize] = colour(s.class);
                }
            }
        }
        let Box2 { x, y, w, h } = l.area;
        for j in (y as usize)..((y + h) as usize).min(height) {
            for i in (x as usize)..((x + w) as usize).min(width) {
                blend(&mut c.points[j * width + i], [0, 0, 0], BOX_ALPHA);
            }
        }
        c.write(x as usize, y as usize + 1, &l.text, TEXT);
    }
    c
}

/// Standard base64, for the picture inside the SVG.
pub(crate) fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(A[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Text that is safe inside an XML text or attribute: nothing that is not text survives.
pub fn xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn n(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The SVG, in the same points as the PNG. The picture below the marks is a PNG inside it, if given.
pub fn svg(width: usize, height: usize, shown: &[Shown], under: Option<&[u8]>, title: &str, about: &str) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">"
    );
    let _ = writeln!(s, "<title>{}</title>\n<desc>{}</desc>", xml(title), xml(about));
    match under {
        Some(png) => {
            let _ = writeln!(
                s,
                "<image x=\"0\" y=\"0\" width=\"{width}\" height=\"{height}\" href=\"data:image/png;base64,{}\"/>",
                base64(png)
            );
        }
        None => {
            let _ = writeln!(s, "<rect x=\"0\" y=\"0\" width=\"{width}\" height=\"{height}\" fill=\"#121218\"/>");
        }
    }
    let _ = writeln!(s, "<g id=\"marks\" fill=\"none\" stroke-width=\"1.5\">");
    for m in shown {
        let (cx, cy) = m.centre;
        let common = format!(
            "class=\"{}\" data-id=\"{}\" data-name=\"{}\" stroke=\"{}\"",
            m.class.word(),
            m.id,
            xml(&m.name),
            hex(colour(m.class))
        );
        let _ = match &m.glyph {
            Glyph::Circle { r } => writeln!(s, "<circle {common} cx=\"{}\" cy=\"{}\" r=\"{}\"/>", n(cx), n(cy), n(*r)),
            Glyph::Ellipse { a, b, angle } => writeln!(
                s,
                "<ellipse {common} cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" transform=\"rotate({} {} {})\"/>",
                n(cx),
                n(cy),
                n(*a),
                n(*b),
                n(*angle),
                n(cx),
                n(cy)
            ),
            Glyph::Square { half } => writeln!(
                s,
                "<rect {common} x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/>",
                n(cx - half),
                n(cy - half),
                n(2.0 * half),
                n(2.0 * half)
            ),
            Glyph::Diamond { half } => writeln!(
                s,
                "<polygon {common} points=\"{},{} {},{} {},{} {},{}\"/>",
                n(cx),
                n(cy - half),
                n(cx + half),
                n(cy),
                n(cx),
                n(cy + half),
                n(cx - half),
                n(cy)
            ),
        };
    }
    let _ = writeln!(s, "</g>\n<g id=\"labels\" font-family=\"monospace\" font-size=\"13\" fill=\"#f5f5f5\">");
    for m in shown {
        let Some(l) = &m.label else { continue };
        if let Some(((x0, y0), (x1, y1))) = l.leader {
            let _ = writeln!(
                s,
                "<line class=\"leader\" data-id=\"{}\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"1\"/>",
                m.id,
                n(x0),
                n(y0),
                n(x1),
                n(y1),
                hex(colour(m.class))
            );
        }
        let a = &l.area;
        let _ = writeln!(
            s,
            "<rect class=\"label-box\" data-id=\"{}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#000000\" fill-opacity=\"{BOX_ALPHA}\"/>",
            m.id,
            n(a.x),
            n(a.y),
            n(a.w),
            n(a.h)
        );
        let _ = writeln!(
            s,
            "<text class=\"label\" data-id=\"{}\" x=\"{}\" y=\"{}\" textLength=\"{}\" lengthAdjust=\"spacingAndGlyphs\">{}</text>",
            m.id,
            n(a.x),
            n(a.y + LABEL_HEIGHT - 4.0),
            n(a.w),
            xml(&l.text)
        );
    }
    s.push_str("</g>\n</svg>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_the_standard_one() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn nothing_but_text_gets_into_the_xml() {
        assert_eq!(xml("a<b>&\"'\u{0}\n"), "a&lt;b&gt;&amp;&quot;&apos;");
    }

    #[test]
    fn the_centre_of_a_ring_is_where_it_was_asked() {
        let (w, h) = (80, 60);
        let shown = [Shown {
            id: 1,
            class: Class::Detection,
            name: "a".into(),
            centre: (30.3, 20.7),
            glyph: Glyph::Circle { r: 9.0 },
            label: None,
        }];
        let c = paint(vec![[0; 3]; w * h], w, h, &shown);
        let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
        for (k, p) in c.points.iter().enumerate() {
            let weight = p[1] as f64;
            (sx, sy, n) = (sx + weight * ((k % w) as f64 + 0.5), sy + weight * ((k / w) as f64 + 0.5), n + weight);
        }
        let (mx, my) = (sx / n, sy / n);
        assert!((mx - 30.3).abs() < 0.1 && (my - 20.7).abs() < 0.1, "{mx} {my}");
    }
}
