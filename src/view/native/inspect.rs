//! Native controls. Every measurement uses the original, unbinned pixels.
use super::{
    ACCENT, App, BLUE, DETECTION, INK, ORANGE, Pos2, SOFT, Stretch, Stroke, Vec2, bold, egui, mono, num, scale, small,
};
use crate::{
    aperture::{Measurement, Raster, annulus},
    geo::Position,
    view,
};
use serde_json::Value;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Panel {
    #[default]
    Object,
    List,
    Measure,
    Display,
    Process,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum List {
    #[default]
    All,
    Detections,
    Unpaired,
    Ambiguous,
    Catalogue,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Sort {
    #[default]
    Id,
    Signal,
    Brightness,
    Width,
}

const BINS: usize = 80;

struct Histogram {
    bins: [usize; BINS],
    low: f32,
    high: f32,
    levels: [f32; 2],
}

impl Histogram {
    fn new(pixels: &[f32]) -> Option<Self> {
        let mut values: Vec<_> =
            pixels.iter().copied().step_by(pixels.len().div_ceil(200_000).max(1)).filter(|x| x.is_finite()).collect();
        if values.len() < 2 {
            return None;
        }
        values.sort_unstable_by(f32::total_cmp);
        let at = |q: f64| values[(q * (values.len() - 1) as f64).round() as usize];
        let [low, high] = scale::extrema(pixels)?;
        if high <= low {
            return None;
        }
        let mut bins = [0; BINS];
        for &v in &values {
            let z = (f64::from(v) - f64::from(low)) / (f64::from(high) - f64::from(low));
            bins[((z * BINS as f64) as usize).min(BINS - 1)] += 1;
        }
        let levels = if at(0.995) > at(0.01) { [at(0.01), at(0.995)] } else { [low, high] };
        Some(Self { bins, low, high, levels })
    }
}

pub(super) struct Inspect {
    panel: Panel,
    filter: List,
    order: Sort,
    query: String,
    rows: Option<Vec<usize>>,
    histogram: Option<Histogram>,
    pub range: Option<[f32; 2]>,
    pub radius: f64,
    pub anchor: Option<[f64; 2]>,
}

impl Default for Inspect {
    fn default() -> Self {
        Self {
            panel: Panel::Object,
            filter: List::All,
            order: Sort::Id,
            query: String::new(),
            rows: None,
            histogram: None,
            range: None,
            radius: 5.,
            anchor: None,
        }
    }
}

impl Inspect {
    pub(super) fn new_frame(&mut self, origin: Option<[f64; 2]>) {
        self.rows = None;
        self.histogram = None;
        self.range = None;
        self.anchor = origin;
    }
}

fn table(marks: &[Value], filter: List, order: Sort, query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    let mut keys: Vec<_> = marks
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            let included = match filter {
                List::All => true,
                List::Detections => m["measured"].is_object(),
                List::Unpaired => {
                    m["measured"].is_object()
                        && m["catalogue_match"].is_null()
                        && m["ambiguity"].is_null()
                        && m["class"] != "ambiguous"
                        && !matches!(m["field_status"].as_str(), Some("matched" | "ambiguous" | "unobserved"))
                }
                List::Ambiguous => {
                    m["class"] == "ambiguous" || m["field_status"] == "ambiguous" || !m["ambiguity"].is_null()
                }
                List::Catalogue => m["class"] == "catalogue",
            };
            included
                && (needle.is_empty()
                    || [
                        &m["name"],
                        &m["label"],
                        &m["kind"],
                        &m["catalogue_match"]["name"],
                        &m["catalogue_match"]["kind"],
                    ]
                    .iter()
                    .filter_map(|s| s.as_str())
                    .any(|s| s.to_lowercase().contains(&needle)))
        })
        .map(|(i, _)| i)
        .collect();
    if order != Sort::Id {
        let rank = |i: usize| {
            let m = &marks[i];
            match order {
                Sort::Signal => num(&m["measured"]["snr"]).map(|x| -x),
                Sort::Brightness => num(&m["measured"]["flux"]).map(|x| -x),
                Sort::Width => num(&m["measured"]["fwhm_pixels"]),
                Sort::Id => None,
            }
            .unwrap_or(f64::INFINITY)
        };
        keys.sort_by(|a, b| rank(*a).total_cmp(&rank(*b)));
    }
    keys
}

