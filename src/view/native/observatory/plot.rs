//! One plot definition for the window and the standalone HTML. Elapsed UTC
//! is proportional. Missing fluxes and rejected exposures are never zeros.
use super::{ACCENT, BLUE, Curve, MUTED, RULE, egui, list, number};
use chrono::DateTime;
use eframe::egui::{Align2, FontId, Pos2, Rect, Stroke, vec2};
use serde_json::Value;
use std::fmt::Write as _;

pub(super) fn values(point: &Value, relative: bool) -> (Option<f64>, Option<f64>) {
    if relative {
        (point["relative_flux"].as_f64(), point["relative_flux_error"].as_f64())
    } else {
        let a = &point["target"]["aperture"];
        (a["flux"].as_f64(), a["flux_error"].as_f64())
    }
}

pub(super) fn brief(n: f64) -> String {
    if n == 0. {
        return "0".into();
    }
    if !(0.001..1e6).contains(&n.abs()) {
        return format!("{n:.2e}");
    }
    let places = (4. - n.abs().log10().floor()).clamp(0., 6.) as usize;
    format!("{n:.places$}")
}

struct Dot {
    frame: usize,
    x: f32,
    y: f32,
    dy: Option<f32>,
    flagged: bool,
}

pub(super) struct Plot {
    dots: Vec<Dot>,
    high: String,
    low: String,
    pub start: String,
    end: String,
}

impl Plot {
    pub fn new(curve: &Curve, group: usize, relative: bool) -> Option<Self> {
        let data: Vec<_> = list(&curve.doc["points"])
            .iter()
            .filter_map(|p| {
                let frame = number(&p["frame"]);
                if frame == 0 || p["group"] != group || curve.doc["frames"][frame - 1]["counts_for_repetition"] != true
                {
                    return None;
                }
                let start = p["utc"].as_str()?;
                let utc = DateTime::parse_from_rfc3339(start).ok()?;
                let (flux, err) = values(p, relative);
                let flags = super::analysis::flags(p);
                Some((frame, start, utc, flux?, err, !flags.is_empty()))
            })
            .collect();
        let (_, start, t0, ..) = *data.first()?;
        let elapsed = |t: DateTime<chrono::FixedOffset>| (t - t0).num_microseconds().map(|x| x as f64 / 60e6);
        let span = elapsed(data.last()?.2)?;
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &(_, _, _, f, e, _) in &data {
            lo = lo.min(f - e.unwrap_or_default());
            hi = hi.max(f + e.unwrap_or_default());
        }
        let pad = if hi <= lo { hi.abs().max(1.) * 0.05 } else { (hi - lo) * 0.1 };
        lo -= pad;
        hi += pad;
        let mut dots = Vec::new();
        for (frame, _, t, f, e, flagged) in data {
            let x = if span > 0. { elapsed(t)? / span } else { 0.5 };
            dots.push(Dot {
                frame,
                x: x as f32,
                y: ((hi - f) / (hi - lo)) as f32,
                dy: e.map(|e| (e / (hi - lo)) as f32),
                flagged,
            });
        }
        let end = if span >= 1440. {
            format!("{} d", brief(span / 1440.))
        } else if span >= 1. {
            format!("{} min", brief(span))
        } else {
            format!("{} s", brief(span * 60.))
        };
        Some(Self { dots, high: brief(hi), low: brief(lo), start: start.to_string(), end })
    }

