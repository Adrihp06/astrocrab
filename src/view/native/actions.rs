//! Offline, single-frame tools. Jobs are owned by the active frame. A worker
//! can return new evidence, but only the window can accept it or save it.
mod files;
mod panel;
mod plan;
mod preview;
mod worker;

use super::{
    ACCENT, App, BLUE, DETECTION, MUTED, ORANGE, Options, Pos2, Sel, Stroke, basename, bold, egui, fmt, main_button,
    mono, pixel_of, shortcut, small,
};
use crate::view::footprints;
use plan::{Format, Frame, Plan, Settings, Tool};
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};
use worker::{ResultView, Task};

#[derive(Default)]
pub(super) struct Actions {
    pub open: bool,
    settings: Settings,
    job: Option<Task>,
    result: Option<ResultView>,
    texture: Option<egui::TextureHandle>,
    checked: Option<Instant>,
    overlay: bool,
    notice: String,
}

impl Actions {
    pub fn new(o: &Options) -> Self {
        Self { settings: Settings::new(o), overlay: true, ..Default::default() }
    }

    pub(super) fn cancel(&mut self) {
        if self.job.take().is_some() {
            self.notice = "Cancelled. No file saved.".into();
        }
    }

    fn reset(&mut self) {
        self.cancel();
        self.result = None;
        self.texture = None;
        self.notice.clear();
    }

    pub fn set_field_report(&mut self, path: Option<&Path>) {
        if self.settings.bind(path.and_then(Path::to_str)) && self.settings.tool.catalogue() {
            self.reset();
        }
    }
    pub fn set_catalogue(&mut self, path: Option<&Path>) {
        let Some(value) = path.map_or(Some(""), Path::to_str) else {
            self.set_catalogue(None);
            self.notice = "Choose a UTF-8 catalogue path.".into();
            return;
        };
        if self.settings.catalogue != value {
            if self.settings.tool.catalogue() {
                self.reset();
            }
            self.settings.catalogue = value.into();
        }
    }

    pub fn dropped(&mut self, path: &Path) {
        if self.job.is_some() {
            return;
        }
        if self.settings.tool == Tool::Compare {
            if let Some(p) = path.to_str() {
                self.settings.reference = p.into();
                self.settings.hdu = None;
                self.settings.plane = 1;
                self.reset();
            } else {
                self.notice = "Choose a UTF-8 reference path.".into();
            }
        } else if self.settings.tool.catalogue() {
            self.settings.use_field_report = false;
            self.set_catalogue(Some(path));
        } else {
            self.notice = "Drop a reference in Compare or a catalogue in Check or Export.".into();
        }
    }

    pub fn layer(&self) -> Option<&footprints::Layer> {
        if self.open && self.overlay { self.result.as_ref()?.layer.as_ref() } else { None }
    }

    fn validate(plan: &Plan, app: &App) -> Result<(), String> {
        if plan.frame != Frame::current(app) || (plan.target.is_some() && plan.target != plan::target(app)) {
            return Err("Selection changed. Run again for the current target.".into());
        }
        app.check_origin()?;
        Ok(())
    }

