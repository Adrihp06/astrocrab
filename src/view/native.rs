//! The native window of `astrocrab view` (feature `desktop`). It shows the same image, detections, catalogue objects and saved
//! reports as the HTML page, built by the same code, and asks a service only when the Query button or the Q key is pressed.
//! The method and the limits are in docs/view-native.md.
mod actions;
mod blink;
mod inspect;
pub(super) mod large;
mod layers;
mod observatory;
mod opening;
mod point;
mod process;
mod screen;
mod series;
mod survey;
mod texture;
use super::{Raster, Stretch, scale};
use texture::{Field, Tiles};

use super::{Built, Options, basename};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const INK: Color32 = Color32::from_rgb(19, 25, 54);
const MUTED: Color32 = Color32::from_rgb(83, 98, 123);
const BLUE: Color32 = Color32::from_rgb(21, 77, 160);
/// Brown of the main button and of what needs attention
const ACCENT: Color32 = Color32::from_rgb(164, 59, 12);
/// The orange of the selection
const ORANGE: Color32 = Color32::from_rgb(255, 153, 104);
const RULE: Color32 = Color32::from_rgb(204, 211, 220);
const SOFT: Color32 = Color32::from_rgb(237, 241, 247);
const STAGE: Color32 = Color32::from_rgb(8, 11, 18);
const STRIP: Color32 = Color32::from_rgb(14, 20, 36);
const STRIP_TEXT: Color32 = Color32::from_rgb(230, 234, 244);
const STRIP_DIM: Color32 = Color32::from_rgb(174, 183, 204);
const DETECTION: Color32 = Color32::from_rgb(88, 200, 232);
const CATALOGUE: Color32 = Color32::from_rgb(156, 214, 120);
const AMBIGUOUS: Color32 = Color32::from_rgb(236, 124, 160);
/// How far from a mark a click still counts as on it, in screen pixels
const PICK_SCREEN: f64 = 9.0;
const LOGO: &[u8] = include_bytes!("../../assets/logo.png");

/// Why there is no window, if so. `explicit` is a request for the window itself (`--window`): then a declared CI does not matter.
pub fn unavailable(explicit: bool) -> Option<String> {
    let set = |k: &str| std::env::var(k).is_ok_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
    if !explicit && set("CI") {
        return Some("this is CI (use --window to ask for the window anyway)".into());
    }
    if cfg!(all(unix, not(target_os = "macos"))) && !set("DISPLAY") && !set("WAYLAND_DISPLAY") {
        return Some("there is no display (DISPLAY and WAYLAND_DISPLAY are not set)".into());
    }
    None
}

// ---- The geometry. FITS pixel (1,1) has its centre at the centre of the first pixel, y goes up.

/// The view: the FITS position at the centre of the canvas and the screen pixels (points) per image pixel.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct View {
    pub cx: f64,
    pub cy: f64,
    pub zoom: f64,
}

impl View {
    pub fn to_fits(self, centre: (f64, f64), p: (f64, f64)) -> (f64, f64) {
        (self.cx + (p.0 - centre.0) / self.zoom, self.cy - (p.1 - centre.1) / self.zoom)
    }
    pub fn to_screen(self, centre: (f64, f64), f: (f64, f64)) -> (f64, f64) {
        (centre.0 + (f.0 - self.cx) * self.zoom, centre.1 + (self.cy - f.1) * self.zoom)
    }
    /// Zoom by `factor` keeping the FITS position under the screen point `p` where it is.
    pub fn zoom_at(&mut self, centre: (f64, f64), p: (f64, f64), factor: f64, limits: (f64, f64)) {
        let before = self.to_fits(centre, p);
        self.zoom = (self.zoom * factor).clamp(limits.0, limits.1);
        let after = self.to_fits(centre, p);
        self.cx += before.0 - after.0;
        self.cy += before.1 - after.1;
    }
    pub fn fit(w: f64, h: f64, canvas: (f64, f64)) -> View {
        View { cx: (w + 1.0) / 2.0, cy: (h + 1.0) / 2.0, zoom: (canvas.0 / w).min(canvas.1 / h).max(1e-3) * 0.98 }
    }
}

/// The pixel of the array that FITS position (x, y) falls in, if it is inside the image.
pub fn pixel_of(x: f64, y: f64, w: usize, h: usize) -> Option<(usize, usize)> {
    let (i, j) = (x.round(), y.round());
    (i >= 1.0 && j >= 1.0 && i <= w as f64 && j <= h as f64).then_some((i as usize, j as usize))
}

fn sexagesimal(ra: f64, dec: f64) -> String {
    let h = ra / 15.0;
    let (hh, mm) = (h.floor(), ((h - h.floor()) * 60.0).floor());
    let ss = ((h - hh) * 60.0 - mm) * 60.0;
    let d = dec.abs();
    let (dd, dm) = (d.floor(), ((d - d.floor()) * 60.0).floor());
    let ds = ((d - dd) * 60.0 - dm) * 60.0;
    format!(
        "{:02}:{:02}:{:06.3} {}{:02}:{:02}:{:05.2}",
        hh as u32,
        mm as u32,
        ss,
        if dec < 0.0 { '-' } else { '+' },
        dd as u32,
        dm as u32,
        ds
    )
}

// ---- The query: the CLI itself, as a child process of this program, so the result is the one of `astrocrab identify`.

#[derive(Clone)]
enum QueryState {
    Running { since: Instant },
    Done(Arc<point::Answer>),
    Failed(String),
    Cancelled,
}

struct Reply {
    id: u64,
    key: String,
    result: Result<point::Answer, String>,
}