    pub fn draw(&self, ui: &mut egui::Ui, active: usize) -> Option<usize> {
        let (outer, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 138.), egui::Sense::click());
        let r = Rect::from_min_max(outer.min + vec2(78., 10.), outer.max - vec2(9., 24.));
        let p = ui.painter_at(outer);
        for (y, s) in [(r.top(), &self.high), (r.bottom(), &self.low)] {
            p.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], Stroke::new(1., RULE));
            p.text(Pos2::new(r.left() - 6., y), Align2::RIGHT_CENTER, s, FontId::monospace(11.5), MUTED);
        }
        p.text(r.left_bottom() + vec2(0., 6.), Align2::LEFT_TOP, "0", FontId::monospace(11.5), MUTED);
        p.text(r.right_bottom() + vec2(0., 6.), Align2::RIGHT_TOP, &self.end, FontId::monospace(11.5), MUTED);
        let mut near = None;
        let mut distance = 10.;
        for dot in &self.dots {
            let c = r.min + vec2(r.width() * dot.x, r.height() * dot.y);
            let colour = if dot.flagged { ACCENT } else { BLUE };
            if let Some(dy) = dot.dy {
                let d = vec2(0., dy * r.height());
                p.line_segment([c - d, c + d], Stroke::new(1.5, colour));
                for end in [c - d, c + d] {
                    p.line_segment([end - vec2(3., 0.), end + vec2(3., 0.)], Stroke::new(1., colour));
                }
            }
            p.circle_filled(c, 3., colour);
            if active == dot.frame {
                p.circle_stroke(c, 6., Stroke::new(1.5, colour));
            }
            if let Some(pointer) = resp.hover_pos()
                && pointer.distance(c) < distance
            {
                distance = pointer.distance(c);
                near = Some(dot.frame);
            }
        }
        if let Some(n) = near {
            resp.clone().on_hover_text(format!("Open exposure {n}"));
        }
        resp.clicked().then_some(near).flatten()
    }

    pub fn svg(&self) -> String {
        let mut out = format!(
            r##"<svg role="img" aria-label="Flux and uncertainty against elapsed UTC" viewBox="0 0 640 186" width="640"><path d="M92 14H624M92 148H624" stroke="#bbc5d5"/><g fill="#343f52" font-size="13"><text x="0" y="18">{}</text><text x="0" y="152">{}</text><text x="92" y="176">0</text><text x="624" y="176" text-anchor="end">{}</text></g>"##,
            self.high, self.low, self.end
        );
        for d in &self.dots {
            let x = 92. + 532. * d.x;
            let y = 14. + 134. * d.y;
            let colour = if d.flagged { "#a43b0c" } else { "#154da0" };
            if let Some(dy) = d.dy {
                let h = 134. * dy;
                let _ = write!(out, r#"<path d="M{x} {}V{}" stroke="{colour}" stroke-width="2"/>"#, y - h, y + h);
            }
            let _ = write!(
                out,
                r#"<circle cx="{x}" cy="{y}" r="3" fill="{colour}"><title>Exposure {}</title></circle>"#,
                d.frame
            );
        }
        out.push_str("</svg>");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn utc_spacing_gaps_signed_flux_and_bad_exposures() {
        let sample = |n: usize, group: usize, utc: Value, f: Value| {
            json!({
                "frame":n,"group":group,"utc":utc,"target":{"aperture":{"flux":f,"flux_error":0.2}}
            })
        };
        let mut frames = vec![json!({"counts_for_repetition":true}); 7];
        frames[4]["counts_for_repetition"] = json!(false);
        let curve = Curve {
            stars: None,
            doc: json!({"frames":frames,"points":[
                sample(1,1,json!("2024-12-31T23:59:30Z"),json!(-2.)),
                sample(2,1,json!("2025-01-01T00:00:00Z"),json!(1.)),
                sample(3,1,json!("2025-01-01T00:00:30Z"),Value::Null),
                sample(4,1,json!("2025-01-01T00:01:30Z"),json!(2.)),
                sample(5,1,json!("2025-01-01T00:02:30Z"),json!(1e8)),
                sample(6,2,json!("2025-01-01T00:04:30Z"),json!(4.)),
                sample(7,1,Value::Null,json!(0.))
            ]}),
        };
        let plot = Plot::new(&curve, 1, false).unwrap();
        assert_eq!(plot.dots.iter().map(|p| p.frame).collect::<Vec<_>>(), [1, 2, 4]);
        assert_eq!(plot.dots[1].x, 0.25);
        assert!(plot.dots[0].y > plot.dots[1].y && plot.dots[0].dy.is_some());
        assert!(!plot.svg().contains("NaN"));
        assert!(Plot::new(&curve, 1, true).is_none());
        assert_eq!(Plot::new(&curve, 2, false).unwrap().dots[0].x, 0.5);
    }
}
