//! Interactive WCS comparison with native-grid aperture measurements. At most one reprojection is
//! running, even if the user switches frames while a survey is responding.
pub(super) mod session;
use super::{App, Field, Raster, STRIP_DIM, Tiles, View, egui};
use crate::view::counterparts::{Review, SIDE, Targets};
use crate::view::layers::{self, Layer, Source};
use crate::view::{depth::Reading, evidence::Summary, photometry::Calibration};

fn number(v: f64) -> String {
    if v != 0. && !(0.01..100000.).contains(&v.abs()) { format!("{v:.2e}") } else { format!("{v:.2}") }
}
fn show_photo(ui: &mut egui::Ui, reading: Option<&Reading>, c: &Calibration) {
    let Some(p) = reading else { return };
    if let Some(flux) = p.flux {
        let error = p.error.map(|v| format!(" ± {}", number(v))).unwrap_or_default();
        let sn = p.snr.map(|v| format!(" · S/N {v:.1}")).unwrap_or_default();
        ui.label(super::small(format!("{}{} {}{}", number(flux), error, c.unit, sn)));
    }
    let mut details = Vec::new();
    if let (Some(m), Some(e)) = (p.magnitude, p.mag_error) {
        details.push(format!("{m:.2} ± {e:.3} mag"));
    }
    if let Some(m) = p.mag_limit_5sigma {
        details.push(format!("5σ {m:.2} mag"));
    } else if let Some(limit) = p.limit_5sigma {
        details.push(format!("5σ {} {}", number(limit), c.unit));
    }
    if p.mag_limit_5sigma.is_some() {
        details.push(c.system.as_deref().unwrap_or("system unknown").to_owned());
    }
    let source = c.zero_source.unwrap_or("No calibrated magnitude");
    if !details.is_empty() {
        ui.label(super::small(details.join(" · "))).on_hover_text(format!(
            "Aperture radius {:.2}″ ({:.2} px) · {} controls · {} {}",
            p.radius_arcsec,
            p.radius_px,
            p.control_count,
            source,
            c.system.as_deref().unwrap_or("")
        ));
    }
    if !p.flags.is_empty() {
        ui.label(super::small(p.flags.join(", ").replace('_', " ")));
    }
    if let Some(note) = c.note {
        ui.label(super::small(note));
    }
}

use egui::{Pos2, Rect, Stroke};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

struct Entry {
    source: Source,
    label: String,
    snapshot: Option<layers::Snapshot>,
    review: Option<Arc<Review>>,
    error: Option<String>,
}
impl Entry {
    fn new(source: Source) -> Self {
        Self { label: source.name(), source, snapshot: None, review: None, error: None }
    }
}
struct Pending {
    index: usize,
    id: u64,
    rx: Receiver<Result<Layer, String>>,
}

pub(super) struct Compare {
    pub open: bool,
    sources: Vec<Entry>,
    targets: Option<Arc<Targets>>,
    index: usize,
    generation: u64,
    pending: Option<Pending>,
    active: Option<Layer>,
    tiles: Tiles,
    mix: bool,
    fraction: f32,
    dragging: bool,
}

impl Compare {
    pub fn new(o: &super::Options) -> Self {
        let sources = layers::sources(o).unwrap_or_default();
        Self {
            open: !sources.is_empty(),
            sources: sources.into_iter().map(Entry::new).collect(),
            targets: None,
            index: 0,
            generation: 0,
            pending: None,
            active: None,

            tiles: Tiles::comparison(),
            mix: false,
            fraction: 0.5,
            dragging: false,
        }
    }
    pub fn change_frame(&mut self) {
        self.generation += 1;
        self.targets = None;
        self.reset();
        for entry in &mut self.sources {
            *entry = Entry::new(entry.source.clone());
            if matches!(entry.source, Source::Survey(..)) {
                entry.error = Some("New field. Select a survey again to request a new cutout.".into());
            }
        }
    }

    fn reset(&mut self) {
        self.tiles.clear();
        self.active = None;
        self.dragging = false;
    }
    pub fn add(&mut self, src: Source) {
        if let Some(i) = self.sources.iter().position(|v| v.source == src) {
            self.index = i;
            self.sources[i].error = None;
        } else {
            if self.sources.len() == 8 {
                self.remove(0);
            }
            self.index = self.sources.len();
            self.sources.push(Entry::new(src));
        }
        self.reset();
    }
    fn remove(&mut self, index: usize) {
        self.sources.remove(index);
        if let Some(job) = &mut self.pending {
            if job.index == index {
                self.generation += 1;
            } else if job.index > index {
                job.index -= 1;
            }
        }
        self.index = self.index.min(self.sources.len().saturating_sub(1));
        self.reset();
    }

    pub fn clear_tiles(&mut self) {
        self.tiles.clear()
    }

