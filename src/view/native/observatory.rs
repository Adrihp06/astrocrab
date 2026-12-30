//! Observatory mode shares the viewer's WCS, selection, stretch and navigation.
//! Each analysis gets its own reply channel and immutable scan identity.
mod analysis;
mod ledger;
mod panel;
mod plot;
mod reference;
mod report;
mod task;

use super::{
    ACCENT, App, BLUE, DETECTION, INK, MUTED, ORANGE, Options, PICK_SCREEN, Pos2, RULE, STRIP, Sel, Stroke, basename,
    bold, egui, fmt, main_button, mono, pixel_of, series, shortcut, small,
};
use crate::{geo::Position, observations};
use analysis::{Curve, Input, Scan, Slice, Survey};
use ledger::Ledger;
use reference::Pair;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use task::{Control, Task};

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn number(v: &Value) -> usize {
    v.as_u64().unwrap_or_default() as usize
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("—")
}
fn words(v: &Value) -> String {
    text(v).replace('_', " ")
}
fn strings(v: &Value) -> String {
    list(v).iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    Shortlist,
    Unmatched,
    Repeats,
    Tracks,
    All,
    Saved,
    Drafts,
}

impl Filter {
    const CHOICES: [(Self, &'static str); 7] = [
        (Self::Shortlist, "For review"),
        (Self::Unmatched, "No local match"),
        (Self::Repeats, "Repeats"),
        (Self::Tracks, "Motion"),
        (Self::All, "All positions"),
        (Self::Saved, "Saved"),
        (Self::Drafts, "Drafts"),
    ];
    fn label(self) -> &'static str {
        Self::CHOICES.iter().find(|(k, _)| *k == self).unwrap().1
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Pane {
    #[default]
    Review,
    Curve,
    Reference,
    Motion,
}

#[derive(Default, Clone)]
struct Evidence {
    curve: Option<Arc<Curve>>,
    pair: Option<Arc<Pair>>,
    previous_curve: bool,
    previous_pair: bool,
}

impl Evidence {
    fn check(&self) -> Result<(), String> {
        if let Some(stars) = self.curve.as_ref().and_then(|c| c.stars.as_ref()) {
            stars.check()?;
        }
        if let Some(pair) = &self.pair {
            pair.reference.check()?;
        }
        Ok(())
    }
    fn describe(&self) -> Value {
        json!({
            "previous_curve":self.previous_curve,"previous_comparison":self.previous_pair,
            "aperture_px":self.curve.as_ref().map(|c|c.doc["radius_px"].to_string()),
            "comparison_stars":self.curve.as_ref().and_then(|c|c.stars.as_ref()).map(Input::describe),
            "comparison":self.pair.as_ref().map(|p|json!({
                "science_frame":p.science,"reference":p.reference.describe(),
                "part":p.doc["reference"]["image"]["part"],"plane":p.doc["reference"]["image"]["plane"]
            }))
        })
    }
}

struct Review {
    survey: Arc<Survey>,
    ledger: Ledger,
    filter: Filter,
    queue: Vec<usize>,
    cursor: usize,
    evidence: Evidence,
    textures: Option<[egui::TextureHandle; 2]>,
    group: usize,
    relative: bool,
    focus: bool,
    last: Option<usize>,
}

impl Review {
    fn new(survey: Survey) -> Self {
        let ledger = Ledger::read(&survey, Path::new("."));
        let mut r = Self {
            survey: Arc::new(survey),
            ledger,
            filter: Filter::All,
            queue: vec![],
            cursor: 0,
            evidence: Evidence::default(),
            textures: None,
            group: 1,
            relative: false,
            focus: true,
            last: None,
        };
        for f in [Filter::Shortlist, Filter::Unmatched, Filter::Repeats, Filter::All] {
            r.filter(f);
            if !r.queue.is_empty() {
                break;
            }
        }
        r
    }

    fn filter(&mut self, filter: Filter) {
        self.filter = filter;
        self.queue = self
            .survey
            .rows()
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                let yes = match filter {
                    Filter::Shortlist => row["review"] == true,
                    Filter::Unmatched => row["catalogue"] == "no_entry_in_local_files",
                    Filter::Repeats => row["state"] == "repeated",
                    Filter::Tracks => !Survey::track_ids(row).is_empty(),
                    Filter::All => true,
                    Filter::Saved => self.ledger.saved.contains_key(&i),
                    Filter::Drafts => self.ledger.drafts.contains_key(&i),
                };
                yes.then_some(i)
            })
            .collect();
        self.cursor = 0;
        self.focus = true;
    }

