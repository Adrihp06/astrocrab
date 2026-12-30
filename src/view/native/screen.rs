//! A common physical grid for the full plane, previews, blink images,
//! overlays and FITS regions. Never change the stored viewport to align a frame.
use super::{View, egui};

// An egui pointer is a point in f32. Converting e.g. 502 physical pixels
// to points and back at 1.5x can give 501.99998474. Snap only within the
// roundoff in that conversion, preserving actual subpixel positions.
fn floor_cell(v: f64) -> f64 {
    let n = v.round();
    if (v - n).abs() <= (1. + v.abs()) * f64::from(f32::EPSILON) { n } else { v.floor() }
}

pub(super) fn fragment(p: egui::Pos2, scale: f32) -> (f64, f64) {
    let scale = f64::from(scale);
    let at = |v: f32| (floor_cell(f64::from(v) * scale) + 0.5) / scale;
    (at(p.x), at(p.y))
}

// With integer zoom, put texel boundaries on physical pixel boundaries.
// Otherwise sampling exactly at a shared edge can select different rows
// within one tile. Preserve the requested centre in the saved viewport.
pub(super) fn aligned(mut view: View, centre: (f64, f64), scale: f64) -> View {
    let pitch = view.zoom * scale;
    let zoom = pitch.round();
    if zoom >= 1. && (zoom - pitch).abs() < 1e-6 {
        // Work in physical coordinates. Dividing a large FITS offset by
        // a fractional DPI scale first can move a tie to the wrong side.
        let shift = |point: f64, offset: f64| {
            let at = point * scale + offset.fract();
            (floor_cell(at + 0.5) - at) / zoom
        };
        view.cx -= shift(centre.0, (0.5 - view.cx) * zoom);
        view.cy += shift(centre.1, (view.cy - 0.5) * zoom);
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn integer_zoom_places_shared_boundaries_between_fragments() {
        for dpi in [1., 1.25, 1.5, 2., 2.5] {
            let p = egui::pos2(430., 426.) / dpi as f32;
            let centre = (f64::from(p.x), f64::from(p.y));
            let requested = View { cx: 6250., cy: 7500., zoom: 1. / dpi };
            let view = aligned(requested, centre, dpi);
            let (x, y) = view.to_fits(centre, (430.5 / dpi, 426.5 / dpi));
            assert!((x - 6250.).abs() < 1e-6 && (y - 7500.).abs() < 1e-6);
            let (u, v) = view.to_screen(centre, (0.5, 0.5));
            assert!((u * dpi - (u * dpi).round()).abs() < 1e-6 && (v * dpi - (v * dpi).round()).abs() < 1e-6);
        }
    }
    #[test]
    fn egui_points_preserve_physical_cells_at_fractional_dpi() {
        for dpi in [1.25f32, 1.5, 1.75, 2.25] {
            for i in [1., 502., 1377., 3441.] {
                let p = egui::pos2(i / dpi, (i + 1.) / dpi);
                let (x, y) = fragment(p, dpi);
                assert!((x * f64::from(dpi) - f64::from(i) - 0.5).abs() < 1e-8);
                assert!((y * f64::from(dpi) - f64::from(i) - 1.5).abs() < 1e-8);
            }
        }
        assert_eq!(fragment(egui::pos2(501.875, 3.2), 1.), (501.5, 3.5));
    }
}