    fn poll(&mut self, ctx: &egui::Context, target: &crate::fits::Image, built: &super::Built, offline: bool) {
        if let Some(job) = &self.pending {
            let result = match job.rx.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Disconnected) => Err("Layer worker stopped".into()),
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    return;
                }
            };
            if job.id == self.generation {
                let entry = &mut self.sources[job.index];
                match result {
                    Ok(layer) => {
                        entry.label = layer.label.clone();
                        entry.snapshot = Some(layer.snapshot.clone());
                        entry.review = Some(layer.review.clone());
                        if job.index == self.index {
                            self.active = Some(layer);
                        }
                    }
                    Err(message) => {
                        entry.error = Some(message);
                        entry.review = None;
                    }
                }
            }
            self.pending = None;
        }
        let Some(current) = self.sources.get(self.index) else { return };
        // Check each requested frame once, serially. Only keep the selected
        // full raster, the compact evidence and validated survey responses.
        let index = if self.active.is_none() && current.error.is_none() {
            self.index
        } else if let Some(i) = self.sources.iter().position(|e| e.review.is_none() && e.error.is_none()) {
            i
        } else {
            return;
        };
        let entry = &self.sources[index];
        let (src, saved) = (entry.source.clone(), entry.snapshot.clone());
        if offline && saved.is_none() && matches!(src, Source::Survey(..)) {
            self.sources[index].error = Some("Survey requests disabled by --offline.".into());
            return;
        }
        let targets =
            self.targets.get_or_insert_with(|| Arc::new(Targets::new(&built.data, &built.pixels, target))).clone();
        let (tx, rx) = mpsc::channel();
        let target = target.clone();
        let ctx = ctx.clone();
        let threads = built.threads;
        match std::thread::Builder::new().name("view-overlay".into()).spawn(move || {
            let _ = tx.send(layers::load(&src, &target, threads, &targets, saved.as_ref()));
            ctx.request_repaint();
        }) {
            Ok(_) => self.pending = Some(Pending { id: self.generation, index, rx }),
            Err(e) => self.sources[index].error = Some(e.to_string()),
        }
    }

    fn relation(&self, index: usize, review: &Review) -> &'static str {
        if self.sources[..index].iter().any(|e| e.review.as_ref().is_some_and(|r| r.fingerprint == review.fingerprint))
        {
            "Duplicate layer"
        } else if review.epoch.as_ref().is_some_and(|ep| {
            self.sources[..index].iter().filter_map(|e| e.review.as_ref()?.epoch.as_ref()).any(|old| ep.related(old))
        }) {
            "Related layer"
        } else {
            review.relation
        }
    }

    fn summary(&self, i: usize) -> Summary {
        let mut sum = Summary::default();
        for (index, e) in self.sources.iter().enumerate() {
            if e.error.is_some() {
                sum.failed += 1;
            } else if e.review.is_none() {
                sum.pending += 1;
            } else if let Some(r) = &e.review
                && let Some(Some(g)) = r.grades.get(i)
            {
                sum.add(g.effective(self.relation(index, r)));
            }
        }
        sum
    }

    pub(super) fn verdict(&self, i: usize) -> Option<&'static str> {
        (self.open && !self.sources.is_empty()).then(|| self.summary(i).label())
    }

    pub(super) fn primary(&self, i: usize) -> serde_json::Value {
        let Some(t) = &self.targets else { return serde_json::Value::Null };
        let sum = self.summary(i);
        serde_json::json!({"calibration":t.primary.calibration,"reading":t.primary.readings.get(i),"label":sum.label(),"counts":sum})
    }

    pub(super) fn evidence(&self, i: usize) -> serde_json::Value {
        serde_json::Value::Array(self.sources.iter().enumerate().map(|(index,e)|{
            let mut item=serde_json::json!({"label":e.label,"error":e.error,"pending":e.error.is_none()&&e.review.is_none()});
            if let Some(r)=&e.review {
                item["relation"]=self.relation(index,r).into();
                item["grade"]=serde_json::json!(r.grades.get(i).copied().flatten().map(|g|g.effective(self.relation(index,r))));
                item["geometry"]=serde_json::json!(r.geometry);
                item["calibration"]=serde_json::json!(r.calibration);
                item["epoch_warning"]=serde_json::json!(r.epoch_warning);
                item["check"]=serde_json::json!(r.rows.get(i));
                item["reason"]=serde_json::json!(r.why);
                item["radius_px"]=2.into();
                item["sha256"]=serde_json::json!(e.snapshot.as_ref().map(|s|&s.sha));
            }
            item
        }).collect())
    }

    pub(super) fn checks(&self, ui: &mut egui::Ui, i: usize) {
        if !self.open || self.sources.is_empty() {
            return;
        }
        ui.separator();
        ui.label(super::bold(format!("Other exposures · {}", self.summary(i).label())));
        egui::ScrollArea::vertical()
            .id_salt("other-exposures")
            .max_height((ui.available_height() - 94.).clamp(115., 290.))
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width());
                if let Some(t) = &self.targets
                    && let Some(Some(a)) = t.primary.readings.get(i)
                {
                    ui.label(super::small(format!(
                        "A · {} · aperture radius {:.2}″",
                        t.primary.calibration.band.as_deref().unwrap_or("unknown band"),
                        a.radius_arcsec
                    )));
                    show_photo(ui, Some(a), &t.primary.calibration);
                }
                for (index, e) in self.sources.iter().enumerate() {
                    let Some(r) = &e.review else {
                        ui.label(super::small(format!("{} · {}", e.label, e.error.as_deref().unwrap_or("Checking…"))));
                        continue;
                    };
                    let Some(Some(row)) = r.rows.get(i) else { continue };
                    ui.horizontal(|ui| {
                        if let Some(chart) = r.stamps.get(&i) {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(54., 54.), egui::Sense::hover());
                            if ui.is_rect_visible(rect) {
                                for (k, &v) in chart.iter().enumerate() {
                                    let min = rect.min + egui::vec2((k % SIDE) as f32 * 2., (k / SIDE) as f32 * 2.);
                                    let color = if v == 0 { super::STRIP } else { egui::Color32::from_gray(v) };
                                    ui.painter().rect_filled(Rect::from_min_size(min, egui::vec2(2., 2.)), 0., color);
                                }
                            }
                        }
                        ui.vertical(|ui| {
                            ui.add(egui::Label::new(super::small(&e.label)).truncate()).on_hover_text(&e.label);
                            ui.label(super::bold(row.line()));
                            show_photo(ui, row.photometry.as_ref(), &r.calibration);
                            if let Some(mut g) = r.grades[i] {
                                g = g.effective(self.relation(index, r));
                                ui.label(
                                    super::small(if g.reason == row.state {
                                        g.label.into()
                                    } else {
                                        format!("{} · {}", g.label, g.reason)
                                    })
                                    .color(super::BLUE),
                                )
                                .on_hover_text(self.relation(index, r));
                            }
                            if let Some(why) = &r.why {
                                ui.label(super::small(why));
                            }
                        });
                    });
                }
            });
        ui.label(super::small("Peak within 2 px · Fixed aperture · Review hints only"));
    }
    pub fn drag(&mut self, ctx: &egui::Context, rect: Rect, resp: &egui::Response) -> bool {
        if !self.open || self.mix || self.active.is_none() {
            self.dragging = false;
            return false;
        }
        let x = rect.left() + self.fraction * rect.width();
        let hit = |p: Pos2| (p.x - x).abs() <= 13. && rect.contains(p);
        if resp.drag_started() {
            self.dragging = ctx.input(|i| i.pointer.press_origin().is_some_and(hit));
        }
        let over = resp.hover_pos().is_some_and(hit);
        if self.dragging || over {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal)
        }
        if self.dragging
            && let Some(p) = resp.interact_pointer_pos()
        {
            self.fraction = ((p.x - rect.left()) / rect.width()).clamp(0., 1.);
        }
        let used = self.dragging || (over && resp.clicked());
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.dragging = false
        }
        used
    }
}