    fn step(&mut self, dir: isize) {
        if !self.queue.is_empty() {
            self.cursor = (self.cursor as isize + dir).rem_euclid(self.queue.len() as isize) as usize;
            self.focus = true;
        }
    }

    fn current(&self) -> Option<usize> {
        self.queue.get(self.cursor).copied()
    }

    fn frame(&self, app: &App) -> Option<usize> {
        let n = self.survey.indices.iter().position(|&i| i == app.series.current)? + 1;
        let f = self.survey.frame(n);
        (app.built.sha256.as_deref() == f["sha256"].as_str()
            && f["part"] == app.built.part
            && f["plane"] == app.built.plane)
            .then_some(n)
    }

    fn position(&self, index: usize, frame: usize, pane: Pane) -> Option<Position> {
        if pane == Pane::Motion
            && let Some(track) = self.survey.track(&self.survey.rows()[index])
        {
            let member = list(&track["detections"]).iter().find(|d| d["frame"] == frame)?;
            return observations::field_pos(member).ok();
        }
        self.survey.target(index).ok()
    }

    fn update(&mut self, app: &mut App, pane: Pane) {
        let frame = self.frame(app);
        if frame != self.last {
            self.focus = true;
            self.last = frame;
        }
        if !self.focus {
            return;
        }
        self.focus = false;
        app.sel = None;
        let (Some(index), Some(frame)) = (self.current(), frame) else {
            return;
        };
        let Some(xy) = self.position(index, frame, pane).and_then(|p| project(app, p)) else {
            return;
        };
        let (x, y) = xy;
        app.sel = Some(Sel { x, y, cands: vec![], chosen: None });
        app.view.cx = x;
        app.view.cy = y;
        app.view.zoom = app.view.zoom.max(4.);
        app.touched = true;
        app.fitted = true;
    }
}

fn project(app: &App, p: Position) -> Option<(f64, f64)> {
    let image = app.built.image.as_ref()?;
    let (x, y) = image.sky().to_pixel(p.ra, p.dec)?;
    let (w, h) = app.size();
    pixel_of(x, y, w, h)?;
    (image.at(x, y).ok()?.separation(&p) < 0.01).then_some((x, y))
}

enum Reply {
    Scanned(Box<Review>),
    Measured(Arc<Curve>),
    Compared(Arc<Pair>),
    Save(Vec<u8>),
    Export(Vec<u8>),
}

/// Viewer overlays can belong to a different catalogue, threshold or plane.
#[derive(Default)]
pub(super) struct Layers {
    detections: bool,
    catalogue: bool,
    labels: bool,
}

impl Layers {
    pub fn toggle(&mut self, d: bool, c: bool, l: bool) {
        self.detections ^= d;
        self.catalogue ^= c;
        self.labels ^= l;
    }

    pub fn menu(&mut self, ui: &mut egui::Ui) {
        ui.label(small("At the selected scan position"));
        ui.checkbox(&mut self.detections, "Detections (D)");
        ui.checkbox(&mut self.catalogue, "Catalogue neighbours (C)");
        ui.checkbox(&mut self.labels, "Labels (L)");
    }