struct Job {
    id: u64,
    key: String,
    cancel: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

/// The program that makes the query: this one, unless a test names another that takes the same arguments.
fn program() -> std::ffi::OsString {
    std::env::var_os("ASTROCRAB_VIEW_QUERY_PROGRAM")
        .filter(|p| !p.is_empty())
        .or_else(|| std::env::current_exe().ok().map(Into::into))
        .unwrap_or_else(|| "astrocrab".into())
}

fn start_job(
    (image, part, plane, pixels): (&str, usize, usize, point::Pixels),
    (x, y): (f64, f64),
    (threads, extended, uncertainty): (usize, bool, f64),
    key: String,
    id: u64,
    tx: Sender<Reply>,
    ctx: egui::Context,
) -> Job {
    let cancel = Arc::new(AtomicBool::new(false));
    let child = Arc::new(Mutex::new(None::<Child>));
    let (c2, ch2, key2, image) = (cancel.clone(), child.clone(), key.clone(), image.to_string());
    std::thread::spawn(move || {
        let result = (|| -> Result<point::Answer, String> {
            pixels.check(&image, &c2)?;
            let mut cmd = Command::new(program());
            cmd.args(["identify", &image, "--pixel", &format!("{x:.3}"), &format!("{y:.3}"), "--json"])
                .args(["--threads", &threads.to_string(), "--part", &part.to_string(), "--plane", &plane.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if uncertainty != 0.5 {
                cmd.args(["--wcs-error", &uncertainty.to_string()]);
            }
            if extended {
                cmd.arg("--all");
            }
            let (out, err) = {
                // Closing the window must not leave a child detached between
                // spawning it and making its handle available to cancel().
                let mut slot = ch2.lock().map_err(|_| "query lock")?;
                if c2.load(Ordering::SeqCst) {
                    return Err("cancelled".into());
                }
                let mut c = cmd.spawn().map_err(|e| format!("could not start the query: {e}"))?;
                let pipes = (c.stdout.take(), c.stderr.take());
                *slot = Some(c);
                pipes
            };
            let e = std::thread::spawn(move || {
                let mut s = String::new();
                if let Some(e) = err {
                    let _ = e.take(1 << 16).read_to_string(&mut s);
                }
                s
            });
            let mut body = Vec::new();
            // Drop the pipe even on an oversized reply before waiting.
            if let Some(o) = out {
                let _ = o.take(super::MAX_JSON + 1).read_to_end(&mut body);
            }
            // A process can close stdout before it exits. Keep the handle
            // accessible to Escape and to window close throughout that time.
            loop {
                {
                    let mut slot = ch2.lock().map_err(|_| "query lock")?;
                    let Some(c) = slot.as_mut() else { break };
                    match c.try_wait() {
                        Ok(Some(_)) => {
                            slot.take();
                            break;
                        }
                        Err(e) => {
                            let _ = c.kill();
                            let _ = c.wait();
                            slot.take();
                            return Err(format!("could not wait for query: {e}"));
                        }
                        Ok(None) => {}
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let stderr = e.join().unwrap_or_default();
            if c2.load(Ordering::SeqCst) {
                return Err("cancelled".into());
            }
            if body.len() as u64 > super::MAX_JSON {
                return Err("the query report is larger than 64 MiB".into());
            }
            let doc = serde_json::from_slice::<Value>(&body).map_err(|_| {
                let t = stderr.trim();
                if t.is_empty() { "the query gave no report".to_string() } else { crate::model::clean(t) }
            })?;
            let summary = pixels.verify(&doc, x, y)?;
            Ok(point::Answer { summary, original: body })
        })();
        let _ = tx.send(Reply { id, key: key2, result });
        ctx.request_repaint();
    });
    Job { id, key, cancel, child }
}

impl Job {
    fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        // Killed and reaped here, so no zombie is left even if something else holds the pipe open
        if let Ok(mut g) = self.child.lock()
            && let Some(mut c) = g.take()
        {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

// ---- The selection.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cand {
    Mark(usize),
    Pin(usize),
}

#[derive(Clone)]
struct Sel {
    /// Where it was clicked, in FITS pixels
    x: f64,
    y: f64,
    cands: Vec<Cand>,
    chosen: Option<Cand>,
}

pub struct App {
    series: series::Series,
    compare: layers::Compare,
    actions: actions::Actions,
    survey: survey::Survey,
    observatory: observatory::Observatory,
    inspect: inspect::Inspect,
    built: Built,
    name: String,
    image_path: String,
    offline: bool,
    view: View,
    fitted: bool,
    texture: Tiles,
    process: process::Process,
    contrast: f64,
    stretch: Stretch,
    invert: bool,
    show_diffuse: bool,
    show_det: bool,
    show_cat: bool,
    show_labels: bool,
    sel: Option<Sel>,
    find: String,
    results: HashMap<String, QueryState>,
    job: Option<Job>,
    next_id: u64,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    message: Option<String>,
    logo: Option<egui::TextureHandle>,
    hover: Option<(f64, f64)>,
    opened_in: Duration,
    keys_open: bool,
    touched: bool,
    canvas_centre: (f64, f64),
    canvas_size: (f64, f64),
    tab: Tab,
    focus_find: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Catalogues,
    Measurements,
}

fn decode_logo() -> Option<egui::ColorImage> {
    // The logo is a PNG, 8-bit RGBA, not interlaced; shrunk by averaging to a small header size.
    let b = LOGO;
    if b.len() < 33 || &b[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let (mut pos, mut idat, mut dims) = (8usize, Vec::new(), (0usize, 0usize));
    while pos + 8 <= b.len() {
        let len = u32::from_be_bytes(b[pos..pos + 4].try_into().ok()?) as usize;
        let kind = &b[pos + 4..pos + 8];
        let data = b.get(pos + 8..pos + 8 + len)?;
        match kind {
            b"IHDR" => {
                dims = (
                    u32::from_be_bytes(data[0..4].try_into().ok()?) as usize,
                    u32::from_be_bytes(data[4..8].try_into().ok()?) as usize,
                );
                if data[8] != 8 || data[9] != 6 || data[12] != 0 {
                    return None;
                }
            }
            b"IDAT" => idat.extend_from_slice(data),
            _ => {}
        }
        pos += 12 + len;
    }
    let (w, h) = dims;
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(&idat[..]).read_to_end(&mut raw).ok()?;
    let stride = w * 4;
    if raw.len() < (stride + 1) * h {
        return None;
    }
    let mut img = vec![0u8; stride * h];
    for y in 0..h {
        let f = raw[y * (stride + 1)];
        for i in 0..stride {
            let x = raw[y * (stride + 1) + 1 + i];
            let a = if i >= 4 { img[y * stride + i - 4] } else { 0 };
            let up = if y > 0 { img[(y - 1) * stride + i] } else { 0 };
            let c = if i >= 4 && y > 0 { img[(y - 1) * stride + i - 4] } else { 0 };
            img[y * stride + i] = match f {
                0 => x,
                1 => x.wrapping_add(a),
                2 => x.wrapping_add(up),
                3 => x.wrapping_add(((u16::from(a) + u16::from(up)) / 2) as u8),
                4 => {
                    let (p, pa, pb, pc) =
                        (i32::from(a) + i32::from(up) - i32::from(c), i32::from(a), i32::from(up), i32::from(c));
                    let (da, db, dc) = ((p - pa).abs(), (p - pb).abs(), (p - pc).abs());
                    x.wrapping_add(if da <= db && da <= dc {
                        a
                    } else if db <= dc {
                        up
                    } else {
                        c
                    })
                }
                _ => return None,
            };
        }
    }
    let out_h = 40usize;
    let out_w = (w * out_h / h).max(1);
    let mut px = Vec::with_capacity(out_w * out_h * 4);
    for oy in 0..out_h {
        for ox in 0..out_w {
            let (x0, x1, y0, y1) = (
                ox * w / out_w,
                ((ox + 1) * w / out_w).max(ox * w / out_w + 1),
                oy * h / out_h,
                ((oy + 1) * h / out_h).max(oy * h / out_h + 1),
            );
            let (mut s, mut n) = ([0f32; 4], 0f32);
            for y in y0..y1.min(h) {
                for x in x0..x1.min(w) {
                    let a = f32::from(img[y * stride + x * 4 + 3]);
                    for k in 0..3 {
                        s[k] += f32::from(img[y * stride + x * 4 + k]) * a;
                    }
                    s[3] += a;
                    n += 1.0;
                }
            }
            let a = s[3] / n.max(1.0);
            for k in 0..3 {
                px.push(if s[3] > 0.0 { (s[k] / s[3]) as u8 } else { 0 });
            }
            px.push(a as u8);
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([out_w, out_h], &px))
}

/// Construct the interactive viewer only after the marks and the WCS are ready.
const HEADER: f32 = 46.0;
const TOOLS: f32 = 36.0;
const FOOTER: f32 = 30.0;

fn side_width(width: f32) -> f32 {
    (width * 0.36).clamp(300.0, 420.0)
}

/// Reserve the inspector and toolbars even in the preview. The target under
/// the pointer should not jump when the measurements arrive.
fn initial_canvas(mut area: Rect) -> Rect {
    area.max.x -= side_width(area.width());
    area.min.y += HEADER + TOOLS;
    area.max.y -= FOOTER;
    area
}

fn interactive(o: &Options, built: Built, verbose: bool, ctx: &egui::Context, window: Rect) -> App {
    let name = basename(&o.image);
    let (w, h) = (built.data["width"].as_f64().unwrap_or(1.0), built.data["height"].as_f64().unwrap_or(1.0));
    let (tx, rx) = channel();
    let area = initial_canvas(window);
    let mut view = View::fit(w, h, (f64::from(area.width()), f64::from(area.height())));
    let fixed = o.zoom.is_some() || o.center.is_some();
    if let Some([x, y]) = o.center {
        view.cx = x;
        view.cy = y;
    }
    if fixed {
        view.zoom = o.zoom.unwrap_or(1.) / f64::from(ctx.pixels_per_point());
    }
    let mut app = App {
        series: series::Series::new(o, verbose),
        compare: layers::Compare::new(o),
        actions: actions::Actions::new(o),
        survey: survey::Survey::new(o, &built),
        observatory: observatory::Observatory::new(o),
        inspect: inspect::Inspect::default(),
        built,
        name,
        image_path: o.image.clone(),
        offline: o.offline,
        view,
        fitted: fixed,
        texture: Tiles::default(),
        process: process::Process::default(),
        contrast: o.contrast.unwrap_or(scale::CONTRAST),
        stretch: o.display(),
        invert: false,
        show_diffuse: true,
        show_det: o.field_report.is_some(),
        show_cat: false,
        show_labels: false,
        sel: None,
        find: String::new(),
        results: HashMap::new(),
        job: None,
        next_id: 1,
        tx,
        rx,
        message: None,
        logo: None,
        hover: None,
        opened_in: Duration::ZERO,
        keys_open: false,
        touched: fixed,
        canvas_centre: (0.0, 0.0),
        canvas_size: (0.0, 0.0),
        tab: Tab::Catalogues,
        focus_find: false,
    };
    app.bind_survey();
    app.inspect.range = o.limits;
    app.opened_in = app.built.started.elapsed();
    if verbose {
        for (n, t) in &app.built.steps {
            eprintln!("{n:<30} {:>9.1} ms", t.as_secs_f64() * 1000.0);
        }
    }
    let policy = if o.online {
        "Field lookup requested with --online."
    } else if o.offline {
        "Offline. Query is disabled."
    } else {
        "Nothing is asked until you press Query."
    };
    eprintln!(
        "{}; the window is ready {:.2} s after the start. {policy}",
        super::detection_label(&app.built.data),
        app.opened_in.as_secs_f64()
    );
    app
}

/// Open on the main thread. Reading the field can overlap graphics startup.
pub fn open(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    let (input, plan) = series::prepare(o)?;
    let name = basename(&input.image);
    let error = Arc::new(OnceLock::new());
    let app = opening::Opening::start(&input, verbose, error.clone())?.with_plan(plan);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!("Astrocrab View - {name}"))
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([720.0, 480.0])
        .with_drag_and_drop(true);
    if let Some(ic) = decode_logo() {
        viewport = viewport.with_icon(egui::IconData {
            rgba: ic.pixels().iter().flat_map(|c| c.to_array()).collect(),
            width: ic.resolution()[0] as u32,
            height: ic.resolution()[1] as u32,
        });
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "astrocrab-view",
        options,
        Box::new(move |cc| {
            style(&cc.egui_ctx);
            app.attach(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| format!("the window could not be opened: {e}"))?;
    error.get().map_or(Ok(ExitCode::SUCCESS), |why| Err(why.clone()))
}

fn style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "dejavu".into(),
        Arc::new(egui::FontData::from_static(include_bytes!("../../assets/fonts/DejaVuSans.ttf"))),
    );
    fonts.font_data.insert(
        "dejavu-bold".into(),
        Arc::new(egui::FontData::from_static(include_bytes!("../../assets/fonts/DejaVuSans-Bold.ttf"))),
    );
    fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "dejavu".into());
    fonts.families.insert(egui::FontFamily::Name("bold".into()), vec!["dejavu-bold".into()]);
    ctx.set_fonts(fonts);
    let mut v = egui::Visuals::light();
    v.panel_fill = Color32::WHITE;
    v.window_fill = Color32::WHITE;
    v.extreme_bg_color = Color32::WHITE;
    v.faint_bg_color = SOFT;
    v.override_text_color = Some(INK);
    v.hyperlink_color = BLUE;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, RULE);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, RULE);
    v.selection.bg_fill = SOFT;
    v.selection.stroke = Stroke::new(1.0, BLUE);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = egui::CornerRadius::same(4);
    }
    v.widgets.inactive.weak_bg_fill = Color32::WHITE;
    v.widgets.hovered.weak_bg_fill = SOFT;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(10.0, 4.0);
        s.spacing.interact_size.y = 26.0;
        // A floating scrollbar hides the last digit and unit of right-aligned separations.
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        for (t, size) in [
            (egui::TextStyle::Body, 14.0),
            (egui::TextStyle::Button, 13.5),
            (egui::TextStyle::Small, 12.0),
            (egui::TextStyle::Monospace, 13.0),
        ] {
            if let Some(f) = s.text_styles.get_mut(&t) {
                f.size = size;
            }
        }
    });
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

fn fmt(v: &Value, digits: usize) -> String {
    num(v).map_or_else(|| "-".to_string(), |n| format!("{n:.digits$}"))
}

impl App {
    fn marks(&self) -> &[Value] {
        self.built.data["marks"].as_array().map_or(&[], Vec::as_slice)
    }
    fn pins(&self) -> &[Value] {
        self.built.data["pins"].as_array().map_or(&[], Vec::as_slice)
    }
    fn size(&self) -> (usize, usize) {
        (
            self.built.data["width"].as_u64().unwrap_or(1) as usize,
            self.built.data["height"].as_u64().unwrap_or(1) as usize,
        )
    }
    fn has_sky(&self) -> bool {
        self.built.data["arcsec_per_pixel"].as_f64().is_some() && self.built.data["no_sky"].is_null()
    }
    fn sky_at(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        self.built.image.as_ref().and_then(|im| im.at(x, y).ok()).map(|p| (p.ra, p.dec))
    }
    fn mark_xy(&self, i: usize) -> Option<(f64, f64)> {
        let p = &self.marks()[i]["position"];
        Some((num(&p["x"])?, num(&p["y"])?))
    }
    fn visible(&self, i: usize) -> bool {
        if !self.survey.visible(i) {
            return false;
        }
        if self.survey.discovering() {
            return true;
        }
        match self.marks()[i]["class"].as_str() {
            Some("detection") => self.show_det,
            _ => self.show_cat,
        }
    }

    fn raster(&self) -> Raster<'_> {
        let (w, h) = self.size();
        Raster {
            pixels: &self.built.pixels,
            w,
            h,
            bin: self.built.bin,
            map: self.built.stats.mapping(self.stretch, self.inspect.range, self.contrast),
        }
    }

    fn pick(&self, x: f64, y: f64, radius: f64) -> Vec<Cand> {
        let mut c: Vec<(f64, Cand)> = vec![];
        for i in 0..self.marks().len() {
            if !self.survey.visible(i) {
                continue;
            }
            if let Some((mx, my)) = self.mark_xy(i) {
                let d = ((mx - x).powi(2) + (my - y).powi(2)).sqrt();
                if d <= radius {
                    c.push((d, Cand::Mark(i)));
                }
            }
        }
        for (i, p) in self.pins().iter().enumerate() {
            if let (Some(px), Some(py)) = (num(&p["x"]), num(&p["y"])) {
                let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt();
                if d <= radius {
                    c.push((d, Cand::Pin(i)));
                }
            }
        }
        c.sort_by(|a, b| a.0.total_cmp(&b.0));
        c.into_iter().map(|c| c.1).collect()
    }

    fn select_at(&mut self, x: f64, y: f64, radius: f64) {
        self.survey.picked();
        let cands = self.pick(x, y, radius);
        let chosen = cands.first().copied().filter(|_| cands.len() == 1);
        self.sel = Some(Sel { x, y, cands, chosen });
        self.message = None;
    }

    fn select_mark(&mut self, i: usize, centre: bool) {
        if let Some((x, y)) = self.mark_xy(i) {
            self.sel = Some(Sel { x, y, cands: vec![Cand::Mark(i)], chosen: Some(Cand::Mark(i)) });
            if centre {
                self.view.cx = x;
                self.view.cy = y;
                self.view.zoom = self.view.zoom.max(4.0);
            }
        }
    }

    /// The position that a query would be about: the measured centre of the chosen source, or the pixel that was clicked.
    fn target(&self) -> Option<(f64, f64, String)> {
        let s = self.sel.as_ref()?;
        match s.chosen {
            Some(Cand::Mark(i)) => {
                let (x, y) = self.mark_xy(i)?;
                Some((x, y, format!("mark {} at {x:.3},{y:.3}", self.marks()[i]["name"].as_str().unwrap_or("?"))))
            }
            Some(Cand::Pin(i)) => {
                let p = &self.pins()[i];
                let (x, y) = (num(&p["x"])?, num(&p["y"])?);
                Some((x, y, format!("pixel {x:.3},{y:.3}")))
            }
            None if s.cands.len() > 1 => None,
            None => Some((s.x, s.y, format!("pixel {:.3},{:.3}", s.x, s.y))),
        }
    }

    fn display_notice(&self) -> Option<&'static str> {
        crate::fits::display_notice(self.built.data["product"].as_str())
    }
    fn query_blocker(&self) -> Option<String> {
        if self.series.loading() {
            return Some("Wait for the image to finish loading.".into());
        }
        if let Some(why) = self.display_notice() {
            return Some(why.into());
        }
        if self.offline {
            return Some("Catalogue queries are disabled by --offline.".into());
        }
        if !self.has_sky() {
            return Some("This image has no usable place in the sky, so there is nothing to ask a catalogue.".into());
        }
        if let Some(s) = &self.sel
            && s.cands.len() > 1
            && s.chosen.is_none()
        {
            return Some("Several sources are near the click. Choose one, or click again on the background.".into());
        }
        let Some((x, y, _)) = self.target() else { return Some("Select a source or a pixel first.".into()) };
        let (w, h) = self.size();
        if pixel_of(x, y, w, h).is_none() {
            return Some("That position is outside the image.".into());
        }
        if self.job.is_some() {
            return Some("A query is running. Cancel it (Esc) or wait.".into());
        }
        self.check_origin().err()
    }

    fn ask(&mut self, ctx: &egui::Context) {
        self.ask_position(ctx, false);
    }

    fn point_uncertainty(&self) -> f64 {
        self.built.data["point_wcs_error_arcsec"].as_f64().unwrap_or(0.5)
    }

    fn ask_position(&mut self, ctx: &egui::Context, extended: bool) {
        self.stop_blink();
        if self.query_blocker().is_some() {
            return;
        }
        let Some((x, y, what)) = self.target() else { return };
        let key = format!("{}|{}|{}|{x:.3}|{y:.3}", self.name, self.built.part, self.built.plane);
        // Use the identical rounded coordinates for the local check and CLI.
        // On a half-pixel boundary this affects the chosen 513-pixel window.
        let round = |v: f64| format!("{v:.3}").parse::<f64>().unwrap_or(v);
        let (x, y) = (round(x), round(y));
        let pixels = match point::Pixels::new(self, x, y) {
            Ok(p) => p,
            Err(e) => {
                self.message = Some(e);
                return;
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        self.results.insert(key.clone(), QueryState::Running { since: Instant::now() });
        self.job = Some(start_job(
            (&self.image_path, self.built.part, self.built.plane, pixels),
            (x, y),
            (self.built.threads, extended, self.point_uncertainty()),
            key,
            id,
            self.tx.clone(),
            ctx.clone(),
        ));
        self.message = Some(format!("Asking about {what}."));
    }

    fn cancel(&mut self) {
        if let Some(j) = self.job.take() {
            j.cancel();
            self.results.insert(j.key.clone(), QueryState::Cancelled);
            self.message = Some("Query cancelled. Nothing from it is kept.".into());
        }
    }

    fn poll(&mut self) {
        while let Ok(r) = self.rx.try_recv() {
            // A reply counts only if it is the one of the job that is still running, and it is kept under its own key.
            let current = self.job.as_ref().is_some_and(|j| j.id == r.id);
            if !current {
                continue;
            }
            self.job = None;
            let state = match r.result {
                Ok(doc) => QueryState::Done(Arc::new(doc)),
                Err(e) => QueryState::Failed(e),
            };
            self.results.insert(r.key, state);
            self.message = None;
        }
    }

    /// The saved or live reports of the selection, in the shape of the page.
    fn reports_of(&self, c: Option<Cand>) -> Vec<Value> {
        match c {
            Some(Cand::Mark(i)) => self.marks()[i]["reports"].as_array().cloned().unwrap_or_default(),
            Some(Cand::Pin(i)) => vec![self.pins()[i]["report"].clone()],
            None => vec![],
        }
    }

    fn live_report(&self, key: &str) -> Option<&Value> {
        let QueryState::Done(answer) = self.results.get(key)? else { return None };
        Some(&answer.summary)
    }
}

fn small(s: impl Into<String>) -> egui::RichText {
    egui::RichText::new(s).color(MUTED).size(12.5)
}

fn mono(s: impl Into<String>) -> egui::RichText {
    egui::RichText::new(s).monospace().size(13.0)
}

fn bold(s: impl Into<String>) -> egui::RichText {
    egui::RichText::new(s).family(egui::FontFamily::Name("bold".into())).color(INK)
}

fn field_row(ui: &mut egui::Ui, label: &str, value: String, note: Option<&str>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 18.0;
        ui.allocate_ui_with_layout(Vec2::new(46.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_size(Vec2::new(46.0, 18.0));
            ui.label(small(label));
        });
        ui.label(egui::RichText::new(value).size(13.5));
        if let Some(n) = note {
            ui.label(small(n));
        }
    });
}

/// A button that is the one thing to press on its panel.
fn main_button(ui: &mut egui::Ui, enabled: bool, text: &str) -> egui::Response {
    ui.add_enabled(enabled, egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong()).fill(ACCENT))
}

/// The answers of one report, one row per object and per service, aligned: service, object and what is known of it, separation.
fn extended_view(ui: &mut egui::Ui, e: &Value) {
    if !e.is_object() {
        return;
    }
    let list = |k: &str| e[k].as_array().map_or(&[][..], Vec::as_slice);
    let rows = list("records");
    ui.label(bold("Extended position search"));
    ui.label(small(format!(
        "{} requested · {} nearby · {} empty · {} failed",
        e["asked"],
        rows.len(),
        e["empty"],
        e["failed"]
    )));
    for s in list("missing").iter().filter_map(Value::as_str) {
        ui.label(small(s).color(ACCENT));
    }
    if !rows.is_empty() {
        ui.label(small("Nearest candidate per additional table. Check positions independently."));
        for (page, chunk) in rows.chunks(20).enumerate() {
            let draw = |ui: &mut egui::Ui| {
                for r in chunk {
                    ui.label(bold(r["src"].as_str().unwrap_or("")).size(13.));
                    let class = r["class"].as_str().filter(|s| !s.is_empty()).unwrap_or("unclassified");
                    let flag = if r["compatible"] == true { "compatible" } else { "marginal" };
                    ui.label(small(format!(
                        "{} · {class} · {}″ · {flag}",
                        r["name"].as_str().unwrap_or(""),
                        fmt(&r["sep"], 3)
                    )));
                    ui.label(mono(format!("{}°  {}°", fmt(&r["ra"], 7), fmt(&r["dec"], 7))));
                }
            };
            if rows.len() <= 5 {
                draw(ui);
            } else {
                ui.collapsing(format!("Candidates {}–{}", page * 20 + 1, page * 20 + chunk.len()), draw);
            }
        }
    }
    if !list("failures").is_empty() {
        ui.collapsing("Missing replies", |ui| {
            for f in list("failures") {
                ui.label(small(format!(
                    "{} · {}",
                    f["service"].as_str().unwrap_or(""),
                    f["reason"].as_str().unwrap_or("")
                )));
            }
        });
    }
    ui.separator();
}

fn report_view(ui: &mut egui::Ui, rep: &Value, live: bool, copied: &mut Option<String>) {
    let when = rep["when"]
        .as_str()
        .map(|w| w.chars().take(16).collect::<String>().replace('T', " "))
        .unwrap_or_else(|| "date unknown".into());
    ui.label(small(if live {
        format!("Point query · {when} UTC")
    } else {
        format!("Saved report {} · answered {when} UTC · nothing was asked now", rep["file"].as_str().unwrap_or(""))
    }));
    ui.add_space(4.0);
    if let Some((a, d)) = num(&rep["query_ra"]).zip(num(&rep["query_dec"])) {
        let basis = if rep["basis"] == "measured" { "Measured centre" } else { "Pixel" };
        ui.label(small(format!("{basis} · {a:.7}°, {d:+.7}°")));
    }
    if rep["point_only"] == true {
        ui.label(small("Measured in a local window. No unique full-frame detection at that centre.").color(ACCENT));
    }
    if let Some(scope) = rep["galaxy_coverage"].as_str() {
        ui.label(small(scope));
        ui.label(small("Positions alone cannot establish a physical association."));
    }
    extended_view(ui, &rep["extended"]);
    let rows = rep["rows"].as_array().map_or(&[][..], Vec::as_slice);
    if rows.is_empty() {
        ui.label(if rep["status"] == "not_asked" {
            "The point was measured offline. No catalogue was queried."
        } else if rep["svc"].as_array().is_none_or(|a| {
            !a.iter().any(|s| matches!(s["class"].as_str(), Some("no_match" | "match" | "no_match_coverage_unknown")))
        }) {
            "No usable response from the standard catalogues."
        } else {
            "No nearby object in the standard catalogues that answered."
        });
    }
    for (i, r) in rows.iter().enumerate() {
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(Vec2::new(60.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_size(Vec2::new(60.0, 18.0));
                ui.label(small(service_name(r)));
            });
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 56.0).max(80.0));
                ui.label(egui::RichText::new(r["name"].as_str().unwrap_or("-")).size(13.5));
                let mut parts: Vec<String> = vec![];
                if let Some(k) = r["kind"].as_str() {
                    parts.push(k.to_string());
                }
                if let Some(c) = r["class"].as_str() {
                    parts.push(format!("class {c}"));
                }
                if let Some(sg) = num(&r["sigma"]) {
                    parts.push(format!("separation {sg:.2} σ"));
                }
                parts.push(
                    match r["compatible"].as_bool() {
                        Some(true) => "compatible with the position",
                        Some(false) => "neighbour",
                        None => "position only",
                    }
                    .to_string(),
                );
                ui.label(small(parts.join(" · ")));
                if let Some(fields) = r["details"].as_array().filter(|v| !v.is_empty()) {
                    egui::CollapsingHeader::new("Details")
                        .id_salt((
                            "point details",
                            rep["file"].as_str(),
                            rep["query_ra"].as_f64().map(f64::to_bits),
                            rep["query_dec"].as_f64().map(f64::to_bits),
                            i,
                        ))
                        .show(ui, |ui| {
                            for pair in fields {
                                ui.label(small(pair[0].as_str().unwrap_or("")));
                                ui.label(egui::RichText::new(pair[1].as_str().unwrap_or("")).size(13.5));
                            }
                        });
                }
                if let Some(l) = r["link"]["url"].as_str() {
                    let what =
                        if r["link"]["kind"] == "object" { "Copy record link" } else { "Copy position search link" };
                    if ui.link(egui::RichText::new(what).size(12.0).color(ACCENT)).clicked() {
                        *copied = Some(l.to_string());
                    }
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                ui.label(mono(format!("{}″", fmt(&r["sep"], 2))));
            });
        });
        ui.separator();
    }
    let unanswered: Vec<&str> =
        rep["unanswered"].as_array().map_or(vec![], |a| a.iter().filter_map(Value::as_str).collect());
    let silent: Vec<&str> = rep["svc"].as_array().map_or(vec![], |a| {
        a.iter().filter(|s| s["class"] == "no_answer").filter_map(|s| s["title"].as_str()).collect()
    });
    let mut names = silent.clone();
    names.extend(unanswered.iter().filter(|n| !silent.iter().any(|s| s.eq_ignore_ascii_case(n))));
    if !names.is_empty() {
        ui.colored_label(
            ACCENT,
            format!("{} did not respond. A missing object says nothing about what they hold.", names.join(", ")),
        );
    }
    if let Some(sv) = rep["svc"].as_array().filter(|a| !a.is_empty()) {
        egui::CollapsingHeader::new(small(format!("Services ({})", sv.len()))).id_salt(ui.next_auto_id()).show(
            ui,
            |ui| {
                for s in sv {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_sized([70.0, 16.0], egui::Label::new(small(s["title"].as_str().unwrap_or("?"))));
                        ui.label(small(format!(
                            "{} {}",
                            s["class"].as_str().unwrap_or("").replace('_', " "),
                            s["why"].as_str().unwrap_or("")
                        )));
                    });
                }
            },
        );
    }
}