impl App {
    pub(super) fn compare_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(image) = &self.built.image else {
            ui.label("Use Field to solve the primary WCS first.");
            return;
        };
        let c = &mut self.compare;
        let label = layers::label(&self.name, image);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 24.).max(60.) * 0.48;
            ui.add_sized(
                [width, 20.],
                egui::Label::new(
                    egui::RichText::new(format!("A   {label}")).color(super::DETECTION).monospace().size(12.),
                )
                .truncate(),
            )
            .on_hover_text(label);
            let mut select = None;
            let mut batch = Vec::new();
            let mut existing = None;
            let mut remove = false;
            let name = c
                .active
                .as_ref()
                .map(|b| b.label.clone())
                .or_else(|| c.sources.get(c.index).map(|e| e.label.clone()))
                .unwrap_or_else(|| "Drop FITS here".into());
            egui::ComboBox::from_id_salt("comparison-layer")
                .width(width)
                .truncate()
                .selected_text(egui::RichText::new(format!("B   {name}")).color(super::ORANGE).monospace().size(12.))
                .show_ui(ui, |ui| {
                    for (i, s) in c.sources.iter().enumerate() {
                        let enabled = !self.offline || s.snapshot.is_some() || matches!(s.source, Source::File(_));
                        if ui.add_enabled(enabled, egui::Button::selectable(i == c.index, s.label.as_str())).clicked() {
                            existing = Some(i);
                        }
                    }
                    if !c.sources.is_empty() {
                        ui.separator();
                        if ui.button("Remove active layer").clicked() {
                            remove = true;
                            ui.close();
                        }
                        ui.separator();
                    }
                    ui.label("Drop a local FITS onto the image.");
                    if self.offline {
                        ui.label("Survey requests disabled by --offline.");
                    } else {
                        ui.label("Request a cutout · sends field centre and size");
                        ui.horizontal(|ui| {
                            ui.label("All three surveys");
                            for band in ["g", "r", "i", "z"] {
                                let group: Vec<_> = crate::cutout::survey::SURVEYS
                                    .iter()
                                    .filter(|s| s.bands().iter().any(|(b, _)| *b == band))
                                    .map(|s| Source::Survey(s, band))
                                    .collect();
                                let extra = group
                                    .iter()
                                    .filter(|source| !c.sources.iter().any(|e| &e.source == *source))
                                    .count();
                                if ui
                                    .add_enabled(c.sources.len() + extra <= 8, egui::Button::new(band))
                                    .on_disabled_hover_text("Remove a layer to make space.")
                                    .clicked()
                                {
                                    batch = group;
                                    ui.close();
                                }
                            }
                        });
                        for s in crate::cutout::survey::SURVEYS {
                            ui.horizontal(|ui| {
                                ui.label(s.name);
                                for (band, _) in s.bands() {
                                    if ui.button(*band).clicked() {
                                        select = Some(Source::Survey(s, band));
                                        ui.close();
                                    }
                                }
                            });
                        }
                    }
                })
                .response
                .on_hover_text(name);
            if remove {
                c.remove(c.index);
            } else if let Some(i) = existing {
                c.index = i;
                c.sources[i].error = None;
                c.reset();
            } else if !batch.is_empty() {
                for src in batch {
                    c.add(src);
                }
            } else if let Some(src) = select {
                c.add(src);
            }
        });
        c.poll(ctx, image, &self.built, self.offline);
        ui.horizontal(|ui| {
            if c.pending.is_some() && c.active.is_none() && c.sources.get(c.index).is_some_and(|e| e.error.is_none()) {
                ui.spinner();
                ui.label("Aligning layer B…");
            } else if let Some(e) = c.sources.get(c.index).and_then(|e| e.error.as_ref()) {
                ui.add(egui::Label::new(egui::RichText::new(e).color(super::ORANGE)).truncate()).on_hover_text(e);
            } else if let Some(layer) = &c.active {
                ui.selectable_value(&mut c.mix, false, "Split");
                ui.selectable_value(&mut c.mix, true, "Blend");
                ui.add(egui::Slider::new(&mut c.fraction, 0. ..=1.).show_value(false)).on_hover_text(if c.mix {
                    "Opacity of B"
                } else {
                    "Position of divider"
                });
                if ui.button(format!("{:.0}%", 100. * c.fraction)).on_hover_text("Reset to 50%").clicked() {
                    c.fraction = 0.5;
                }
                let info = format!("B {:.1}% · Blue gaps · Readout A · {}", 100. * layer.coverage, layer.credit);
                ui.add(egui::Label::new(egui::RichText::new(&info).color(STRIP_DIM).size(12.)).truncate())
                    .on_hover_text(info);
            } else {
                ui.label("Drop a FITS with sky coordinates or select B. Measurements stay on A.");
            }
        });
    }

    pub(super) fn paint_comparison(
        &mut self,
        p: &egui::Painter,
        view: View,
        centre: (f64, f64),
        corners: &[((f64, f64), Pos2)],
    ) {
        let (w, h) = self.size();
        let c = &mut self.compare;
        if !c.open {
            return;
        }
        let Some(layer) = &c.active else { return };
        let rect = p.clip_rect();
        let x = rect.left() + c.fraction * rect.width();
        let mut clip = rect;
        if !c.mix {
            clip.min.x = x;
        }
        let mut paint = p.with_clip_rect(clip);
        if c.mix {
            paint.set_opacity(c.fraction);
        }
        let raster = Raster {
            pixels: &layer.pixels,
            w,
            h,
            bin: self.built.bin,
            map: layer.stats.mapping(self.stretch, None, self.contrast),
        };
        c.tiles.paint(
            &paint,
            Field { raster, invert: self.invert, diffuse: None },
            view,
            centre,
            corners,
            &[0, 1, 2, 0, 2, 3],
        );
        if !c.mix {
            p.vline(x, rect.y_range(), Stroke::new(1.7, super::ORANGE));
            let handle = Pos2::new(x, rect.top() + 0.18 * rect.height() + 14.);
            p.circle_filled(handle, 14., super::ORANGE);
            p.text(handle, egui::Align2::CENTER_CENTER, "‹ ›", egui::FontId::proportional(17.), super::INK);
        }
    }
}