    fn paint(&self, row: &Value, frame: usize, painter: &egui::Painter, visible: &impl Fn(Position) -> Option<Pos2>) {
        let label = |p: Pos2, s: &str, colour| {
            if self.labels {
                painter.text(p, egui::Align2::CENTER_TOP, s, egui::FontId::monospace(12.), colour);
            }
        };
        if self.catalogue {
            for n in list(&row["neighbours"]) {
                if let Some(p) = observations::field_pos(n).ok().and_then(visible) {
                    let x = egui::vec2(11., 0.);
                    let y = egui::vec2(0., 11.);
                    painter.add(egui::Shape::closed_line(
                        vec![p - x, p - y, p + x, p + y],
                        Stroke::new(1.6, super::CATALOGUE),
                    ));
                    label(p + egui::vec2(0., 20.), text(&n["name"]), super::CATALOGUE);
                }
            }
        }
        if self.detections
            && let Some(record) = list(&row["records"]).iter().find(|r| r["frame"] == frame)
        {
            for hit in list(&record["detections"]) {
                if let Some(p) = observations::field_pos(hit).ok().and_then(visible) {
                    painter.circle_stroke(p, 5., Stroke::new(1.5, DETECTION));
                    label(p - egui::vec2(0., 36.), &format!("D{}", hit["id"]), DETECTION);
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Observatory {
    pub open: bool,
    pub layers: Layers,
    setup: bool,
    catalogue: String,
    threshold: f32,
    radius: Option<f64>,
    comparison: String,
    reference: String,
    reference_part: Option<usize>,
    reference_plane: usize,
    pane: Pane,
    review: Option<Box<Review>>,
    job: Option<Task>,
    notice: String,
}

impl Observatory {
    pub fn new(o: &Options) -> Self {
        Self {
            setup: true,
            catalogue: o.catalogue.first().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            threshold: o.threshold.as_deref().and_then(|s| s.parse().ok()).unwrap_or(5.),
            radius: o.match_radius.as_deref().and_then(|s| s.parse().ok()),
            reference_plane: 1,
            ..Default::default()
        }
    }

    pub fn reviewing(&self) -> bool {
        self.open && !self.setup && self.review.is_some()
    }

    fn change(&mut self, update: impl FnOnce(&mut Review)) {
        if self.job.is_some() {
            return;
        }
        if let Some(r) = &mut self.review {
            let old = r.current();
            update(r);
            if old != r.current() {
                r.evidence = Evidence::default();
                r.textures = None;
                self.notice.clear();
            }
        }
    }

    pub fn dropped(&mut self, path: &Path) {
        if self.job.is_some() {
            return;
        }
        let Some(p) = path.to_str() else {
            self.notice = "Choose a UTF-8 path.".into();
            return;
        };
        if self.setup {
            self.catalogue = p.into();
        } else if self.pane == Pane::Curve {
            self.comparison = p.into();
        } else {
            self.pane = Pane::Reference;
            self.reference = p.into();
            if let Some(r) = &mut self.review {
                r.focus = true;
            }
        }
    }

    fn launch(
        &mut self,
        ctx: &egui::Context,
        label: &'static str,
        work: impl FnOnce(&Control) -> Result<Reply, String> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        self.notice.clear();
        match Task::start(ctx, label, work) {
            Ok(task) => self.job = Some(task),
            Err(e) => self.notice = e,
        }
    }

    fn analyse(&mut self, ctx: &egui::Context, work: impl FnOnce(&Control) -> Result<Reply, String> + Send + 'static) {
        let Some(r) = &mut self.review else {
            return;
        };
        let label = match self.pane {
            Pane::Curve => {
                r.evidence.previous_curve = r.evidence.curve.is_some();
                "Measuring"
            }
            Pane::Reference => {
                r.evidence.previous_pair = r.evidence.pair.is_some();
                "Comparing"
            }
            _ => return,
        };
        self.launch(ctx, label, work);
    }

    fn submit(&mut self, ctx: &egui::Context, export: bool) {
        let Some(r) = &self.review else {
            return;
        };
        let Some(index) = r.current() else {
            return;
        };
        let survey = r.survey.clone();
        let decision = r.ledger.decision(index);
        let saved = r.ledger.saved.get(&index) == Some(&decision);
        let evidence = r.evidence.clone();
        self.launch(ctx, "Checking inputs", move |worker| {
            survey.check(worker)?;
            evidence.check()?;
            if export {
                report::html(&survey, index, &decision, saved, &evidence).map(Reply::Export)
            } else {
                ledger::record(&survey, index, &decision, evidence.describe()).map(Reply::Save)
            }
        });
    }

    fn finish(&mut self, reply: Reply) -> Result<String, String> {
        if let Reply::Scanned(mut r) = reply {
            if let Some(old) = &self.review {
                r.ledger.restore_drafts(&old.ledger, &old.survey, &r.survey)?;
                if !r.ledger.drafts.is_empty() {
                    r.filter(Filter::Drafts);
                }
            }
            let message = format!(
                "{} positions · {} for review · {} saved",
                r.survey.rows().len(),
                r.survey.doc["for_review"],
                r.ledger.saved.len()
            );
            self.review = Some(r);
            self.setup = false;
            self.pane = Pane::Review;
            return Ok(message);
        }
        let r = self.review.as_mut().ok_or("No scan")?;
        let i = r.current().ok_or("No active candidate")?;
        match reply {
            Reply::Scanned(_) => unreachable!(),
            Reply::Measured(c) => {
                if r.evidence.curve.is_some()
                    && !list(&c.doc["points"]).iter().any(|point| point["target"]["aperture"]["flux"].is_number())
                {
                    return Err("No target flux measured. Check aperture size and image coverage.".into());
                }
                r.group = 1;
                r.relative = list(&c.doc["points"]).iter().any(|p| p["group"] == 1 && p["relative_flux"].is_number());
                r.evidence.curve = Some(c);
                r.evidence.previous_curve = false;
                Ok(format!("Measured object {}", i + 1))
            }
            Reply::Compared(p) => {
                if r.evidence.pair.is_some()
                    && let Some(reason) = p.doc["rejected"]["cause"].as_str()
                {
                    return Err(format!("Comparison rejected. {reason}"));
                }
                r.textures = None;
                let message = format!("Compared exposure {} · {}", p.science, text(&p.doc["status"]));
                r.evidence.pair = Some(p);
                r.evidence.previous_pair = false;
                Ok(message)
            }
            Reply::Save(bytes) => {
                let name = r.ledger.save(&r.survey, i, &bytes, Path::new("."))?;
                eprintln!("Saved {name}");
                Ok(format!("Saved object {} · {}", i + 1, r.ledger.decision(i).label()))
            }
            Reply::Export(bytes) => {
                let name = report::save(&r.survey, i, &bytes)?;
                eprintln!("Saved {name}");
                Ok(format!("Saved {name}"))
            }
        }
    }

    fn poll(&mut self, ctx: &egui::Context, verbose: bool) {
        let Some(result) = self.job.as_ref().and_then(|j| j.poll(ctx)) else {
            return;
        };
        self.job = None;
        self.notice = result.and_then(|reply| self.finish(reply)).unwrap_or_else(|e| format!("Stopped. {e}"));
        if verbose {
            eprintln!("Observatory · {}", self.notice);
        }
    }

    fn cancel(&mut self) {
        if self.job.take().is_some() {
            self.notice = "Analysis cancelled.".into();
        }
    }

    pub fn paint(&self, app: &App, painter: &egui::Painter, screen: &impl Fn(f64, f64) -> Pos2) {
        if !self.reviewing() {
            return;
        }
        let Some(r) = &self.review else {
            return;
        };
        let (Some(i), Some(frame)) = (r.current(), r.frame(app)) else {
            return;
        };
        let row = &r.survey.rows()[i];
        let visible = |p: Position| project(app, p).map(|(x, y)| screen(x, y));
        self.layers.paint(row, frame, painter, &visible);
        if self.pane == Pane::Motion
            && let Some(track) = r.survey.track(row)
        {
            let mut last = None;
            for d in list(&track["detections"]) {
                let Some(pos) = observations::field_pos(d).ok().and_then(visible) else {
                    last = None;
                    continue;
                };
                if let Some(prev) = last {
                    painter.line_segment([prev, pos], Stroke::new(1.3, DETECTION));
                }
                last = Some(pos);
                painter.circle_stroke(pos, 6., Stroke::new(1.8, DETECTION));
                painter.text(
                    pos + egui::vec2(0., 10.),
                    egui::Align2::CENTER_TOP,
                    d["frame"].to_string(),
                    egui::FontId::monospace(13.),
                    DETECTION,
                );
            }
        }
        let Some(p) = r.position(i, frame, self.pane).and_then(visible) else {
            return;
        };
        let mut radius = 16.;
        if self.pane == Pane::Curve {
            let aperture =
                r.evidence.curve.as_ref().and_then(|c| c.doc["radius_px"].as_f64()).unwrap_or(app.inspect.radius);
            let (inner, outer) = crate::aperture::annulus(aperture);
            for rad in [inner, outer] {
                painter.circle_stroke(p, (rad * app.view.zoom) as f32, Stroke::new(1., DETECTION));
            }
            radius = (aperture * app.view.zoom) as f32;
        }
        painter.circle_stroke(p, radius, Stroke::new(1.8, ORANGE));
        let label = if self.pane == Pane::Motion {
            p + egui::vec2(8., -radius - 20.)
        } else {
            p + egui::vec2(radius + 5., -12.)
        };
        let galley = painter.layout_no_wrap(format!("#{}", row["id"]), egui::FontId::monospace(13.), INK);
        painter.rect_filled(egui::Rect::from_min_size(label, galley.size()).expand(3.), 3., ORANGE);
        painter.galley(label, galley, INK);
    }
}

impl App {
    pub(super) fn toggle_observatory(&mut self) {
        self.survey.close();
        self.close_actions();
        self.observatory.open = !self.observatory.open;
        if self.show_diffuse && self.built.diffuse.is_some() {
            self.texture.clear();
        }
        self.observatory.cancel();
        self.keys_open = false;
        if self.observatory.open {
            self.stop_blink();
            self.cancel();
            self.show_object();
            self.message = None;
            if let Some(r) = &mut self.observatory.review {
                r.focus = true;
            }
        }
    }

    pub(super) fn observatory_button(&mut self, ui: &mut egui::Ui) {
        if ui
            .selectable_label(self.observatory.open, bold("Observatory").size(13.).color(BLUE))
            .on_hover_text("Search and review local exposures (O)")
            .clicked()
        {
            self.toggle_observatory();
        }
    }

    pub(super) fn observatory_panel(&mut self, ui: &mut egui::Ui) {
        let mut obs = std::mem::take(&mut self.observatory);
        obs.poll(ui.ctx(), self.series.verbose);
        obs.panel(ui, self);
        if obs.reviewing()
            && let Some(r) = &mut obs.review
        {
            r.update(self, obs.pane);
        }
        self.observatory = obs;
    }

    pub(super) fn observatory_pick(&mut self, x: f64, y: f64) {
        let Some(r) = &self.observatory.review else {
            return;
        };
        let Some(frame) = r.frame(self) else {
            return;
        };
        let mut nearby = r.queue.iter().enumerate().filter_map(|(k, &i)| {
            let (u, v) = project(self, r.position(i, frame, self.observatory.pane)?)?;
            let d = (x - u).hypot(y - v) * self.view.zoom;
            (d < PICK_SCREEN).then_some((k, d))
        });
        if let Some((k, _)) = nearby.next() {
            if nearby.next().is_some() {
                self.observatory.notice = "Several positions. Zoom in or use the arrows.".into();
                return;
            }
            self.observatory.change(|r| {
                r.cursor = k;
                r.focus = true;
            });
        } else {
            self.observatory.notice = "No position in this queue at the click.".into();
        }
    }

    pub(super) fn observatory_keys(&mut self, ctx: &egui::Context, esc: bool) -> bool {
        let key = |key| ctx.input(|i| shortcut(&i.events, key, egui::Modifiers::NONE));
        if key(egui::Key::O) {
            self.toggle_observatory();
            return true;
        }
        if !self.observatory.open {
            return false;
        }
        if esc {
            if self.observatory.job.is_some() {
                self.observatory.cancel();
            } else if self.series.blink.is_some() {
                self.stop_blink();
            } else {
                self.toggle_observatory();
            }
            return true;
        }
        if self.observatory.reviewing() && self.observatory.job.is_none() {
            let delta = isize::from(key(egui::Key::ArrowRight)) - isize::from(key(egui::Key::ArrowLeft));
            if delta != 0 {
                self.observatory.change(|r| r.step(delta));
            }
            if key(egui::Key::M) {
                self.observatory.change(|r| r.filter(Filter::Tracks));
                self.observatory.pane = Pane::Motion;
            }
            if key(egui::Key::V) {
                self.observatory.change(|r| r.filter(Filter::Shortlist));
                self.observatory.pane = Pane::Review;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;