/// A short name for the column of services: the identifier of the source, in capitals if it is an acronym.
fn service_name(r: &Value) -> String {
    let src = r["src"].as_str().unwrap_or("");
    if src.is_empty() {
        return r["title"].as_str().unwrap_or("?").chars().take(10).collect();
    }
    if src.len() <= 5 {
        return src.to_uppercase();
    }
    let mut c = src.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn strip<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let v = &mut ui.style_mut().visuals;
    v.override_text_color = Some(STRIP_TEXT);
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.open.bg_stroke = Stroke::NONE;
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, STRIP_TEXT);
    v.widgets.hovered.weak_bg_fill = Color32::from_white_alpha(34);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    v.widgets.active.weak_bg_fill = Color32::from_white_alpha(60);
    v.widgets.open.weak_bg_fill = Color32::from_white_alpha(34);
    v.selection.bg_fill = BLUE;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    add(ui)
}

// A fast chord may begin and end between two repaints. In that case the
// frame's current modifiers have already been cleared. In particular, Ctrl+Q
// must never turn into a catalogue query. Holding a key is one request.
fn shortcut(events: &[egui::Event], key: egui::Key, modifiers: egui::Modifiers) -> bool {
    events.iter().any(|event| {
        matches!(event,
            egui::Event::Key { key: k, pressed: true, repeat: false, modifiers: m, .. }
                if *k == key && m.matches_exact(modifiers)
        )
    })
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll();
        self.poll_frame(&ctx);
        self.poll_actions(&ctx);
        self.poll_survey(&ctx);
        self.process.poll(&ctx);
        if self.logo.is_none() {
            self.logo = decode_logo().map(|i| ctx.load_texture("logo", i, egui::TextureOptions::LINEAR));
        }
        self.drops(&ctx);
        self.keys(&ctx);
        self.series_keys(&ctx);

        // ---- Header
        egui::Panel::top("top")
            .exact_size(HEADER)
            .frame(
                egui::Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin::symmetric(14, 0))
                    .stroke(Stroke::new(1.0, RULE)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if let Some(l) = &self.logo {
                        let r = l.resolution();
                        ui.add(egui::Image::new(l).fit_to_exact_size(Vec2::new(r[0] as f32 * 0.8, r[1] as f32 * 0.8)));
                    }
                    ui.label(egui::RichText::new("astrocrab").monospace().size(19.0).color(INK));
                    ui.separator();
                    self.frame_menu(ui, &ctx);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(egui::RichText::new("Keys").size(13.0)).clicked() {
                            self.keys_open = !self.keys_open;
                        }
                        self.save_menu(ui);
                        self.observatory_button(ui);
                        self.actions_button(ui);
                        self.survey_button(ui);
                        self.discover_button(ui);
                        let label = if self.observatory.open || self.actions.open {
                            "Local analysis"
                        } else if self.offline {
                            "Offline"
                        } else if self.built.data["catalogue"]["mode"].as_str().is_some_and(|s| s.contains("online")) {
                            "Field lookup requested"
                        } else {
                            "Catalogue lookup on Query"
                        };
                        if ui.available_width() > 200. {
                            ui.label(egui::RichText::new(label).color(MUTED).size(12.5));
                        }
                    });
                });
            });

        // ---- The side panel: light, as the page
        let side_w = side_width(ui.available_width());
        let side = egui::Panel::right("side").default_size(side_w).min_size(280.0);
        // Progress messages must not shrink the panel and move the field
        // underneath the pointer while a fit is running.
        let side = if self.survey.open { side.exact_size(side_w) } else { side };
        side.frame(
            egui::Frame::new()
                .fill(Color32::WHITE)
                .inner_margin(egui::Margin::symmetric(16, 8))
                .stroke(Stroke::new(1.0, RULE)),
        )
        .show(ui, |ui| {
            if self.survey.open {
                self.survey_panel(ui);
            } else if self.actions.open {
                self.actions_panel(ui);
            } else if self.observatory.open {
                self.observatory_panel(ui);
            } else {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.side(ui, &ctx));
            }
        });

        // ---- The stage: tools, image, bar
        egui::CentralPanel::default().frame(egui::Frame::new().fill(STAGE)).show(ui, |ui| {
            egui::Panel::top("tools")
                .exact_size(TOOLS)
                .frame(egui::Frame::new().fill(STRIP).inner_margin(egui::Margin::symmetric(8, 0)))
                .show(ui, |ui| {
                    strip(ui, |ui| {
                        ui.horizontal_centered(|ui| self.tools(ui, &ctx));
                    });
                });
            if self.compare.open && !self.actions.open && !self.observatory.open && self.built.large.is_none() {
                egui::Panel::top("compare-bar")
                    .exact_size(64.)
                    .frame(egui::Frame::new().fill(STRIP).inner_margin(egui::Margin::symmetric(10, 2)))
                    .show(ui, |ui| strip(ui, |ui| self.compare_bar(ui, &ctx)));
            }
            egui::Panel::bottom("bottom")
                .exact_size(FOOTER)
                .frame(egui::Frame::new().fill(STRIP).inner_margin(egui::Margin::symmetric(12, 0)))
                .show(ui, |ui| {
                    strip(ui, |ui| {
                        ui.horizontal_centered(|ui| self.bar(ui));
                    });
                });
            egui::CentralPanel::default().frame(egui::Frame::new().fill(STAGE)).show(ui, |ui| self.canvas(ui, &ctx));
        });
        if self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}

