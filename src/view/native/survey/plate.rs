//! Show the spatial support of the plate instead of extrapolating its RMS.
use super::super::{ACCENT, DETECTION, small};
use super::{Survey, Tab, egui, rows::list};
use egui::{Color32, Painter, Pos2, Shape, Stroke, vec2};
use serde_json::Value;

use crate::solve::vertices;

fn outside(s: &Value, x: f64, y: f64) -> bool {
    crate::solve::extrapolated(vertices(s), x, y)
}

impl Survey {
    pub(in crate::view::native) fn extrapolated(&self, x: f64, y: f64) -> Option<bool> {
        self.results.solution.as_ref().map(|s| outside(s, x, y))
    }

    pub(super) fn nearest_fit(&self, x: f64, y: f64) -> Option<f64> {
        let s = self.results.solution.as_ref()?;
        list(&s["matches"])
            .iter()
            .filter(|p| p["role"] == "fit")
            .filter_map(|p| Some((p["x"].as_f64()? - x).hypot(p["y"].as_f64()? - y)))
            .min_by(f64::total_cmp)
    }

    pub(in crate::view::native) fn calibration_at(&self, x: f64, y: f64) -> Option<Value> {
        let s = self.results.solution.as_ref()?;
        Some(serde_json::json!({"reference":s["reference"],"quality":s["quality"],
            "extrapolated":self.extrapolated(x,y),"nearest_fit_pixels":self.nearest_fit(x,y)}))
    }

    pub(in crate::view::native) fn position_warning(&self, ui: &mut egui::Ui, x: f64, y: f64) {
        if self.extrapolated(x, y) == Some(true) {
            ui.label(small("Outside the fit stars. Sky position extrapolated.").color(ACCENT));
        }
    }

    pub(in crate::view::native) fn paint_plate(&self, p: &Painter, project: &impl Fn(f64, f64) -> Pos2) -> bool {
        if !self.open || self.setup || self.results.tab != Tab::Fit {
            return false;
        }
        let Some(s) = self.results.solution.as_ref() else {
            return false;
        };
        let gold = Color32::from_rgb(255, 195, 91);
        let boundary: Vec<_> = vertices(s).map(|(x, y)| project(x, y)).collect();
        p.add(Shape::closed_line(boundary.clone(), Stroke::new(3.0, Color32::from_black_alpha(158))));
        p.add(Shape::closed_line(boundary, Stroke::new(1.35, DETECTION)));
        let visible = p.clip_rect().expand(10.);
        for pair in list(&s["matches"]) {
            let (Some(x), Some(y)) = (pair["x"].as_f64(), pair["y"].as_f64()) else {
                continue;
            };
            let c = project(x, y);
            if !visible.contains(c) {
                continue;
            }
            if pair["role"] == "fit" {
                p.circle_stroke(c, 5.75, Stroke::new(1.5, DETECTION));
            } else {
                p.add(Shape::closed_line(
                    vec![c + vec2(-8., 0.), c + vec2(0., -8.), c + vec2(8., 0.), c + vec2(0., 8.)],
                    Stroke::new(1.8, gold),
                ));
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_convex_hull_and_its_boundary_are_interpolation() {
        let s = serde_json::json!({"quality":{"footprint_pixels":[[1.,2.],[5.,2.],[5.,7.],[3.,5.]]}});
        assert!(!super::outside(&s, 4., 4.));
        assert!(!super::outside(&s, 5.0004, 2.));
        assert!(super::outside(&s, 5.5, 2.));
        assert!(super::outside(&s, 1.1, 4.));
    }
}