    fn poll(&mut self, app: &mut App, ctx: &egui::Context) {
        if let Some(job) = &mut self.job {
            if let Err(e) = Self::validate(&job.plan, app) {
                self.reset();
                self.notice = e;
                app.texture.clear();
                return;
            }
            if let Some(reply) = job.poll() {
                self.job = None;
                match reply.and_then(|mut result| {
                    result.publish()?;
                    Ok(result)
                }) {
                    Ok(result) => {
                        if app.series.verbose {
                            eprintln!(
                                "Tools · {} ready · HDU {} plane {}{}",
                                result.plan.command,
                                result.plan.frame.part,
                                result.plan.frame.plane,
                                result.saved.as_ref().map_or_else(String::new, |s| format!(" · saved {s}"))
                            );
                        }
                        self.notice.clear();
                        self.texture = None;
                        self.result = Some(result);
                        self.checked = Some(Instant::now());
                        self.overlay = true;
                        app.texture.clear();
                    }
                    Err(e) => {
                        self.notice = format!("Stopped. {e}");
                        if app.series.verbose {
                            eprintln!("Tools · {}", self.notice);
                        }
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        if let Some(result) = &self.result {
            let check = Self::validate(&result.plan, app).and_then(|_| {
                if self.checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
                    self.checked = Some(Instant::now());
                    result.inputs.check()?;
                }
                Ok(())
            });
            if let Err(e) = check {
                self.reset();
                self.notice = e;
                if app.series.verbose {
                    eprintln!("Tools · {}", self.notice);
                }
                app.texture.clear();
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
    }

    pub fn paint(&self, app: &App, p: &egui::Painter, screen: &impl Fn(f64, f64) -> Pos2) {
        if !self.open {
            return;
        }
        if let Some(s) = &app.sel {
            let at = app.target().map_or_else(|| screen(s.x, s.y), |(x, y, _)| screen(x, y));
            let d = egui::vec2(6., 0.);
            let v = egui::vec2(0., 6.);
            for vec in [d, v] {
                p.line_segment([at - vec, at + vec], Stroke::new(1.3, ORANGE));
            }
        }
        if self.overlay
            && let Some(result) = &self.result
            && result.plan.tool == Tool::Compare
        {
            for hit in residuals(&result.doc) {
                if let Some((x, y)) = point(hit) {
                    let pos = screen(x, y);
                    let color = if hit["sign"] == "positive" { ORANGE } else { DETECTION };
                    p.circle_stroke(pos, 10., Stroke::new(1.7, color));
                }
            }
        }
        if self.settings.tool == Tool::Cutout
            && let Some([ra, dec]) = plan::target(app)
            && let Some(image) = &app.built.image
        {
            let centre = crate::geo::Position { ra, dec };
            let half = self.settings.size * 500.;
            let mut last = None;
            // Sample all four sides in the tangent plane, including rotation
            // and local WCS distortion. This is a guide to the output area.
            for i in 0..=64 {
                let t = 2. * (i % 16) as f64 / 16. - 1.;
                let (east, north) = match i / 16 {
                    0 => (t, -1.),
                    1 => (1., t),
                    2 => (-t, 1.),
                    3 => (-1., -t),
                    _ => (-1., -1.),
                };
                let sky = centre.moved(east * half, north * half, 1.);
                let next = image.sky().to_pixel(sky.ra, sky.dec).map(|(x, y)| screen(x, y));
                if let (Some(a), Some(b)) = (last, next) {
                    p.line_segment([a, b], Stroke::new(1.5, ORANGE));
                }
                last = next;
            }
        }
    }
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("—")
}
fn point(row: &Value) -> Option<(f64, f64)> {
    Some((row["x"].as_f64()?, row["y"].as_f64()?))
}
fn residuals(doc: &Value) -> impl Iterator<Item = &Value> {
    let d = &doc["residuals"];
    list(&d["candidates"]).iter().chain(list(&d["negative_candidates"]))
}

impl App {
    pub(super) fn invalidate_actions(&mut self) {
        self.actions.reset();
        self.actions.set_field_report(None);
        self.texture.clear();
    }
    pub(super) fn close_actions(&mut self) {
        if self.actions.open {
            self.actions.open = false;
            self.actions.cancel();
            self.texture.clear();
            self.keys_open = false;
        }
    }
    pub(super) fn compare_plate(&mut self, reference: String, part: usize, plane: usize) {
        self.toggle_actions();
        self.actions.reset();
        self.actions.settings.tool = Tool::Compare;
        self.actions.settings.reference = reference;
        self.actions.settings.hdu = Some(part);
        self.actions.settings.plane = plane;
        self.actions.notice =
            "Astrometric reference selected. Verify the band and observation dates before subtraction.".into();
    }

    fn toggle_actions(&mut self) {
        self.survey.close();
        if self.actions.open {
            self.close_actions();
            return;
        }
        if self.observatory.open {
            self.toggle_observatory();
        }
        self.show_object();
        self.cancel();
        self.stop_blink();
        self.keys_open = false;
        self.message = None;
        self.actions.open = true;
        self.actions.checked = None;
        if let Some(result) = &self.actions.result
            && let Err(e) = Actions::validate(&result.plan, self).and_then(|_| result.inputs.check())
        {
            self.actions.reset();
            self.actions.notice = e;
        }
        if self.built.large.is_some() {
            self.actions.settings.tool = Tool::Cutout;
        }
        self.texture.clear();
    }
    pub(super) fn actions_button(&mut self, ui: &mut egui::Ui) {
        if ui
            .selectable_label(self.actions.open, bold("Tools").size(13.).color(BLUE))
            .on_hover_text("Check, measure and export this frame (A)")
            .clicked()
        {
            self.toggle_actions();
        }
    }
    pub(super) fn actions_key(&mut self, ctx: &egui::Context, esc: bool) -> bool {
        if ctx.input(|i| shortcut(&i.events, egui::Key::A, egui::Modifiers::NONE)) {
            self.toggle_actions();
            return true;
        }
        if esc && self.actions.open {
            if self.actions.job.is_some() {
                self.actions.cancel();
            } else if self.series.blink.is_some() {
                self.stop_blink();
            } else {
                self.close_actions();
            }
            return true;
        }
        false
    }
    pub(super) fn poll_actions(&mut self, ctx: &egui::Context) {
        if self.actions.open {
            let mut actions = std::mem::take(&mut self.actions);
            actions.poll(self, ctx);
            self.actions = actions;
        }
    }
    pub(super) fn actions_panel(&mut self, ui: &mut egui::Ui) {
        let mut actions = std::mem::take(&mut self.actions);
        let link = actions.panel(ui, self);
        self.actions = actions;
        if let Some(link) = link {
            self.close_actions();
            match link {
                panel::Link::Process => self.show_process(),
                panel::Link::Series => self.toggle_observatory(),
                panel::Link::Inspector => self.show_object(),
            }
        }
    }
}

#[cfg(test)]
mod tests;
