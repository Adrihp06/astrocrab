//! At most two decoded frames. While the user looks at one, decode the
//! other off the UI thread, reusing the retiring frame's buffer.
use super::layers::{Compare, session::Saved};
use super::{App, Built, Options, Stretch, View, basename, egui, large::FullPlane, mono, pixel_of, shortcut, small};
use crate::{fits, geo::Position, view};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Slice {
    pub index: usize,
    pub part: Option<usize>,
    pub plane: usize,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    comparison: Option<Saved>,
    schema: String,
    version: u8,
    file: String,
    sha256: String,
    part: usize,
    plane: usize,
    offline: bool,
    viewport: View,
    target: Option<[f64; 2]>,
    sky_deg: Option<[f64; 2]>,
    ruler: Option<[f64; 2]>,
    aperture_px: f64,
    stretch: Stretch,
    #[serde(default)]
    contrast: Option<f64>,
    range: Option<[f32; 2]>,
    invert: bool,
    marks: [bool; 3],
}

pub(super) struct Plan {
    files: Vec<String>,
    index: usize,
    restore: Option<Session>,
    comparison: Option<Compare>,
}

pub(super) fn prepare(o: &Options) -> Result<(Options, Plan), String> {
    let files = fits::paths(std::slice::from_ref(&o.image))?;
    if std::path::Path::new(&o.image).is_dir() && o.online {
        return Err("select one file for --online. A folder opens locally and Query is available on request".into());
    }
    let mut input = o.clone();
    let mut index = 0;
    let mut restore = None;
    let mut comparison = None;
    if let Some(path) = &o.session {
        if o.plane != 1 {
            return Err("a saved session already specifies its plane".into());
        }
        let mut bytes = Vec::new();
        if !path.is_file() {
            return Err(format!("{} is not a session file", path.display()));
        }
        std::fs::File::open(path)
            .and_then(|f| f.take((64 << 20) + 1).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        if bytes.len() > 64 << 20 {
            return Err("session is too large".into());
        }
        let s: Session = serde_json::from_slice(&bytes).map_err(|e| format!("session: {e}"))?;
        if s.schema != "astrocrab.view.session"
            || !matches!((s.version, s.comparison.is_some()), (1, false) | (2, true))
        {
            return Err("unknown session format".into());
        }
        index = files
            .iter()
            .position(|f| basename(f) == s.file)
            .ok_or("the saved file is not in this folder or has been renamed")?;
        input.part = Some(s.part);
        input.plane = s.plane;
        input.offline |= s.offline;
        input.image = files[index].clone();
        if let Some(c) = &s.comparison {
            comparison = Some(c.prepare(&mut input)?);
        }
        restore = Some(s);
    }
    input.image = files[index].clone();
    Ok((input, Plan { files, index, restore, comparison }))
}

#[derive(Clone)]
enum ReadFrame {
    Switch,
    Saved(Box<Options>),
    Original(Option<FullPlane>),
    Full(FullPlane),
}

struct Pending {
    kind: ReadFrame,
    slice: Slice,
    receive: Receiver<Result<Built, String>>,
}

pub(super) struct Series {
    options: Options,
    // Per-frame choices must not change the defaults for other files.
    pub(super) evidence: Option<Box<Options>>,
    pub verbose: bool,
    pub(super) files: Vec<String>,
    pub(super) current: usize,
    layer_slice: Option<(usize, usize)>,
    pending: Option<Pending>,
    promoted: Option<FullPlane>,
    pub previous: Option<(String, Box<super::blink::Plane>)>,
    pub blink: Option<super::blink::Blink>,
}

impl Series {
    pub(super) fn loading(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn full_status(&self) -> Option<&'static str> {
        match &self.pending.as_ref()?.kind {
            ReadFrame::Full(full) => Some(full.status()),
            _ => None,
        }
    }

    pub(super) fn new(o: &Options, verbose: bool) -> Self {
        Self {
            options: o.clone(),
            evidence: None,
            verbose,
            files: vec![o.image.clone()],
            current: 0,
            layer_slice: None,
            pending: None,
            promoted: None,
            previous: None,
            blink: None,
        }
    }
}

fn sky(b: &Built, (x, y): (f64, f64)) -> Option<Position> {
    let s = b.image.as_ref()?.sky();
    let (a, d) = s.to_sky(x, y);
    let p = Position::new(a, d).ok()?;
    let (u, v) = s.to_pixel(a, d)?;
    ((u - x).hypot(v - y) < 0.001).then_some(p)
}

fn transfer(a: &Built, b: &Built, pos: (f64, f64)) -> Option<(f64, f64)> {
    let p = sky(a, pos)?;
    let xy = b.image.as_ref()?.sky().to_pixel(p.ra, p.dec)?;
    let q = sky(b, xy)?;
    let (w, h) = (b.data["width"].as_u64()? as usize, b.data["height"].as_u64()? as usize);
    pixel_of(xy.0, xy.1, w, h)?;
    (p.separation(&q) < 0.01).then_some(xy)
}

/// A stack and its count map, or a detail view and its source pixels,
/// share an exact pixel grid even when the input had no sky coordinates.
fn twins(a: &Built, b: &Built) -> bool {
    a.sha256.is_some()
        && a.sha256 == b.sha256
        && a.plane == b.plane
        && a.part != b.part
        && a.data["width"] == b.data["width"]
        && a.data["height"] == b.data["height"]
        && matches!(
            (a.data["product"].as_str(), b.data["product"].as_str()),
            (Some("SOURCE"), Some("DISPLAY"))
                | (Some("DISPLAY"), Some("SOURCE"))
                | (Some("STACK" | "WEIGHT" | "COVERAGE"), Some("STACK" | "WEIGHT" | "COVERAGE"))
                | (Some("COADD" | "COVERAGE" | "SPLIT"), Some("COADD" | "COVERAGE" | "SPLIT"))
                | (Some("DEPTH" | "NBOX"), Some("DEPTH" | "NBOX"))
                | (Some("SKY" | "NOISE"), Some("SKY" | "NOISE"))
        )
}

impl Session {
    fn verify(&self, b: &Built) -> Result<(), String> {
        if b.checked_checksum()? != self.sha256 || self.plane != b.plane || self.part != b.part {
            return Err("session refused. The file checksum, HDU or plane changed".into());
        }
        let v = self.viewport;
        let (w, h) = (b.data["width"].as_u64().unwrap_or(0) as usize, b.data["height"].as_u64().unwrap_or(0) as usize);
        if !(0.00001..=256.).contains(&v.zoom)
            || v.cx.abs() > 1e10
            || v.cy.abs() > 1e10
            || self.contrast.is_some_and(|c| !(0.01..=10.).contains(&c))
            || self.range.is_some_and(|[lo, hi]| !lo.is_finite() || !hi.is_finite() || lo >= hi)
            || !(1.0..=50.).contains(&self.aperture_px)
            || [self.target, self.ruler].into_iter().flatten().any(|[x, y]| pixel_of(x, y, w, h).is_none())
        {
            return Err("session contains an invalid viewport, measurement or pixel".into());
        }
        let actual = self.target.and_then(|[x, y]| sky(b, (x, y)));
        match (self.sky_deg, actual) {
            (None, None) => Ok(()),
            (Some([a, d]), Some(p)) if Position::new(a, d).is_ok_and(|s| p.separation(&s) < 0.001) => Ok(()),
            _ => Err("session pixel and sky position disagree".into()),
        }
    }
}

impl App {
    pub(super) fn start_session(&mut self, plan: Plan) -> Result<(), String> {
        self.series.layer_slice = self.built.diffuse.as_ref().map(|_| (self.built.part, self.built.plane));
        self.series.files = plan.files;
        self.series.current = plan.index;
        if let Some(s) = plan.restore {
            s.verify(&self.built)?;
            if let Some(comparison) = plan.comparison {
                if self.built.large.is_some() || self.built.image.is_none() {
                    return Err("Comparison needs a full WCS plane. Use --full for large images.".into());
                }
                self.compare = comparison;
            }
            self.view = s.viewport;
            self.fitted = true;
            self.touched = true;
            self.invert = s.invert;
            self.stretch = s.stretch;
            self.contrast = s.contrast.unwrap_or(view::scale::CONTRAST);
            self.inspect.range = s.range;
            self.inspect.anchor = s.ruler;
            self.inspect.radius = s.aperture_px;
            [self.show_det, self.show_cat, self.show_labels] = s.marks;
            self.texture.clear();
            self.process.invalidate();
            if let Some([x, y]) = s.target {
                self.lock_pixel(x, y)
            }
            if let Some(saved) = s.comparison {
                if saved.discover {
                    self.survey.restore_discover();
                }
                if saved.detection {
                    let [x, y] = s.target.ok_or("Missing comparison target")?;
                    let mut matches = self.marks().iter().enumerate().filter(|(i, m)| {
                        m["measured"].is_object() && self.mark_xy(*i).is_some_and(|(a, b)| (a - x).hypot(b - y) < 0.001)
                    });
                    let (i, _) = matches.next().ok_or("Saved detection not reproduced")?;
                    if matches.next().is_some() {
                        return Err("Ambiguous saved detection".into());
                    }
                    self.select_mark(i, false);
                }
            }
            self.message = Some("Session restored. Catalogue rows are checked afresh.".into());
        }
        Ok(())
    }

    fn lock_pixel(&mut self, x: f64, y: f64) {
        // Sky tracking recovers the requested coordinates. Never transfer an
        // object's ID or silently snap to a different source in another frame.
        self.select_at(x, y, 0.01);
        if let Some(s) = &mut self.sel {
            s.chosen = None;
        }
    }

    // Keep checking the original descriptor even after replacing the tile renderer.
    pub(super) fn check_origin(&self) -> Result<(), String> {
        if let Some(large) = &self.built.large {
            large.unchanged()
        } else if let Some(full) = &self.series.promoted {
            full.unchanged()
        } else {
            Ok(())
        }
    }

    pub(super) fn save_bytes(&self, kind: &str, ext: &str, bytes: &[u8]) -> Result<String, String> {
        self.check_origin()?;
        let stem = view::stem(&self.name);
        for n in 0..1000 {
            let suffix = if n == 0 { String::new() } else { format!("-{n}") };
            let name = format!("{stem}.{kind}{suffix}.{ext}");
            match std::fs::File::create_new(&name) {
                Ok(mut f) => {
                    f.write_all(bytes).and_then(|_| f.flush()).map_err(|e| format!("{name}: {e}"))?;
                    return Ok(name);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("{name}: {e}")),
            }
        }
        Err("too many saved files with the same name".into())
    }

    fn session(&self) -> Result<Session, String> {
        let target = self.target().map(|(x, y, _)| [x, y]);
        let comparison = Saved::capture(self)?;
        let s = Session {
            schema: "astrocrab.view.session".into(),
            version: if comparison.is_some() { 2 } else { 1 },
            comparison,
            file: self.name.clone(),
            sha256: self.checksum()?.to_owned(),
            part: self.built.part,
            plane: self.built.plane,
            offline: self.offline,
            viewport: self.view,
            target,
            sky_deg: target.and_then(|[x, y]| sky(&self.built, (x, y))).map(|p| [p.ra, p.dec]),
            ruler: self.inspect.anchor,
            aperture_px: self.inspect.radius,
            stretch: self.stretch,
            contrast: Some(self.contrast),
            range: self.inspect.range,
            invert: self.invert,
            marks: [self.show_det, self.show_cat, self.show_labels],
        };
        s.verify(&self.built)?;
        Ok(s)
    }

    pub(super) fn save_session(&mut self) {
        let result = self
            .session()
            .and_then(|state| serde_json::to_vec_pretty(&state).map_err(|e| e.to_string()))
            .and_then(|b| {
                if b.len() > 64 << 20 {
                    Err("Session exceeds 64 MiB".into())
                } else {
                    self.save_bytes("session", "json", &b)
                }
            });
        self.saved(result);
    }

    pub(super) fn saved(&mut self, result: Result<String, String>) {
        self.message = Some(match result {
            Ok(name) => {
                eprintln!("Saved {name}");
                format!("Saved {name}")
            }
            Err(e) => format!("Not saved: {e}"),
        });
    }

    fn current_slice(&self) -> Slice {
        Slice { index: self.series.current, part: Some(self.built.part), plane: self.built.plane }
    }

    pub(super) fn frame_options(&self) -> Options {
        let mut o = self.series.evidence.as_deref().unwrap_or(&self.series.options).clone();
        o.image = self.image_path.clone();
        o.part = Some(self.built.part);
        o.plane = self.built.plane;
        o.session = None;
        // Field may rebuild this slice with a report or restore it after a solve.
        // Leave the series defaults intact for all navigation.
        if self.series.promoted.is_some() {
            o.tiles = false;
            o.full = true;
        }
        o.online = false;
        o.all = false;
        o.reference.clear();
        o.index_dir = None;
        o.analyse = false;
        // A group of lists belongs to Field. Never silently put only the
        // first catalogue on a different detector or on the original.
        if o.catalogue.len() > 1 {
            o.catalogue.clear();
        }
        o.center = None;
        o.zoom = None;
        if self.built.diffuse.is_none() {
            o.deep = None;
        }
        if self.built.data["field"].is_null() {
            o.field_report = None;
        }
        o
    }

    pub(super) fn original_frame(&mut self, ctx: &egui::Context) {
        if self.series.loading() {
            return;
        }
        let Some(original) = self.survey.original.as_ref() else { return };
        let o = original.options.clone();
        let slice = Slice { index: original.series.current, part: o.part, plane: o.plane };
        self.read_slice(ctx, slice, o, ReadFrame::Original(original.series.promoted.clone()));
    }

    pub(super) fn select_frame(&mut self, ctx: &egui::Context, slice: Slice) {
        if slice == self.current_slice() || self.series.pending.is_some() {
            return;
        }
        let mut input = self.series.options.clone();
        input.image = self.series.files[slice.index].clone();
        input.session = None;
        input.center = None;
        input.zoom = None;
        input.part = slice.part;
        input.plane = slice.plane;
        if slice.part.map(|p| (p, slice.plane)) != self.series.layer_slice {
            input.deep = None;
        }
        // Switching planes never repeats a network request. Explicitly
        // supplied saved reports are checked against every new slice.
        input.online = false;
        input.all = false;
        input.analyse = false;
        if input.catalogue.len() > 1 {
            input.catalogue.clear();
        }
        input.reference.clear();
        input.index_dir = None;
        input.field_report = None;
        self.read_slice(ctx, slice, input, ReadFrame::Switch);
    }

    pub(super) fn load_full_plane(&mut self, ctx: &egui::Context, full: FullPlane) {
        if self.series.loading() {
            return;
        }
        let mut input = self.frame_options();
        input.tiles = false;
        input.full = true;
        self.read_slice(ctx, self.current_slice(), input, ReadFrame::Full(full));
    }

    pub(super) fn read_reports(&mut self, ctx: &egui::Context, input: Options) {
        if self.series.loading() {
            return;
        }
        self.read_slice(ctx, self.current_slice(), input.clone(), ReadFrame::Saved(Box::new(input)));
    }

    fn read_slice(&mut self, ctx: &egui::Context, slice: Slice, input: Options, kind: ReadFrame) {
        self.cancel();
        self.actions.cancel();
        self.survey.cancel();
        self.stop_blink();
        let old = self.series.previous.take();
        let (send, receive) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let verbose = self.series.verbose;
        self.message = (!matches!(kind, ReadFrame::Full(_))).then(|| format!("Reading {}…", basename(&input.image)));
        let request = kind.clone();
        let load = std::thread::Builder::new().name("view-frame".into()).spawn(move || {
            let spare = if let Some((_, b)) = old { b.pixels } else { vec![] };
            let result = match request {
                ReadFrame::Full(full) | ReadFrame::Original(Some(full)) => full.load(&input, verbose),
                _ => view::build_with_spare(&input, verbose, false, None, spare, None),
            };
            if send.send(result).is_ok() {
                ctx.request_repaint();
            }
        });
        match load {
            Ok(_) => self.series.pending = Some(Pending { slice, receive, kind }),
            Err(e) => self.message = Some(format!("Could not start the reader: {e}")),
        }
    }

    pub(super) fn poll_frame(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.series.pending.as_ref() else { return };
        let result = match pending.receive.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Err("image reader stopped".into()),
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(250));
                return;
            }
        };
        let Pending { slice, kind, .. } = self.series.pending.take().unwrap();
        let checked = result.and_then(|b| {
            match &kind {
                ReadFrame::Saved(input) => self.check_reports(&b, input)?,
                ReadFrame::Full(full) => full.verify(&self.built, &b)?,
                ReadFrame::Original(Some(full)) => full.unchanged()?,
                _ => {}
            }
            Ok(b)
        });
        let b = match checked {
            Ok(b) => b,
            Err(why) => {
                if matches!(kind, ReadFrame::Saved(_)) {
                    self.survey.error = Some(why.clone());
                    eprintln!("Saved reports refused. {why}");
                }
                self.message = Some(format!("Frame not changed. {why}"));
                return;
            }
        };
        match kind {
            ReadFrame::Saved(input) => {
                self.show_frame(ctx, slice, b, true);
                self.series.previous = None;
                self.series.evidence = Some(input.clone());
                self.reports_ready(&input);
            }
            ReadFrame::Full(full) => {
                self.series.promoted = Some(full);
                self.show_frame(ctx, slice, b, true);
                self.survey_full_plane();
                self.message = Some("Full plane loaded locally.".into());
            }
            ReadFrame::Original(_) => {
                if self.survey.original.as_ref().is_none_or(|o| b.sha256.as_ref() != Some(&o.sha)) {
                    self.message = Some("The original FITS has changed. Reopen it separately.".into());
                    self.survey.error = self.message.clone();
                    return;
                }
                self.series = self.survey.original.take().unwrap().series;
                self.show_frame(ctx, slice, b, true);
                self.series.previous = None;
                self.reset_survey(true);
            }
            ReadFrame::Switch => {
                self.series.evidence = None;
                self.series.promoted = None;
                self.show_frame(ctx, slice, b, false);
                self.reset_survey(false);
            }
        }
    }

    pub(super) fn show_frame(&mut self, ctx: &egui::Context, slice: Slice, b: Built, same_grid: bool) {
        self.invalidate_actions();
        let previous = &self.built;
        let paired = same_grid || twins(previous, &b);
        let same_units = same_grid || paired && matches!(b.data["product"].as_str(), Some("SOURCE" | "DISPLAY"));
        let range = self.inspect.range;
        let follow = |xy| if paired { Some(xy) } else { transfer(previous, &b, xy) };
        let centre = follow((self.view.cx, self.view.cy));
        let target = self.target().and_then(|(x, y, _)| follow((x, y)));
        let origin = self.inspect.anchor.and_then(|[x, y]| follow((x, y))).map(|(x, y)| [x, y]);
        let zoom = if paired {
            Some(self.view.zoom)
        } else {
            num_scale(&b).zip(num_scale(previous)).map(|(a, c)| (self.view.zoom * a / c).clamp(0.001, 256.))
        };
        let old = std::mem::replace(&mut self.built, b);
        self.series.previous = if old.large.is_none() && self.built.large.is_none() {
            super::blink::Plane::from_built(old).map(|p| (self.name.clone(), p))
        } else {
            None
        };
        self.compare.change_frame();
        self.series.current = slice.index;
        self.image_path = self.series.files[slice.index].clone();
        self.name = basename(&self.image_path);
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("Astrocrab View - {}", self.name)));
        self.cancel();
        self.results.clear();
        self.find.clear();
        self.hover = None;
        self.sel = None;
        self.inspect.new_frame(origin);
        self.process.reset();
        self.texture.clear();
        self.process.invalidate();
        if same_units {
            self.inspect.range = range;
        } else if matches!(
            self.built.data["product"].as_str(),
            Some("COVERAGE" | "WEIGHT" | "NBOX" | "DEPTH" | "SKY" | "NOISE")
        ) {
            self.stretch = super::Stretch::MinMax;
        } else {
            self.stretch = self.series.options.display();
            self.inspect.range = self.series.options.limits;
            self.contrast = self.series.options.contrast.unwrap_or(view::scale::CONTRAST);
        }
        if let (Some((x, y)), Some(z)) = (centre, zoom) {
            self.view = View { cx: x, cy: y, zoom: z };
            self.touched = true;
            self.fitted = true;
        } else {
            self.fitted = false
        }
        if let Some((x, y)) = target {
            self.lock_pixel(x, y)
        }
        self.message = Some(
            if paired {
                "Same pixel grid. No catalogue association transferred."
            } else if target.is_some() {
                "Selection follows the sky. No catalogue association transferred."
            } else if centre.is_some() {
                "Centre follows the WCS."
            } else {
                "No shared centre. Showing the full frame."
            }
            .into(),
        );
        if self.series.verbose {
            eprintln!(
                "frame ready {} HDU {} plane {} in {:.1} ms",
                self.name,
                self.built.part,
                self.built.plane,
                self.built.started.elapsed().as_secs_f64() * 1000.
            );
        }
    }

    fn adjacent(&self, delta: isize) -> Slice {
        let index = (self.series.current as isize + delta).rem_euclid(self.series.files.len() as isize) as usize;
        Slice { index, part: self.series.options.part, plane: self.series.options.plane }
    }

    fn planes(&self) -> usize {
        self.built.parts.iter().find(|p| p.0 == self.built.part).map_or(1, |p| p.3)
    }

    pub(super) fn series_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        use egui::{Key, Modifiers};
        let (file, plane, save, blink, ruler, table) = ctx.input(|i| {
            let plain = |k| shortcut(&i.events, k, Modifiers::NONE);
            let d = |a, b| i32::from(plain(b)) - i32::from(plain(a));
            (
                d(Key::PageUp, Key::PageDown),
                d(Key::OpenBracket, Key::CloseBracket),
                shortcut(&i.events, Key::S, Modifiers::COMMAND),
                plain(Key::B),
                plain(Key::R),
                plain(Key::T),
            )
        });
        if file != 0 && self.series.files.len() > 1 {
            self.select_frame(ctx, self.adjacent(file as isize));
        }
        if plane != 0 && self.planes() > 1 {
            let current = self.current_slice();
            let plane = current.plane.saturating_add_signed(plane as isize).clamp(1, self.planes());
            self.select_frame(ctx, Slice { plane, ..current });
        }
        if save {
            self.save_session()
        }
        if blink && !self.actions.open && !self.observatory.open {
            self.toggle_blink(ctx)
        }
        if ruler && !self.observatory.open && !self.actions.open {
            self.set_anchor()
        }
        if table && !self.observatory.open && !self.actions.open {
            self.toggle_table()
        }
    }

    pub(super) fn frame_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let n = self.series.files.len();
        let count = self.planes();
        let show = n > 1 || self.built.parts.len() > 1 || count > 1 || self.built.part > 0;
        let mut next = None;
        let current = self.current_slice();
        if show {
            let mut label = Vec::new();
            if n > 1 {
                label.push(format!("{} / {n}", current.index + 1))
            }
            if self.built.parts.len() > 1 || self.built.part > 0 {
                label.push(format!("HDU {}", self.built.part))
            }
            if count > 1 {
                label.push(format!("Plane {} / {count}", self.built.plane))
            }
            ui.menu_button(label.join(" · "), |ui| {
                if n > 1 {
                    ui.label(small("Files · PgUp / PgDn"));
                    egui::ScrollArea::vertical().max_height(190.).show_rows(ui, 20., n, |ui, range| {
                        for index in range {
                            if ui
                                .selectable_label(index == current.index, basename(&self.series.files[index]))
                                .clicked()
                            {
                                next = Some(Slice { index, ..self.adjacent(0) });
                                ui.close();
                            }
                        }
                    });
                }
                if self.built.parts.len() > 1 {
                    ui.separator();
                    for &(p, w, h, planes) in &self.built.parts {
                        let description = match (self.built.data["product"].as_str(), p) {
                            (Some("DISPLAY" | "SOURCE"), 0) => " · Filtered",
                            (Some("DISPLAY" | "SOURCE"), 1) => " · Unfiltered",
                            (Some("DEPTH" | "NBOX"), 0) => " · Depth",
                            (Some("DEPTH" | "NBOX"), 1) => " · Sky box count",
                            (Some("SKY" | "NOISE"), 0) => " · Sky",
                            (Some("SKY" | "NOISE"), 1) => " · Noise",
                            (Some("COADD" | "SPLIT" | "COVERAGE"), 0) if self.built.parts.len() == 4 => " · Coadd",
                            (Some("COADD" | "SPLIT" | "COVERAGE"), 1) if self.built.parts.len() == 4 => {
                                " · Exposure count"
                            }
                            (Some("COADD" | "SPLIT" | "COVERAGE"), 2) if self.built.parts.len() == 4 => " · Group 1",
                            (Some("COADD" | "SPLIT" | "COVERAGE"), 3) if self.built.parts.len() == 4 => " · Group 2",
                            (Some("STACK" | "COVERAGE" | "WEIGHT"), 0) => " · Stack",
                            (Some("STACK" | "COVERAGE" | "WEIGHT"), 1) => " · Exposure count",
                            (Some("STACK" | "COVERAGE" | "WEIGHT"), 2) => " · Relative weight",
                            _ => "",
                        };
                        if ui
                            .selectable_label(
                                p == self.built.part,
                                format!("HDU {p}{description}   {w} × {h} × {planes}"),
                            )
                            .clicked()
                        {
                            next = Some(Slice { part: Some(p), plane: 1, ..current });
                            ui.close();
                        }
                    }
                }
                if count > 1 {
                    let mut plane = current.plane;
                    ui.horizontal(|ui| {
                        ui.label("Plane");
                        if ui.add(egui::DragValue::new(&mut plane).range(1..=count)).changed() {
                            next = Some(Slice { plane, ..current });
                        }
                        ui.label(small(format!("of {count}  [ ]")));
                    });
                }
            });
            if n > 1 {
                if ui.button("‹").on_hover_text("Previous file (Page Up)").clicked() {
                    next = Some(self.adjacent(-1))
                }
                if ui.button("›").on_hover_text("Next file (Page Down)").clicked() {
                    next = Some(self.adjacent(1))
                }
            }
            if self.series.previous.is_some()
                && ui
                    .selectable_label(self.series.blink.is_some(), "Blink")
                    .on_hover_text("Alternate with the previous frame using its WCS (B)")
                    .clicked()
            {
                self.toggle_blink(ctx);
            }
        }
        if let Some(slice) = next {
            self.select_frame(ctx, slice)
        }
        if self.series.pending.is_some() {
            ui.spinner();
        }
        let width = (ui.available_width() - 255.).clamp(28., 380.);
        ui.add_sized([width, 22.], egui::Label::new(mono(&self.name)).truncate()).on_hover_text(&self.name);
    }
}