impl App {
    pub(super) fn show_object(&mut self) {
        self.inspect.panel = Panel::Object;
    }
    pub(super) fn measuring(&self) -> bool {
        self.inspect.panel == Panel::Measure
    }
    pub(super) fn toggle_table(&mut self) {
        if self.built.large.is_some() {
            return;
        }
        self.inspect.panel = if self.inspect.panel == Panel::List { Panel::Object } else { Panel::List }
    }

    pub(super) fn show_process(&mut self) {
        self.inspect.panel = Panel::Process;
    }
    pub(super) fn processing(&self) -> bool {
        self.inspect.panel == Panel::Process
    }
    pub(super) fn panel_tabs(&mut self, ui: &mut egui::Ui) {
        let tiles = self.built.large.is_some();
        if tiles && matches!(self.inspect.panel, Panel::List | Panel::Process) {
            self.show_object();
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            ui.spacing_mut().button_padding.x = 6.;
            for (p, name) in [
                (Panel::Object, "Object"),
                (Panel::List, "List"),
                (Panel::Measure, "Measure"),
                (Panel::Display, "Display"),
                (Panel::Process, "Process"),
            ] {
                if !tiles || !matches!(p, Panel::List | Panel::Process) {
                    ui.selectable_value(&mut self.inspect.panel, p, name);
                }
            }
        });
        ui.separator();
    }

    pub(super) fn panel_contents(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        match self.inspect.panel {
            Panel::Object => return false,
            Panel::List => self.list_panel(ui),
            Panel::Measure => self.measure_panel(ui),
            Panel::Display => self.display_panel(ui, ctx),
            Panel::Process => self.process_panel(ui, ctx),
        }
        if let Some(msg) = &self.message {
            ui.add_space(6.);
            ui.label(small(msg).color(ACCENT));
        }
        true
    }

    fn list_panel(&mut self, ui: &mut egui::Ui) {
        let before = (self.inspect.filter, self.inspect.order);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 6.;
            ui.spacing_mut().item_spacing.x = 4.;
            for (f, n) in [
                (List::All, "All"),
                (List::Detections, "Sources"),
                (List::Unpaired, "Unpaired"),
                (List::Ambiguous, "Ambiguous"),
                (List::Catalogue, "Catalogue"),
            ] {
                ui.selectable_value(&mut self.inspect.filter, f, n);
            }
        });
        let changed = ui
            .add(
                egui::TextEdit::singleline(&mut self.inspect.query)
                    .hint_text("Name, ID or type")
                    .desired_width(f32::INFINITY),
            )
            .changed();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            ui.spacing_mut().button_padding.x = 6.;
            ui.label(small("Sort"));
            for (o, n) in
                [(Sort::Id, "ID"), (Sort::Signal, "S/N ↓"), (Sort::Brightness, "Flux ↓"), (Sort::Width, "FWHM ↑")]
            {
                ui.selectable_value(&mut self.inspect.order, o, n);
            }
        });
        if changed || before != (self.inspect.filter, self.inspect.order) || self.inspect.rows.is_none() {
            self.inspect.rows = Some(table(self.marks(), self.inspect.filter, self.inspect.order, &self.inspect.query));
        }
        let rows = self.inspect.rows.as_deref().unwrap_or(&[]);
        ui.label(small(format!("Showing {} of {} marks", rows.len(), self.marks().len())));
        if self.inspect.filter == List::Unpaired {
            let note = if self.built.data["catalogue"]["mode"] == "offline" {
                "No field catalogue was searched. All measurements are unpaired."
            } else {
                "No pairing in the loaded field. Check coverage and query the position."
            };
            ui.label(small(note).color(ACCENT));
        }
        ui.separator();
        let col = (ui.available_width() - 153.).max(60.);
        let (stat, heading) = match self.inspect.order {
            Sort::Width => ("fwhm_pixels", "FWHM"),
            Sort::Brightness => ("flux", "Flux"),
            _ => ("snr", "S/N"),
        };
        let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.), egui::Sense::hover());
        for (off, s) in [(4., "ID"), (67., "Name or class"), (col + 74., heading)] {
            ui.painter_at(head).text(
                head.left_center() + Vec2::new(off, 0.),
                egui::Align2::LEFT_CENTER,
                s,
                egui::FontId::proportional(12.),
                super::MUTED,
            );
        }
        let mut choice = None;
        let selected = self.sel.as_ref().and_then(|s| self.mark_index(s));
        egui::ScrollArea::vertical()
            .id_salt("sources")
            .max_height((ui.ctx().content_rect().height() - 335.).max(140.))
            .show_rows(ui, 23., rows.len(), |ui, range| {
                for row in range {
                    let i = rows[row];
                    let m = &self.marks()[i];
                    let name = m["name"].as_str().unwrap_or("–");
                    let title = m["catalogue_match"]["name"]
                        .as_str()
                        .or(m["kind"].as_str())
                        .or(m["class"].as_str())
                        .unwrap_or("–");
                    let sn = num(&m["measured"][stat]).map_or_else(
                        || "–".to_owned(),
                        |v| if v.abs() >= 1e5 || v.abs() < 0.1 { format!("{v:.2e}") } else { format!("{v:.2}") },
                    );
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 23.), egui::Sense::click());
                    let painter = ui.painter_at(rect);
                    if response.hovered() || selected == Some(i) {
                        painter.rect_filled(rect, 2., SOFT);
                    }
                    for (offset, width, txt) in [(4., 58., name), (67., col, title), (col + 74., 77., &sn)] {
                        let p = rect.left_center() + Vec2::new(offset, 0.);
                        let mut clip = rect;
                        clip.max.x = (p.x + width).min(rect.right());
                        painter.with_clip_rect(clip).text(
                            p,
                            egui::Align2::LEFT_CENTER,
                            txt,
                            egui::FontId::monospace(12.),
                            if selected == Some(i) { BLUE } else { INK },
                        );
                    }
                    if response.on_hover_text(format!("{name} · {title}")).clicked() {
                        choice = Some(i);
                    }
                }
            });
        if let Some(i) = choice {
            self.stop_blink();
            self.select_mark(i, true);
            self.inspect.panel = Panel::Object;
        }
    }

    pub(super) fn set_anchor(&mut self) {
        self.inspect.panel = Panel::Measure;
        if self.inspect.anchor.is_some() {
            self.inspect.anchor = None
        } else if let Some((x, y, _)) = self.target() {
            self.inspect.anchor = Some([x, y])
        } else {
            self.message = Some("Select one source or pixel first.".into());
        }
    }

    fn aperture(&self, x: f64, y: f64) -> Result<Measurement, String> {
        let (width, height) = self.size();
        let (gain, saturation) = if let Some(large) = &self.built.large {
            large.calibration()
        } else {
            let units = self.built.image.as_ref().and_then(|im| crate::detect::units(&im.header).ok());
            (units.as_ref().and_then(|u| u.gain), units.and_then(|u| u.saturation))
        };
        let patch;
        let (width, height, pixels, x, y) = if let Some(large) = &self.built.large {
            super::pixel_of(x, y, width, height).ok_or("Select a pixel inside the image.")?;
            let outer = annulus(self.inspect.radius).1.ceil() as usize + 2;
            let (i, j) = (x.round() as usize - 1, y.round() as usize - 1);
            let (x0, y0) = (i.saturating_sub(outer), j.saturating_sub(outer));
            let (x1, y1) = (width.min(i + outer + 1), height.min(j + outer + 1));
            patch = large.patch(x0..x1, y0..y1)?;
            (x1 - x0, y1 - y0, &patch, x - x0 as f64, y - y0 as f64)
        } else {
            (width, height, &self.built.pixels, x, y)
        };
        Ok(Raster { width, height, pixels, gain, saturation }.measure(x, y, self.inspect.radius))
    }

    fn separation(&self, x: f64, y: f64) -> Option<(f64, Option<(f64, f64)>)> {
        let [a, b] = self.inspect.anchor?;
        let sky = |x, y| self.built.image.as_ref()?.at(x, y).ok();
        let angular = sky(a, b)
            .zip(sky(x, y))
            .map(|(start, end): (Position, Position)| (start.separation(&end), start.direction(&end).rem_euclid(360.)));
        Some(((x - a).hypot(y - b), angular))
    }

    fn measure_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(bold("Separation"));
        let target = self.target();
        if ui
            .add_enabled(
                target.is_some() || self.inspect.anchor.is_some(),
                egui::Button::new(if self.inspect.anchor.is_some() { "Clear origin  (R)" } else { "Set origin  (R)" }),
            )
            .clicked()
        {
            self.set_anchor()
        }
        let Some((x, y, _)) = target else {
            ui.label(small("Select a single source or pixel."));
            return;
        };
        if let Some((dist, angle)) = self.separation(x, y) {
            if dist < 0.0001 {
                ui.label(small("Select a second position."));
            } else {
                ui.label(mono(format!("{dist:.3} px")));
                if let Some((s, a)) = angle {
                    ui.label(mono(format!("{s:.3}″    PA {a:.2}°")));
                }
            }
        }
        ui.add_space(8.);
        ui.separator();
        if let Some(msg) = self.display_notice() {
            ui.label(small(msg));
            return;
        }
        ui.label(bold("Aperture"));
        ui.label(small(format!("X {x:.3}    Y {y:.3}")));
        ui.add(egui::Slider::new(&mut self.inspect.radius, 1.0..=50.0).text("px").step_by(0.25));
        let m = match self.aperture(x, y) {
            Ok(m) => m,
            Err(e) => {
                ui.colored_label(ACCENT, e);
                return;
            }
        };
        ui.label(small(format!(
            "Sky annulus {:.1}–{:.1} px · {} pixels",
            m.sky_inner_px, m.sky_outer_px, m.sky_pixels
        )));
        if let Some(s) = m.sky {
            ui.label(mono(format!("Sky   {s:.5}")));
        }
        if let Some(f) = m.flux {
            let err = m.flux_error.map_or_else(String::new, |v| format!(" ± {v:.4}"));
            ui.label(mono(format!("Flux  {f:.4}{err}")));
            if let Some(s) = m.snr {
                ui.label(mono(format!("S/N   {s:.2}")));
            }
        } else {
            ui.colored_label(ACCENT, "No reliable aperture flux");
        }
        if !m.flags.is_empty() {
            ui.label(small(m.flags.join(" · ").replace('_', " ")).color(ACCENT));
        }
        ui.label(small("Net flux in image units. Uncertainties assume independent pixels."));
        if ui.button("Save measurement").clicked() {
            let sha = match self.checksum() {
                Ok(sha) => sha,
                Err(e) => {
                    self.saved(Err(e));
                    return;
                }
            };
            let v = serde_json::json!({"schema":"astrocrab.view.aperture","version":1,"file":self.name,
                "sha256":sha,"part":self.built.part,"plane":self.built.plane,
                "x":x,"y":y,"sky_deg":self.sky_at(x,y),"aperture":m,"origin":self.inspect.anchor,
                "distance_px":self.separation(x,y).map(|d|d.0),
                "separation_arcsec":self.separation(x,y).and_then(|d|d.1.map(|a|a.0)),
                "pa_deg":self.separation(x,y).and_then(|d|d.1.map(|a|a.1))});
            self.saved(self.save_bytes("aperture", "json", v.to_string().as_bytes()));
        }
    }

    pub(super) fn paint_tools(&self, p: &egui::Painter, at: &impl Fn(f64, f64) -> Pos2) {
        if self.inspect.panel != Panel::Measure {
            return;
        }
        if let Some((x, y, _)) = self.target() {
            let c = at(x, y);
            let r = self.inspect.radius;
            let (inner, outer) = annulus(r);
            for (size, col) in [(r, ORANGE), (inner, DETECTION), (outer, DETECTION)] {
                p.circle_stroke(c, (size * self.view.zoom) as f32, Stroke::new(1.25, col));
            }
            if let Some([a, b]) = self.inspect.anchor
                && (x - a).hypot(y - b) > 0.001
            {
                p.line_segment([at(a, b), c], Stroke::new(1.5, ORANGE));
                p.circle_stroke(at(a, b), 5., Stroke::new(1.5, ORANGE));
            }
        }
    }

    fn display_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.inspect.histogram.is_none() {
            self.inspect.histogram =
                Histogram::new(self.built.large.as_ref().map_or(&self.built.pixels[..], |large| large.sample()));
        }
        let Some(h) = &self.inspect.histogram else {
            ui.label(small("No range of finite values."));
            return;
        };
        ui.label(bold("Pixel distribution"));
        ui.label(small("Log count · sampled image values"));
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 112.), egui::Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 2., SOFT);
        let peak = (*h.bins.iter().max().unwrap() as f32).ln_1p();
        let width = rect.width() / BINS as f32;
        for (i, &n) in h.bins.iter().enumerate() {
            let start = Pos2::new(rect.left() + width * (i as f32 + 0.5), rect.bottom());
            let end = start - Vec2::new(0., rect.height() * (n as f32).ln_1p() / peak);
            p.line_segment([start, end], Stroke::new((width - 0.8).max(0.5), BLUE));
        }
        let before = (self.stretch, self.invert, self.inspect.range, self.contrast);
        let mut cuts =
            self.built.stats.mapping(self.stretch, self.inspect.range, self.contrast).cuts.unwrap_or(h.levels);
        if self.stretch != Stretch::Auto || self.built.stats.mapping(self.stretch, None, self.contrast).cuts.is_some() {
            for c in cuts {
                let x = rect.left() + rect.width() * ((c - h.low) / (h.high - h.low)).clamp(0., 1.);
                p.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.5, ACCENT));
            }
        }
        ui.label(small(format!("{:.5}   to   {:.5}", h.low, h.high)));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 5.;
            for (s, n) in [
                (Stretch::Auto, "Auto"),
                (Stretch::ZScale, "ZScale"),
                (Stretch::MinMax, "Min / max"),
                (Stretch::Linear, "Linear"),
                (Stretch::Log, "Log"),
                (Stretch::Asinh, "Asinh"),
            ] {
                if ui.selectable_value(&mut self.stretch, s, n).clicked()
                    && matches!(s, Stretch::Auto | Stretch::ZScale | Stretch::MinMax)
                {
                    self.inspect.range = None;
                }
            }
        });
        if self.stretch == Stretch::ZScale {
            ui.add(egui::Slider::new(&mut self.contrast, 0.01..=10.).logarithmic(true).text("Contrast"));
        }
        for (i, label) in ["Black", "White"].iter().enumerate() {
            if ui
                .add(
                    egui::Slider::new(&mut cuts[i], h.low..=h.high)
                        .clamping(egui::SliderClamping::Never)
                        .text(*label)
                        .smart_aim(false)
                        .max_decimals(9),
                )
                .changed()
                && cuts[0] < cuts[1]
            {
                if matches!(self.stretch, Stretch::Auto | Stretch::ZScale | Stretch::MinMax) {
                    self.stretch = Stretch::Linear
                }
                self.inspect.range = Some(cuts);
            }
        }
        ui.checkbox(&mut self.invert, "Invert brightness");
        if ui.button("Reset display").clicked() {
            self.inspect.range = None;
            self.stretch = Stretch::Auto;
            self.contrast = scale::CONTRAST;
            self.invert = false;
        }
        if before != (self.stretch, self.invert, self.inspect.range, self.contrast) {
            self.stop_blink();
            self.texture.clear();
            self.compare.clear_tiles();
            self.process.invalidate();
            ctx.request_repaint();
        }
    }

    pub(super) fn selection_export(&self, kind: &str) -> Result<String, String> {
        let (x, y, _) = self.target().ok_or("select one source or pixel first")?;
        let (w, h) = self.size();
        if super::pixel_of(x, y, w, h).is_none() {
            return Err("selection outside image".into());
        }
        match kind {
            "DS9 region" => {
                let text = format!(
                    "# Region file format: DS9 version 4.1\n# HDU {} plane {}\nimage\ncircle({x:.5},{y:.5},{:.3}) # text={{selection}}\n",
                    self.built.part, self.built.plane, self.inspect.radius
                );
                self.save_bytes("selection", "reg", text.as_bytes())
            }
            "Siril CSV" => {
                let p = self.built.image.as_ref().ok_or("Siril needs a sky position")?.at(x, y)?;
                let text = format!("ra,dec,name,diameter,mag,type\n{:.9},{:.9},selection,,,position\n", p.ra, p.dec);
                self.save_bytes("siril", "csv", text.as_bytes())
            }
            "PNG cutout" => {
                let (i, j) = (x.round() as usize - 1, y.round() as usize - 1);
                let (x0, y0) = (i.saturating_sub(64), j.saturating_sub(64));
                let (nx, ny) = ((i + 65).min(w) - x0, (j + 65).min(h) - y0);
                let map = self.raster().map;
                let mut grey = Vec::with_capacity(nx * ny);
                let mut solid = Vec::with_capacity(nx * ny);
                let patch = self.built.large.as_ref().map(|large| large.patch(x0..x0 + nx, y0..y0 + ny)).transpose()?;
                for row in (y0..y0 + ny).rev() {
                    let line = match &patch {
                        Some(pixels) => &pixels[(row - y0) * nx..(row + 1 - y0) * nx],
                        None => &self.built.pixels[row * w + x0..row * w + x0 + nx],
                    };
                    for &v in line {
                        let value = map.grey(v);
                        solid.push(value.is_some());
                        let g = value.unwrap_or_default();
                        grey.push(if self.invert { 255 - g } else { g });
                    }
                }
                let png = view::png::grey_alpha(nx, ny, &grey, &solid).map_err(|e| e.to_string())?;
                self.save_bytes("cutout", "png", &png)
            }
            _ => self.save_selection(),
        }
    }

    pub(super) fn save_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Save", |ui| {
            if ui
                .button("Session    Ctrl+S")
                .on_hover_text("Drop the saved session JSON on this image to reopen in a new window.")
                .clicked()
            {
                self.save_session();
                ui.close();
            }
            ui.separator();
            ui.label(small("Selection"));
            for k in ["JSON    Ctrl+E", "DS9 region", "Siril CSV", "PNG cutout"] {
                let enabled = self.target().is_some() && (k != "Siril CSV" || self.has_sky());
                if ui.add_enabled(enabled, egui::Button::new(k)).clicked() {
                    self.saved(self.selection_export(k));
                    ui.close();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn ambiguous_and_faint_entries_do_not_turn_into_unpaired_objects() {
        let marks = json!([
            {"class":"ambiguous","name":"d9","measured":{"snr":59.2},"ambiguity":[1,2]},
            {"class":"detection","measured":{"snr":7.3},"name":"d1","catalogue_match":{"name":"faint host"}},
            {"class":"detection","measured":{"snr":4.3},"name":"d2"},
            {"class":"catalogue","name":"host b"}
        ]);
        let items = marks.as_array().unwrap();
        assert_eq!(table(items, List::Unpaired, Sort::Signal, ""), [2]);
        assert_eq!(table(items, List::All, Sort::Signal, "HOST"), [1, 3]);
        assert_eq!(table(items, List::Ambiguous, Sort::Id, ""), [0]);
        assert_eq!(table(items, List::All, Sort::Signal, ""), [0, 1, 2, 3]);
    }
    #[test]
    fn histogram_keeps_finite_pixels_and_preserves_input() {
        let v = [1., 2., 3., 100., f32::INFINITY, f32::NAN];
        let h = Histogram::new(&v).unwrap();
        assert_eq!(h.bins.iter().sum::<usize>(), 4);
        assert!(Histogram::new(&[5.; 100]).is_none());
        assert!(v[5].is_nan());
    }
}