impl App {
    fn drops(&mut self, ctx: &egui::Context) {
        // Dropped files open in their own window (another process), so this one keeps its state.
        let dropped: Vec<std::path::PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for p in dropped {
            let session = p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
                s.ends_with(".session") || s.rsplit_once(".session-").is_some_and(|(_, n)| n.parse::<u32>().is_ok())
            }) && p.extension().is_some_and(|s| s == "json");
            if session {
                // A session never chooses its own primary file.
                let mut c = Command::new(program());
                c.args(["view", "--window", "--session"]).arg(&p).arg(&self.image_path).stdin(Stdio::null());
                if self.offline {
                    c.arg("--offline");
                }
                if self.built.large.is_none() {
                    c.arg("--full");
                }
                self.spawn_viewer(c, &p);
                continue;
            }
            if self.compare.open && !self.actions.open && !self.observatory.open && self.built.large.is_none() {
                self.compare.add(super::layers::Source::File(p));
                continue;
            }
            if self.survey.open {
                self.survey.dropped(&p);
                continue;
            }
            if self.actions.open {
                self.actions.dropped(&p);
                continue;
            }
            if self.observatory.open {
                self.observatory.dropped(&p);
                continue;
            }
            let mut c = Command::new(program());
            c.args(["view", "--window", "--threads", &self.built.threads.to_string()]).arg(&p).stdin(Stdio::null());
            if self.offline {
                c.arg("--offline");
            }
            self.spawn_viewer(c, &p);
        }
    }

    fn spawn_viewer(&mut self, mut c: Command, p: &std::path::Path) {
        match c.spawn() {
            Ok(child) => {
                std::thread::spawn(move || {
                    let mut child = child;
                    let _ = child.wait();
                });
                self.message = Some(format!("Opened {} in a new window.", basename(&p.to_string_lossy())));
            }
            Err(e) => self.message = Some(format!("Could not open that file: {e}")),
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (fit, one, d, c, l, inv, q, esc, copy, slash, help, export) = ctx.input(|i| {
            use egui::{Key, Modifiers};
            let plain = |key| shortcut(&i.events, key, Modifiers::NONE);
            let command = |key| shortcut(&i.events, key, Modifiers::COMMAND);
            (
                plain(Key::Num0) || plain(Key::F),
                plain(Key::Num1),
                plain(Key::D),
                plain(Key::C),
                plain(Key::L),
                plain(Key::I),
                plain(Key::Q),
                plain(Key::Escape),
                // winit translates the standard platform shortcut into a Copy event.
                i.events.iter().any(|e| matches!(e, egui::Event::Copy)) || command(Key::C),
                plain(Key::Slash),
                i.key_pressed(Key::Questionmark),
                command(Key::E),
            )
        });
        if self.survey_key(ctx, esc) {
            return;
        }
        if fit {
            self.fitted = false;
        }
        if one {
            self.view.zoom = 1.0 / f64::from(ctx.pixels_per_point());
            self.touched = true;
        }
        if self.observatory.open {
            self.observatory.layers.toggle(d, c, l);
        } else if !self.actions.open {
            self.show_det ^= d;
            self.show_cat ^= c;
            self.show_labels ^= l;
        }
        if inv {
            self.invert = !self.invert;
            self.texture.clear();
            self.compare.clear_tiles();
            self.process.invalidate();
        }
        if q && !self.observatory.open && !self.actions.open && self.survey.can_query_point() {
            if self.survey.open {
                self.survey.close();
                self.show_object();
            }
            self.ask(ctx);
        }
        if export && self.sel.is_some() {
            self.message = Some(match self.save_selection() {
                Ok(p) => format!("Saved {p}"),
                Err(e) => format!("Not saved: {e}"),
            });
        }
        if help {
            self.keys_open = !self.keys_open;
        }
        if slash && !self.observatory.open && !self.actions.open && !self.survey.open && self.built.large.is_none() {
            self.show_object();
            self.focus_find = true;
        }
        if self.actions_key(ctx, esc) || self.observatory_keys(ctx, esc) {
            return;
        }
        if esc {
            if self.series.blink.is_some() {
                self.stop_blink();
            } else if self.job.is_some() {
                self.cancel();
            } else {
                self.sel = None;
            }
        }
        if copy && let Some(t) = self.coords_text() {
            ctx.copy_text(t);
            self.message = Some("Coordinates copied.".into());
        }
    }

    fn tools(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let centre = self.canvas_centre;
        let limits = (0.001 / f64::from(ctx.pixels_per_point()), 256.0);
        if ui.button("−").clicked() {
            self.view.zoom_at(centre, centre, 0.8, limits);
            self.touched = true;
        }
        let physical = self.view.zoom * f64::from(ctx.pixels_per_point());
        let digits = if physical < 0.1 {
            3
        } else if physical < 1.0 {
            2
        } else {
            1
        };
        ui.label(mono(format!("{:.*}×", digits, physical)).color(STRIP_DIM));
        if ui.button("+").clicked() {
            self.view.zoom_at(centre, centre, 1.25, limits);
            self.touched = true;
        }
        if ui.button("Fit").clicked() {
            self.fitted = false;
        }
        if ui.button("1:1").clicked() {
            self.view.zoom = 1.0 / f64::from(ctx.pixels_per_point());
            self.touched = true;
        }
        let before = (self.stretch, self.invert);
        ui.scope(|ui| {
            ui.menu_button("Stretch", |ui| {
                ui.selectable_value(&mut self.stretch, Stretch::Auto, "Auto");
                ui.selectable_value(&mut self.stretch, Stretch::ZScale, "ZScale");
                ui.selectable_value(&mut self.stretch, Stretch::MinMax, "Min / max");
                ui.selectable_value(&mut self.stretch, Stretch::Linear, "Linear");
                ui.selectable_value(&mut self.stretch, Stretch::Log, "Log");
                ui.selectable_value(&mut self.stretch, Stretch::Asinh, "Asinh");
            });
        });
        ui.toggle_value(&mut self.invert, "Invert");
        if before != (self.stretch, self.invert) {
            self.stop_blink();
            if matches!(self.stretch, Stretch::Auto | Stretch::ZScale | Stretch::MinMax) {
                self.inspect.range = None;
            }
            self.texture.clear();
            self.compare.clear_tiles();
            self.process.invalidate();
            ctx.request_repaint();
        }
        if self.built.large.is_some() {
            return;
        }
        if self.actions.open {
            return;
        }
        if !self.observatory.open
            && ui
                .selectable_label(self.compare.open, "Compare")
                .on_hover_text("Compare survey images on this WCS")
                .clicked()
        {
            self.stop_blink();
            self.compare.open = !self.compare.open;
        }
        ui.menu_button("Marks", |ui| {
            if self.observatory.open {
                self.observatory.layers.menu(ui);
                return;
            }
            ui.checkbox(&mut self.show_det, "Detections (D)");
            ui.checkbox(&mut self.show_cat, "Catalogue objects (C)");
            ui.checkbox(&mut self.show_labels, "Labels (L)");
            if let Some(layer) = &self.built.diffuse {
                ui.separator();
                if ui.checkbox(&mut self.show_diffuse, format!("Diffuse light ({})", layer.regions.len())).changed() {
                    self.texture.clear();
                    self.process.invalidate();
                }
                ui.label(small("Orange +   Cyan −"));
            }
        });
    }

    fn bar(&mut self, ui: &mut egui::Ui) {
        let (w, h) = self.size();
        let spp = self.built.data["arcsec_per_pixel"].as_f64();
        ui.label(mono(format!("{w} × {h} px")).color(STRIP_TEXT));
        ui.separator();
        let text = match self.hover {
            Some((x, y)) if pixel_of(x, y, w, h).is_some() => {
                let pix = pixel_of(x, y, w, h);
                let v = pix.and_then(|(i, j)| self.pixel_value(i, j).ok());
                let sky = self.sky_at(x, y).filter(|_| pix.is_some());
                let mut t = format!("X {x:.3}  Y {y:.3}");
                if let Some(v) = v {
                    t += &format!("  value {v:.4}");
                }
                if let Some((r, d)) = sky {
                    t += &format!("  RA {r:.5}  Dec {d:+.5}");
                }
                t
            }
            _ => spp.map_or("no sky position: pixels only".to_string(), |s| format!("{s:.3}″/px")),
        };
        ui.label(mono(text).color(STRIP_TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(region) = &self.built.large {
                ui.label(mono(region.status()).color(STRIP_TEXT));
            } else if !self.observatory.open && !self.actions.open {
                ui.label(mono(super::detection_label(&self.built.data)).color(STRIP_TEXT));
            }
        });
    }

    fn coords_text(&self) -> Option<String> {
        let (x, y, _) = self.target().or_else(|| self.sel.as_ref().map(|s| (s.x, s.y, String::new())))?;
        match self.sky_at(x, y) {
            Some((ra, dec)) => Some(format!("{ra:.6} {dec:+.6}  ({})  pixel {x:.3},{y:.3}", sexagesimal(ra, dec))),
            None => Some(format!("pixel {x:.3},{y:.3}")),
        }
    }

    fn command_text(&self) -> Option<String> {
        self.check_origin().ok()?;
        let (x, y, _) = self.target()?;
        let prefix = self.built.data["command"].as_str()?;
        Some(format!("{prefix}{x:.3} {y:.3}"))
    }

    fn canvas(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (w, h) = self.size();
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        let centre = (f64::from(rect.center().x), f64::from(rect.center().y));
        self.canvas_centre = centre;
        let size = (f64::from(rect.width()), f64::from(rect.height()));
        if !self.fitted || (!self.touched && self.canvas_size != size) {
            self.view = View::fit(w as f64, h as f64, size);
            self.fitted = true;
            self.touched = false;
        }
        self.canvas_size = size;
        let limits = (0.001 / f64::from(ctx.pixels_per_point()), 256.0);
        if resp.hovered() {
            let (scroll, pinch, ptr) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
            let factor = f64::from(pinch) * (f64::from(scroll) * 0.0025).exp();
            if (factor - 1.0).abs() > 1e-9
                && let Some(p) = ptr
            {
                self.view.zoom_at(centre, screen::fragment(p, ctx.pixels_per_point()), factor, limits);
                self.touched = true;
            }
        }
        let divider = !self.actions.open && !self.observatory.open && self.compare.drag(ctx, rect, &resp);
        if !divider && resp.dragged() {
            let d = resp.drag_delta();
            self.view.cx -= f64::from(d.x) / self.view.zoom;
            self.view.cy += f64::from(d.y) / self.view.zoom;
            self.touched = true;
        }
        let screen_view = screen::aligned(self.view, centre, f64::from(ctx.pixels_per_point()));
        let inspect_point = |p: Pos2| {
            // At 1:1 an integer X11 pointer would otherwise land on
            // the FITS boundary and report the row above the displayed one.
            screen_view.to_fits(centre, screen::fragment(p, ctx.pixels_per_point()))
        };
        self.hover = resp.hover_pos().map(inspect_point);
        if !divider
            && resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let (x, y) = inspect_point(p);
            self.stop_blink();
            if self.actions.open {
                // A Tools click is a pixel on the displayed image. Invisible
                // inspector marks must not shift a cutout or a residual.
                self.sel = Some(Sel { x, y, cands: vec![], chosen: None });
                self.message = None;
            } else if self.observatory.reviewing() {
                self.observatory_pick(x, y);
            } else if !self.observatory.open {
                self.select_at(x, y, PICK_SCREEN / self.view.zoom);
            }
        }
        if !ctx.egui_wants_keyboard_input() {
            let (l, r, plus, minus) = ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowLeft),
                    i.key_pressed(egui::Key::ArrowRight),
                    i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals),
                    i.key_pressed(egui::Key::Minus),
                )
            });
            if plus {
                self.view.zoom_at(centre, centre, 1.25, limits);
                self.touched = true;
            }
            if minus {
                self.view.zoom_at(centre, centre, 0.8, limits);
                self.touched = true;
            }
            if (l || r) && !self.observatory.open {
                self.step(if r { 1 } else { -1 });
            }
        }
        let painter = ui.painter_at(rect);
        let screen_view = screen::aligned(self.view, centre, f64::from(ctx.pixels_per_point()));
        let alternate = self.blink_frame(&painter, ctx, centre, screen_view);
        if !alternate && !self.paint_regions(&painter, centre, screen_view) {
            let wf = w as f64 + 0.5;
            let hf = h as f64 + 0.5;
            let corners = [
                ((0.5, hf), Pos2::ZERO),
                ((wf, hf), Pos2::new(1., 0.)),
                ((wf, 0.5), Pos2::new(1., 1.)),
                ((0.5, 0.5), Pos2::new(0., 1.)),
            ];
            let raster = Raster {
                pixels: &self.built.pixels,
                w,
                h,
                bin: self.built.bin,
                map: self.built.stats.mapping(self.stretch, self.inspect.range, self.contrast),
            };
            let field = Field {
                raster,
                invert: self.invert,
                diffuse: if self.actions.open {
                    self.actions.layer()
                } else {
                    self.built.diffuse.as_ref().filter(|_| self.show_diffuse && !self.observatory.open)
                },
            };
            self.texture.paint(&painter, field, screen_view, centre, &corners, &[0, 1, 2, 0, 2, 3]);
            if self.processing() {
                self.process.paint(&painter, screen_view, centre, raster.map, self.invert);
            }
            if !self.actions.open && !self.observatory.open {
                self.paint_comparison(&painter, screen_view, centre, &corners);
            }
        }
        let to_pos = |x: f64, y: f64| {
            let s = screen_view.to_screen(centre, (x, y));
            Pos2::new(s.0 as f32, s.1 as f32)
        };
        if self.actions.open {
            if !alternate {
                self.actions.paint(self, &painter, &to_pos);
            }
            return;
        }
        if self.observatory.open {
            if !alternate {
                self.observatory.paint(self, &painter, &to_pos);
            }
            return;
        }
        if self.survey.paint_plate(&painter, &to_pos) {
            return;
        }
        self.paint_tools(&painter, &to_pos);
        let selected: Option<Cand> = self.sel.as_ref().and_then(|s| s.chosen);
        let mut labels: Vec<(Pos2, String, bool)> = vec![];
        for (i, m) in self.marks().iter().enumerate() {
            let is_sel = selected == Some(Cand::Mark(i));
            if (is_sel && self.measuring()) || ((!is_sel || self.survey.discovering()) && !self.visible(i)) {
                continue;
            }
            let Some((x, y)) = self.mark_xy(i) else { continue };
            let p = to_pos(x, y);
            if !rect.expand(30.0).contains(p) {
                continue;
            }
            let colour = match m["class"].as_str() {
                Some("detection") if m["field_id"].is_number() => survey::status_color(m),
                Some("detection") => DETECTION,
                Some("ambiguous") => AMBIGUOUS,
                _ => CATALOGUE,
            };
            let stroke = Stroke::new(if is_sel { 2.2 } else { 1.2 }, if is_sel { ORANGE } else { colour });
            let a = (num(&m["mark"]["a"]).unwrap_or(4.0) * self.view.zoom).clamp(4.0, 400.0) as f32;
            let b = (num(&m["mark"]["b"]).unwrap_or(4.0) * self.view.zoom).clamp(4.0, 400.0) as f32;
            match m["mark"]["shape"].as_str() {
                Some("square") => {
                    painter.rect_stroke(
                        Rect::from_center_size(p, Vec2::splat(a.clamp(7.0, 14.0) * 2.0)),
                        0.0,
                        stroke,
                        egui::StrokeKind::Middle,
                    );
                }
                Some("diamond") => {
                    let r = a.clamp(7.0, 16.0);
                    painter.add(Shape::closed_line(
                        vec![
                            p + Vec2::new(0.0, -r),
                            p + Vec2::new(r, 0.0),
                            p + Vec2::new(0.0, r),
                            p + Vec2::new(-r, 0.0),
                        ],
                        stroke,
                    ));
                }
                _ => {
                    painter.circle_stroke(p, a.max(b).max(6.0), stroke);
                }
            }
            if self.show_labels || is_sel {
                labels.push((p, m["label"].as_str().or(m["name"].as_str()).unwrap_or("").to_string(), is_sel));
            }
        }
        // Labels only where they do not overlap one another; the selected one is always drawn.
        let mut taken: Vec<Rect> = vec![];
        labels.sort_by_key(|l| !l.2);
        for (p, t, is_sel) in labels {
            let r =
                Rect::from_min_size(p + Vec2::new(10.0, -22.0), Vec2::new(7.2 * t.chars().count() as f32 + 8.0, 16.0));
            if !is_sel && (taken.iter().any(|o| o.intersects(r)) || self.view.zoom < 1.2 && t.len() > 3) {
                continue;
            }
            taken.push(r);
            if is_sel {
                painter.rect_filled(r, 2.0, ORANGE);
                painter.text(r.center(), Align2::CENTER_CENTER, t, FontId::monospace(11.5), INK);
            } else {
                painter.text(r.left_top(), Align2::LEFT_TOP, t, FontId::monospace(11.5), STRIP_TEXT);
            }
        }
        for (i, pin) in self.pins().iter().enumerate() {
            if let (Some(x), Some(y)) = (num(&pin["x"]), num(&pin["y"])) {
                let p = to_pos(x, y);
                let on = selected == Some(Cand::Pin(i));
                if !on && !self.show_det {
                    continue;
                }
                let s = Stroke::new(if on { 2.2 } else { 1.2 }, ORANGE);
                painter.line_segment([p + Vec2::new(-8.0, 0.0), p + Vec2::new(8.0, 0.0)], s);
                painter.line_segment([p + Vec2::new(0.0, -8.0), p + Vec2::new(0.0, 8.0)], s);
            }
        }
        if let Some(s) = &self.sel {
            let p = to_pos(s.x, s.y);
            if self.built.large.is_some() {
                if !self.measuring() {
                    for dir in [Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y] {
                        let segment = [p + dir * 4., p + dir * 12.];
                        painter.line_segment(segment, Stroke::new(3., STAGE));
                        painter.line_segment(segment, Stroke::new(1.5, ORANGE));
                    }
                }
                return;
            }
            let st = Stroke::new(1.0, Color32::from_white_alpha(210));
            painter.line_segment([p + Vec2::new(-5.0, 0.0), p + Vec2::new(5.0, 0.0)], st);
            painter.line_segment([p + Vec2::new(0.0, -5.0), p + Vec2::new(0.0, 5.0)], st);
        }
    }

    /// Previous or next source in order of X among all the marks.
    fn step(&mut self, dir: i32) {
        let mut order: Vec<usize> = (0..self.marks().len()).filter(|&i| self.mark_xy(i).is_some()).collect();
        order.sort_by(|&a, &b| self.mark_xy(a).unwrap().0.total_cmp(&self.mark_xy(b).unwrap().0));
        if order.is_empty() {
            return;
        }
        let at = match self.sel.as_ref().and_then(|s| s.chosen) {
            Some(Cand::Mark(i)) => order.iter().position(|&o| o == i),
            _ => None,
        };
        let next = match at {
            Some(k) => (k as i32 + dir).rem_euclid(order.len() as i32) as usize,
            None => 0,
        };
        self.select_mark(order[next], true);
        self.touched = true;
    }

    fn find_box(&mut self, ui: &mut egui::Ui) {
        let r = ui.add(
            egui::TextEdit::singleline(&mut self.find).hint_text("Find by name  ( / )").desired_width(f32::INFINITY),
        );
        if self.focus_find {
            r.request_focus();
            self.focus_find = false;
        }
        if self.find.trim().is_empty() {
            return;
        }
        let q = self.find.trim().to_lowercase();
        let hits: Vec<usize> = (0..self.marks().len())
            .filter(|&i| {
                let m = &self.marks()[i];
                ["name", "label"].iter().any(|k| m[*k].as_str().is_some_and(|s| s.to_lowercase().contains(&q)))
            })
            .take(8)
            .collect();
        if hits.is_empty() {
            ui.label(small("No source has that name."));
        }
        for i in hits {
            let m = &self.marks()[i];
            let t = format!("{}   {}", m["name"].as_str().unwrap_or("?"), m["class"].as_str().unwrap_or(""));
            if ui.selectable_label(false, t).clicked() {
                self.select_mark(i, true);
                self.touched = true;
                self.find.clear();
            }
        }
    }

    fn side(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.add_space(4.0);
        let product = match self.built.data["product"].as_str() {
            Some("DISPLAY") => Some("Filtered pixels · use HDU 1 for measurements"),
            Some("WEIGHT") => Some("Relative weight · overlap map"),
            Some("COADD") => Some("Combined light · HDU 1 shows coverage"),
            Some("SPLIT") => Some("Split group · sky subtracted"),
            Some("DEPTH") => Some("Depth · mag/arcsec²"),
            Some("NBOX") => Some("Number of sky boxes"),
            Some("SKY") => Some("Fitted sky"),
            Some("NOISE") => Some("Local noise"),
            Some("HALO") => Some("Modelled stellar wings"),
            Some("RIDGE") => Some("Signed ridge score"),
            Some("CALIB") => Some("Calibrated exposure"),
            Some("COVERAGE") => Some("Coverage · number of exposures"),
            Some("SOURCE") => Some("Unfiltered input"),
            Some("STACK") => Some("Stack · HDU 1 shows coverage"),
            _ => None,
        };
        if let Some(label) = product {
            ui.label(small(label).color(ACCENT));
        }
        if let Some(err) = self.built.large.as_ref().and_then(|large| large.error()) {
            ui.label(small(err).color(ACCENT));
        }
        self.panel_tabs(ui);
        if self.panel_contents(ui, ctx) {
            return;
        }
        if self.built.large.is_none() {
            self.find_box(ui);
        }
        ui.add_space(8.0);
        let mut copied: Option<String> = None;
        match self.sel.clone() {
            None => self.field_summary(ui),
            Some(sel) => self.selection(ui, ctx, &sel, &mut copied),
        }
        if let Some(u) = copied {
            ctx.copy_text(u);
            self.message = Some("Link copied.".into());
        }
        if let Some(m) = &self.message {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(m).color(ACCENT).size(12.5));
        }
        ui.add_space(10.0);
        ui.separator();
        self.details(ui);
    }

    fn field_summary(&mut self, ui: &mut egui::Ui) {
        let d = &self.built.data;
        if let Some(reason) = self.display_notice() {
            ui.label(bold("Inspect a pixel").size(20.0));
            ui.label(small(reason));
            ui.label(small("Click a pixel to read its position and value. Select the other HDU to return to the measurement plane."));
            return;
        }
        if self.built.large.is_some() {
            ui.label(bold("Inspect a pixel").size(20.0));
            ui.label(small("Click for the original value and position. Press 1 for full resolution or F to fit."));
            if !self.has_sky() {
                ui.label(small("No supported WCS. Positions are in FITS pixels.").color(ACCENT));
            }
            ui.add_space(6.);
            ui.label(small("Load the entire plane for field analysis, overlays, processing and blink."));
            self.full_plane_offer(ui);
            return;
        }
        ui.label(bold("Field").size(20.0));
        ui.add_space(2.0);
        let n = d["detections"].as_u64().unwrap_or(0);
        let cat = self.marks().len() as u64 - n;
        ui.label(format!(
            "{}{}",
            super::detection_label(d),
            if cat > 0 { format!(" · {}", super::count(cat as usize, "catalogue object")) } else { String::new() }
        ));
        if let Some(e) = d["no_sky"].as_str() {
            ui.add_space(4.0);
            ui.colored_label(ACCENT, "No sky position");
            ui.label(small(format!("{e}. Only pixel coordinates are available.")));
        }
        ui.add_space(6.0);
        ui.label(small(
            "Click a source or pixel to inspect it. Use Marks to show detections (D) or catalogue entries (C).",
        ));
        if !self.offline && self.has_sky() && self.display_notice().is_none() {
            ui.label(small(
                "Press Q to query the selection. A field query sends the sky position and radius to public catalogues.",
            ));
        }
        if self.show_diffuse
            && let Some(layer) = &self.built.diffuse
        {
            ui.label(small(format!(
                "{}. Orange is positive and cyan is negative. Click a tinted pixel for its footprint.",
                super::count(layer.regions.len(), "diffuse region")
            )));
        }
        ui.add_space(6.);
        let label = if self.survey.report.is_some() {
            "Browse field results"
        } else if self.has_sky() {
            "Analyse the field"
        } else {
            "Solve this image"
        };
        ui.horizontal_wrapped(|ui| {
            if ui.button(label).on_hover_text("Field analysis (G)").clicked() {
                self.toggle_survey();
            }
            if self.has_sky()
                && !self.offline
                && self.survey.report.is_none()
                && main_button(ui, true, "Query whole field")
                    .on_hover_text("Check the header and search all supported field catalogues")
                    .clicked()
            {
                self.toggle_survey();
                self.start_survey(ui.ctx(), true);
            }
        });
    }

    fn selection(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, sel: &Sel, copied: &mut Option<String>) {
        let (w, h) = self.size();
        ui.spacing_mut().item_spacing.y = 3.0;
        if let Some((x, y, _)) = self.target() {
            self.survey.position_warning(ui, x, y);
        }
        if self.show_diffuse
            && let Some(layer) = &self.built.diffuse
            && let Some((x, y)) = pixel_of(sel.x, sel.y, w, h)
            && let Some(r) = layer.at(x, y)
        {
            ui.label(bold(format!("Diffuse #{} · {}", r.id, r.sign)));
            ui.label(mono(format!("{} px · Score {:.2} at {} px", r.area_px, r.score, r.scale_px)));
            ui.label(small(format!(
                "Footprint flux {:.3}{}",
                r.flux,
                r.mag_per_arcsec2.map_or(String::new(), |m| format!(" · {m:.2} mag/arcsec²"))
            )));
            if let Some(label) = r.split {
                ui.label(small(label));
            }
            if !r.flags.is_empty() {
                ui.label(small(r.flags.join(", ").replace('_', " ")));
            }
            ui.separator();
        }
        if sel.cands.len() > 1 && sel.chosen.is_none() {
            ui.label(bold("Several sources").size(20.0));
            ui.label(small(format!("{} sources are near the click. None is chosen for you.", sel.cands.len())));
            ui.add_space(6.0);
            for c in &sel.cands {
                let t = match *c {
                    Cand::Mark(i) => {
                        let m = &self.marks()[i];
                        let (x, y) = self.mark_xy(i).unwrap_or((f64::NAN, f64::NAN));
                        format!(
                            "{}   {}   {:.2} px away",
                            m["name"].as_str().unwrap_or("?"),
                            m["class"].as_str().unwrap_or(""),
                            ((x - sel.x).powi(2) + (y - sel.y).powi(2)).sqrt()
                        )
                    }
                    Cand::Pin(i) => format!("saved report {i}"),
                };
                if ui.button(t).clicked()
                    && let Some(s) = self.sel.as_mut()
                {
                    s.chosen = Some(*c);
                }
            }
            return;
        }
        let key = self
            .target()
            .map(|(x, y, _)| format!("{}|{}|{}|{x:.3}|{y:.3}", self.name, self.built.part, self.built.plane));
        // Title and the one action to take it away
        let (title, sub) = match sel.chosen {
            Some(Cand::Mark(i)) => {
                let m = &self.marks()[i];
                (m["name"].as_str().unwrap_or("?").to_string(), m["class"].as_str().unwrap_or("").to_string())
            }
            Some(Cand::Pin(_)) => ("Pixel".to_string(), "from a saved report".to_string()),
            None if self.built.large.is_some() => ("Pixel".to_string(), "original FITS sample".to_string()),
            None => ("Pixel".to_string(), "no point source selected".to_string()),
        };
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.label(bold(title).size(22.0));
                ui.label(small(sub));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                let cmd = self.command_text().filter(|_| self.has_sky());
                if main_button(ui, cmd.is_some(), "Copy command")
                    .on_hover_text(
                        "An `astrocrab identify` that repeats this query. Run it in the folder of the original FITS",
                    )
                    .clicked()
                    && let Some(t) = cmd
                {
                    ctx.copy_text(t);
                    self.message = Some(
                        "Command copied. Run it in the folder of the original FITS, or choose the same file.".into(),
                    );
                }
            });
        });
        ui.add_space(6.0);
        if let Some(i) = self.mark_index(sel)
            && self.marks()[i]["measured"].is_object()
        {
            self.compare.checks(ui, i);
        }
        let (x, y) = match sel.chosen {
            Some(Cand::Mark(i)) => self.mark_xy(i).unwrap_or((sel.x, sel.y)),
            _ => (sel.x, sel.y),
        };
        let inside = pixel_of(x, y, w, h);
        match (sel.chosen, self.sky_at(x, y).filter(|_| inside.is_some())) {
            (_, Some((ra, dec))) => {
                field_row(ui, "RA", format!("{ra:.7}°"), None);
                field_row(ui, "Dec", format!("{dec:+.7}°"), None);
            }
            _ if !self.has_sky() => {
                ui.label(small("No sky position for this image."));
            }
            _ => {}
        }
        field_row(
            ui,
            "X, Y",
            format!("{x:.3}, {y:.3}"),
            Some(if matches!(sel.chosen, Some(Cand::Mark(_))) { "centroid" } else { "clicked position" }),
        );
        if let Some((i, j)) = inside {
            field_row(
                ui,
                "Pixel",
                format!("{i}, {j}"),
                Some(&match self.pixel_value(i, j) {
                    Ok(v) if self.built.large.is_some() => format!("value {v}"),
                    Ok(v) => format!("value {v:.5}"),
                    Err(e) => e,
                }),
            );
        } else {
            ui.colored_label(ACCENT, "This position is outside the image.");
        }
        if let Some(Cand::Mark(_)) = sel.chosen
            && let Some(m) = self.mark_of(sel)
            && let Some((mx, my)) = self.mark_xy(self.mark_index(sel).unwrap_or(0))
        {
            let d = ((mx - sel.x).powi(2) + (my - sel.y).powi(2)).sqrt();
            if d > 0.005 {
                ui.label(small(format!("The click was {d:.2} px from the centroid.")));
            }
            if let Some(f) = m["flags"].as_array().filter(|f| !f.is_empty()) {
                ui.colored_label(
                    ACCENT,
                    format!("Flags: {}", f.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
                );
            }
        }
        ui.add_space(8.0);
        if self.built.large.is_some() {
            if !self.offline && self.has_sky() && self.display_notice().is_none() {
                self.catalogues(ui, ctx, sel, key, copied);
            }
        } else {
            // Tabs
            ui.horizontal(|ui| {
                for (t, name) in [(Tab::Catalogues, "Catalogues"), (Tab::Measurements, "Detection")] {
                    let on = self.tab == t;
                    let r = ui.selectable_label(
                        on,
                        egui::RichText::new(name).color(if on { BLUE } else { MUTED }).size(14.0),
                    );
                    if r.clicked() {
                        self.tab = t;
                    }
                }
            });
            ui.separator();
            match self.tab {
                Tab::Measurements => self.measurements(ui, sel),
                Tab::Catalogues => self.catalogues(ui, ctx, sel, key, copied),
            }
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let coords = self.coords_text();
            if ui.add_enabled(coords.is_some(), egui::Button::new("Copy coordinates")).clicked()
                && let Some(t) = coords
            {
                ctx.copy_text(t);
                self.message = Some("Coordinates copied.".into());
            }
            if ui.button("Save selection (JSON)").clicked() {
                self.message = Some(match self.save_selection() {
                    Ok(p) => format!("Saved {p}"),
                    Err(e) => format!("Not saved: {e}"),
                });
            }
        });
    }

    fn mark_index(&self, sel: &Sel) -> Option<usize> {
        match sel.chosen {
            Some(Cand::Mark(i)) => Some(i),
            _ => None,
        }
    }

    fn mark_of(&self, sel: &Sel) -> Option<Value> {
        self.mark_index(sel).map(|i| self.marks()[i].clone())
    }

    fn measurements(&mut self, ui: &mut egui::Ui, sel: &Sel) {
        let Some(m) = self.mark_of(sel) else {
            ui.label(small(
                "This is a position, not a detection, so nothing is measured here. The pixel value is above.",
            ));
            return;
        };
        let me = &m["measured"];
        if me.is_object() {
            egui::Grid::new("measured").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
                for (k, label, dg) in [
                    ("snr", "Signal / noise", 1),
                    ("flux", "Flux", 5),
                    ("flux_error", "Flux error", 5),
                    ("fwhm_pixels", "FWHM (px)", 2),
                    ("ellipticity", "Ellipticity", 3),
                    ("error_pixels", "Centre error (px)", 3),
                ] {
                    ui.label(small(label));
                    ui.label(mono(fmt(&me[k], dg)));
                    ui.end_row();
                }
            });
            ui.label(small(format!(
                "The centre error is measured. A point query adds an assumed {} arcsec of WCS error.",
                self.point_uncertainty()
            )));
        } else {
            ui.label(small("This object comes from a catalogue and was not measured in the image."));
        }
        for (k, label) in [
            ("catalogue_class", "Published class"),
            ("catalogue_match", "Catalogue match"),
            ("ambiguity", "Ambiguity"),
            ("redshift", "Redshift"),
            ("magnitude", "Magnitude"),
        ] {
            if !m[k].is_null() {
                let t = if m[k].is_string() { m[k].as_str().unwrap_or("").to_string() } else { m[k].to_string() };
                ui.horizontal_wrapped(|ui| {
                    ui.label(small(label));
                    ui.label(crate::model::clean(&t));
                });
            }
        }
    }

    fn catalogues(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        sel: &Sel,
        key: Option<String>,
        copied: &mut Option<String>,
    ) {
        let saved = self.reports_of(sel.chosen);
        let state = key.as_ref().and_then(|k| self.results.get(k).cloned());
        // The question first: the button, and what it will do
        let blocker = self.query_blocker().filter(|_| !matches!(state, Some(QueryState::Running { .. })));
        ui.horizontal(|ui| {
            if main_button(ui, blocker.is_none(), "Query services (Q)").clicked() {
                self.ask(ctx);
            }
            if self.job.is_some() && ui.button("Cancel (Esc)").clicked() {
                self.cancel();
            }
        });
        if !self.offline && self.has_sky() && self.display_notice().is_none() {
            ui.collapsing("More catalogues",|ui|{
                ui.label(small("Repeat the point search and include VizieR and registered VO cone services. Slow. Can contact many more servers."));
                if ui.add_enabled(blocker.is_none() && self.job.is_none(),egui::Button::new("Search VizieR and VO")).clicked() {
                    self.ask_position(ctx,true);
                }
            });
        }
        match &blocker {
            Some(why) => {
                ui.label(small(why.clone()));
            }
            None => {
                if let Some((x, y, _)) = self.target()
                    && let Some((ra, dec)) = self.sky_at(x, y)
                {
                    egui::CollapsingHeader::new(small("What will be sent")).show(ui, |ui| {
                        ui.label(small(format!(
                            "This position (RA {ra:.6}, Dec {dec:+.6}, ICRS) and a search radius, to the public catalogue services, and the exposure date if the header has one. No pixels, file name or header. It is asked once, now."
                        )));
                    });
                }
            }
        }
        if let Some(j) = &self.job
            && Some(&j.key) != key.as_ref()
        {
            ui.label(small(
                "A query for another position is still running. Its answer is kept for that position only.",
            ));
        }
        ui.add_space(6.0);
        match &state {
            Some(QueryState::Done(answer)) => {
                ui.horizontal_wrapped(|ui| {
                    for (label, ext, hint) in [
                        ("Save answer", "json", "Save the full point query for Field → Open saved"),
                        ("HTML", "html", "Save a readable report with all services and position evidence"),
                        ("Markdown", "md", "Save a Markdown report for your observing notes"),
                    ] {
                        if ui.button(label).on_hover_text(hint).clicked() {
                            let saved = answer.save(self, ext);
                            self.saved(saved);
                        }
                    }
                });
                report_view(ui, &answer.summary, true, copied)
            }
            Some(QueryState::Running { since }) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Waiting for the services… {} s", since.elapsed().as_secs()));
                });
                ui.label(small("You can select something else: this answer is kept for this position only."));
            }
            Some(QueryState::Failed(e)) => {
                ui.colored_label(ACCENT, format!("The query failed: {e}"));
            }
            Some(QueryState::Cancelled) => {
                ui.label(small("Cancelled. No answer was kept."));
            }
            _ => {
                if saved.is_empty() && blocker.is_none() {
                    ui.label(small("Nothing has been asked for this position."));
                }
            }
        }
        for r in &saved {
            ui.add_space(8.0);
            report_view(ui, r, false, copied);
        }
        if let Some(i) = self.mark_index(sel) {
            self.survey_evidence(ui, i);
        }
    }

    fn details(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(small("Field details")).show(ui, |ui| {
            let d = &self.built.data;
            let cat = &d["catalogue"];
            ui.label(small(format!(
                "Catalogue: {}{}",
                cat["mode"].as_str().unwrap_or("offline"),
                cat["file"].as_str().map_or(String::new(), |f| format!(" ({f})"))
            )));
            if let Some(p) = d["projection"].as_str() {
                ui.label(small(format!("Projection {p}; FITS origin 1,1, Y up")));
            }
            if d["detection_status"].is_null() {
                ui.label(small(format!(
                    "{} measured in the whole image",
                    d["counts"]["detections_measured_in_the_whole_image"]
                        .as_u64()
                        .unwrap_or(d["detections"].as_u64().unwrap_or(0))
                )));
            }
            if let Some(sha) = self.built.sha256.as_deref() {
                ui.label(small(format!("SHA-256 {}… (the file is only read)", &sha[..16])));
            }
            for n in d["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                ui.label(small(n));
            }
            ui.label(small(format!(
                "Opened in {:.2} s. Stretch changes only what is drawn.",
                self.opened_in.as_secs_f64()
            )));
        });
        egui::CollapsingHeader::new(small("Keys")).open(if self.keys_open { Some(true) } else { None }).show(
            ui,
            |ui| {
                for (k, t) in [
                    ("Wheel / pinch", "zoom around the pointer"),
                    ("Drag", "pan"),
                    ("Click", "select a source or a pixel"),
                    ("0  F", "fit the window"),
                    ("1", "one image pixel per screen pixel"),
                    ("+  −", "zoom"),
                    ("← →", "previous / next source"),
                    ("D  C  L", "detections, catalogue, labels"),
                    ("I", "invert"),
                    ("Q", "query the selection"),
                    ("G", "solve and match the field"),
                    ("Esc", "cancel the query, or clear"),
                    ("/", "find by name"),
                    ("Ctrl+C", "copy coordinates"),
                    ("Ctrl+E", "save the selection as JSON"),
                    ("Ctrl+S", "save the view session"),
                    ("PgUp / Dn", "previous / next file"),
                    ("[   ]", "previous / next plane"),
                    ("B", "blink against the last frame"),
                    ("R", "set or clear ruler origin"),
                    ("T", "toggle the source table"),
                    ("A", "open local Tools"),
                    ("O", "open local Observatory"),
                    ("Drop a FITS", "open it in a new window"),
                ] {
                    ui.horizontal(|ui| {
                        ui.add_sized([96.0, 16.0], egui::Label::new(mono(k)));
                        ui.label(small(t));
                    });
                }
            },
        );
    }

    /// Writes what is on the panel to NAME.selection.json in the current folder, never over an existing file.
    fn save_selection(&self) -> Result<String, String> {
        let s = self.sel.as_ref().ok_or("nothing is selected")?;
        let (x, y, what) = self.target().unwrap_or((s.x, s.y, "pixel".into()));
        let key = format!("{}|{}|{}|{x:.3}|{y:.3}", self.name, self.built.part, self.built.plane);
        let live = self.live_report(&key);
        let mut doc = json!({
            "schema": "astrocrab.view.selection", "version": 1, "astrocrab": env!("CARGO_PKG_VERSION"),
            "file": self.name, "sha256": self.checksum()?, "part": self.built.part, "plane": self.built.plane,
            "clicked": {"x": s.x, "y": s.y}, "target": what, "target_pixel": {"x": x, "y": y},
            "sky": self.sky_at(x, y).map(|(ra, dec)| json!({"ra": ra, "dec": dec})),
            "mark": match s.chosen { Some(Cand::Mark(i)) => self.marks()[i].clone(), _ => Value::Null },
            "saved_reports": self.reports_of(s.chosen), "live_report": live,
            "command": self.command_text(),
        });
        if self.built.large.is_some()
            && let Some((i, j)) = pixel_of(x, y, self.size().0, self.size().1)
        {
            doc["pixel"] = json!({"x":i,"y":j,"value":self.pixel_value(i,j)?});
        }
        if let Some(calibration) = self.survey.calibration_at(x, y) {
            doc["calibration"] = calibration;
        }
        if let Some(i) = self.mark_index(s)
            && self.built.data["field"].is_object()
        {
            doc["field"] = self.selection_field(i);
        }
        if let Some(i) = self.mark_index(s)
            && self.compare.open
            && self.marks()[i]["measured"].is_object()
        {
            doc["primary_photometry"] = self.compare.primary(i);
            doc["other_exposures"] = self.compare.evidence(i);
        }
        self.save_bytes("selection", "json", &serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_follow_the_key_press_even_if_modifiers_change_before_paint() {
        use egui::{Event, Key, Modifiers};
        let event =
            |key, modifiers, pressed, repeat| Event::Key { key, physical_key: None, pressed, repeat, modifiers };
        for cmd in [Modifiers::CTRL, Modifiers::MAC_CMD] {
            let events = [
                event(Key::E, cmd | Modifiers::COMMAND, true, false),
                event(Key::E, Modifiers::NONE, false, false),
                event(Key::Q, cmd | Modifiers::COMMAND, true, false),
                event(Key::Q, Modifiers::NONE, false, false),
                event(Key::Q, Modifiers::NONE, true, true),
            ];
            assert!(shortcut(&events, Key::E, Modifiers::COMMAND));
            assert!(!shortcut(&events, Key::Q, Modifiers::NONE));
        }
        assert!(shortcut(&[event(Key::Q, Modifiers::NONE, true, false)], Key::Q, Modifiers::NONE));
    }

    #[test]
    fn the_fits_position_under_the_pointer_does_not_move_when_zooming() {
        let centre = (500.0, 400.0);
        let mut v = View { cx: 128.5, cy: 128.5, zoom: 3.0 };
        let p = (731.0, 212.0);
        let before = v.to_fits(centre, p);
        for f in [1.7, 0.4, 2.0, 1.25, 0.8] {
            v.zoom_at(centre, p, f, (0.02, 256.0));
            let now = v.to_fits(centre, p);
            assert!((now.0 - before.0).abs() < 1e-9 && (now.1 - before.1).abs() < 1e-9);
        }
    }

    #[test]
    fn screen_and_fits_agree_and_y_goes_up() {
        let centre = (400.0, 300.0);
        let v = View { cx: 50.263, cy: 34.660, zoom: 8.0 };
        let s = v.to_screen(centre, (50.263, 34.660));
        assert_eq!(s, centre);
        let up = v.to_screen(centre, (50.263, 35.660));
        assert!(up.1 < s.1);
        let back = v.to_fits(centre, v.to_screen(centre, (60.5, 20.25)));
        assert!((back.0 - 60.5).abs() < 1e-12 && (back.1 - 20.25).abs() < 1e-12);
    }

    #[test]
    fn the_first_pixel_is_one_one_and_its_edges_are_half_a_pixel_out() {
        assert_eq!(pixel_of(1.0, 1.0, 256, 256), Some((1, 1)));
        assert_eq!(pixel_of(0.49, 1.0, 256, 256), None);
        assert_eq!(pixel_of(0.51, 1.0, 256, 256), Some((1, 1)));
        assert_eq!(pixel_of(256.4, 256.4, 256, 256), Some((256, 256)));
        assert_eq!(pixel_of(256.6, 10.0, 256, 256), None);
    }

    #[test]
    fn sexagesimal_matches_the_known_position() {
        assert_eq!(sexagesimal(150.1057, 2.19317), "10:00:25.368 +02:11:35.41");
    }

    #[test]
    fn the_logo_decodes() {
        let i = decode_logo().unwrap();
        assert!(i.resolution()[0] > 20 && i.resolution()[1] == 40);
    }
}