fn num_scale(b: &Built) -> Option<f64> {
    b.data["arcsec_per_pixel"].as_f64().filter(|x| *x > 0.)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Args {
        #[command(flatten)]
        options: Options,
    }

    #[test]
    fn a_session_cannot_claim_a_different_sky_position_or_plane() {
        let o = Args::parse_from(["view", "site/sky.fits", "--offline", "--threads", "1"]).options;
        let b = view::build(&o, false, false, None).unwrap();
        let pos = sky(&b, (50.263, 34.66)).unwrap();
        let mut s = Session {
            schema: "astrocrab.view.session".into(),
            version: 1,
            comparison: None,
            file: "sky.fits".into(),
            sha256: b.sha256.clone().unwrap(),
            part: 0,
            plane: 1,
            offline: true,
            viewport: View { cx: 47., cy: 39., zoom: 11.2 },
            target: Some([50.263, 34.66]),
            sky_deg: Some([pos.ra, pos.dec]),
            ruler: None,
            aperture_px: 5.,
            stretch: Stretch::Asinh,
            contrast: None,
            range: None,
            invert: true,
            marks: [false; 3],
        };
        s.verify(&b).unwrap();
        s.sky_deg = Some([pos.ra + 0.001, pos.dec]);
        assert!(s.verify(&b).is_err());
        s.sky_deg = Some([pos.ra, pos.dec]);
        s.plane = 2;
        assert!(s.verify(&b).is_err());
        s.plane = 1;
        s.sha256.push('0');
        assert!(s.verify(&b).is_err());
    }
}
