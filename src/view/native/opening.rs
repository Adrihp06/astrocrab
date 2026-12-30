//! Decode once, show the field early, then give control to the measured view.
//! No position or mark can be selected on the temporary image.
use super::{App, Options, STAGE, STRIP, STRIP_DIM, STRIP_TEXT, View, basename, initial_canvas, interactive};
use crate::detect::Frame;
use crate::view::{
    Built, Stretch, build,
    scale::{self, Stats},
};
use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const SIDE: usize = 512;
// On small images the measurements usually finish while the first frame
// is being drawn. Avoid a second upload for a preview that is barely visible.
const PREVIEW_PIXELS: usize = 2_000_000;

struct Field {
    width: usize,
    height: usize,
    image: egui::ColorImage,
}

/// A bounded display sample of the already decoded image. Use the same
/// transfer function as the full picture. Sample the centre of each cell
/// with row 1 at the bottom, including the last, possibly shorter, cell.
fn sample(frame: &Frame<'_>, how: Stretch, limits: Option<[f32; 2]>, contrast: f64) -> Field {
    let (width, height) = (frame.width, frame.height);
    let stride = width.max(height).div_ceil(SIDE);
    let (w, h) = (width.div_ceil(stride), height.div_ceil(stride));
    let stats = Stats::preview(frame.pixels, width, how);
    let mapping = stats.mapping(how, limits, contrast);
    let mut colours = Vec::with_capacity(w * h);
    let centre = |start: usize, len: usize| start + stride.min(len - start) / 2;
    for j in 0..h {
        let row = height - 1 - centre(j * stride, height);
        for i in 0..w {
            let v = frame.pixels[row * width + centre(i * stride, width)];
            colours.push(mapping.grey(v).map_or(Color32::TRANSPARENT, Color32::from_gray));
        }
    }
    Field { width, height, image: egui::ColorImage::new([w, h], colours) }
}

enum Update {
    Preview(Field),
    Ready(Result<Box<Built>, String>),
}

pub(super) struct Opening {
    options: Options,
    verbose: bool,
    start: Instant,
    updates: Receiver<Update>,
    context: Arc<OnceLock<egui::Context>>,
    error: Arc<OnceLock<String>>,
    preview: Option<(egui::TextureHandle, usize, usize)>,
    app: Option<App>,
    plan: Option<super::series::Plan>,
    check_frame: bool,
}

impl Opening {
    pub(super) fn with_plan(mut self, plan: super::series::Plan) -> Self {
        self.plan = Some(plan);
        self
    }

    pub(super) fn start(o: &Options, verbose: bool, error: Arc<OnceLock<String>>) -> Result<Self, String> {
        let start = Instant::now();
        let (send, updates) = channel();
        let context = Arc::new(OnceLock::<egui::Context>::new());
        let (input, wake) = (o.clone(), context.clone());
        std::thread::Builder::new()
            .name("view-load".into())
            .spawn(move || {
                // At most two events. If startup is fast the first UI pass
                // drains both and never uploads the smaller texture.
                let post = |event| {
                    if send.send(event).is_ok()
                        && let Some(ctx) = wake.get()
                    {
                        ctx.request_repaint();
                    }
                };
                let show = |frame: &Frame<'_>| {
                    if input.online || frame.pixels.len() >= PREVIEW_PIXELS {
                        post(Update::Preview(sample(
                            frame,
                            input.display(),
                            input.limits,
                            input.contrast.unwrap_or(scale::CONTRAST),
                        )));
                    }
                };
                post(Update::Ready(build(&input, verbose, false, Some(&show)).map(Box::new)));
            })
            .map_err(|e| format!("could not start reading {}: {e}", o.image))?;
        let check_frame = o.offline && o.window && std::env::var("ASTROCRAB_CHECK_FRAMEBUFFER").as_deref() == Ok("1");
        Ok(Self {
            options: o.clone(),
            verbose,
            start,
            updates,
            context,
            error,
            preview: None,
            app: None,
            plan: None,
            check_frame,
        })
    }

    pub(super) fn attach(&self, ctx: &egui::Context) {
        let _ = self.context.set(ctx.clone());
    }

    fn poll(&mut self, ctx: &egui::Context, window: Rect) -> Result<(), String> {
        let mut next = None;
        loop {
            match self.updates.try_recv() {
                Ok(Update::Preview(field)) => next = Some(field),
                Ok(Update::Ready(result)) => {
                    self.preview = None;
                    let mut app = interactive(&self.options, *result?, self.verbose, ctx, window);
                    if let Some(plan) = self.plan.take() {
                        app.start_session(plan)?;
                    }
                    self.app = Some(app);
                    return Ok(());
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Err("the image reader stopped before finishing".into()),
            }
        }
        if let Some(field) = next {
            let texture = ctx.load_texture("preview", field.image, egui::TextureOptions::LINEAR);
            self.preview = Some((texture, field.width, field.height));
            if self.verbose {
                eprintln!("preview texture ready in {:.1} ms", self.start.elapsed().as_secs_f64() * 1000.);
            }
        }
        Ok(())
    }

    fn pending(&self, ui: &mut egui::Ui) {
        let window = ui.available_rect_before_wrap();
        let area = initial_canvas(window);
        let painter = ui.painter_at(window);
        painter.rect_filled(window, 0.0, STAGE);
        if let Some((tex, w, h)) = &self.preview {
            let fit = View::fit(*w as f64, *h as f64, (f64::from(area.width()), f64::from(area.height())));
            let size = Vec2::new(*w as f32, *h as f32) * fit.zoom as f32;
            painter.image(
                tex.id(),
                Rect::from_center_size(area.center(), size),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let info = Rect::from_min_max(Pos2::new(area.max.x, window.min.y), window.max);
        painter.rect_filled(info, 0.0, STRIP);
        let mut pane = ui.new_child(egui::UiBuilder::new().max_rect(info.shrink(18.0)));
        pane.add(
            egui::Label::new(egui::RichText::new(basename(&self.options.image)).monospace().color(STRIP_DIM))
                .truncate(),
        );
        pane.add_space(16.0);
        let title = if self.preview.is_some() { "Preview" } else { "Reading FITS" };
        pane.label(egui::RichText::new(title).size(18.0).strong().color(STRIP_TEXT));
        if let Some((_, w, h)) = &self.preview {
            pane.label(egui::RichText::new(format!("{w} × {h} px")).monospace().color(STRIP_DIM));
            let action =
                if self.options.online { "Measuring sources and checking catalogues" } else { "Measuring sources" };
            pane.add_space(8.0);
            pane.label(egui::RichText::new(action).color(STRIP_TEXT));
        }
        pane.add_space(12.0);
        pane.label(egui::RichText::new("Esc to close").color(STRIP_DIM));
    }
}

impl eframe::App for Opening {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.app.is_none()
            && let Err(why) = self.poll(&ctx, ui.available_rect_before_wrap())
        {
            let _ = self.error.set(why);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if let Some(app) = &mut self.app {
            app.ui(ui, frame);
            if self.check_frame
                && let Some(err) = app.built.large.as_ref().and_then(|large| large.error())
            {
                let _ = self.error.set(err.to_owned());
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            if app.built.large.as_ref().is_none_or(|large| large.ready()) && std::mem::take(&mut self.check_frame) {
                // Release check for hosts without X11. Only inspect the
                // application's own framebuffer, never the desktop or a file.
                let error = self.error.clone();
                let window = ctx.clone();
                ctx.request_screenshot(move |image| {
                    let [w, h] = image.resolution();
                    let mut greys = [false; 256];
                    for y in h / 4..h * 3 / 4 {
                        for x in w / 5..w / 2 {
                            let p = image[(x, y)];
                            if p.r() == p.g() && p.g() == p.b() {
                                greys[usize::from(p.r())] = true;
                            }
                        }
                    }
                    let count = greys.into_iter().filter(|v| *v).count();
                    if w < 500 || h < 300 || count < 48 {
                        let _ = error.set(format!("incomplete image on {w} x {h} framebuffer ({count} levels)"));
                    } else {
                        eprintln!("Verified native frame {w} x {h}, {count} grey levels");
                    }
                    window.send_viewport_cmd(egui::ViewportCommand::Close);
                    window.request_repaint();
                });
            }
        } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            self.pending(ui);
            // Ordinary updates wake the GUI immediately. Also notice an
            // interrupted worker if it disappeared without sending an event.
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn preview_faces_up_and_has_no_value_where_the_file_has_none() {
        let mut pixels = [0.0, 1.0, f32::NAN, 4.0, 3.0, 2.0];
        let frame = Frame { width: 3, height: 2, pixels: &mut pixels, gain: None, saturation: None };
        let field = sample(&frame, Stretch::Auto, None, scale::CONTRAST);
        assert_eq!(field.image.resolution(), [3, 2]);
        let colours = field.image.pixels();
        assert_eq!(colours[5], Color32::TRANSPARENT);
        assert!(colours[0].r() > colours[1].r() && colours[1].r() > colours[2].r());
        assert!(colours[3].r() < colours[4].r());
        assert!(pixels[2].is_nan());
    }

    #[test]
    fn preview_memory_is_bounded_even_for_odd_sizes_and_one_pixel_strips() {
        for (width, height) in [(4097, 1), (1, 4099), (1025, 1031), (239, 521)] {
            let mut pixels = vec![3.0; width * height];
            let f = sample(
                &Frame { width, height, pixels: &mut pixels, gain: None, saturation: None },
                Stretch::Auto,
                None,
                scale::CONTRAST,
            );
            assert_eq!((f.width, f.height), (width, height));
            assert!(f.image.resolution().iter().all(|n| (1..=SIDE).contains(n)));
            assert!(f.image.pixels().iter().all(|c| c.a() == 255));
        }
    }

    #[derive(Parser)]
    struct ViewArgs {
        #[command(flatten)]
        options: Options,
    }

    #[test]
    fn the_preview_observes_the_same_pixels_before_measurements_are_complete() {
        let options = ViewArgs::parse_from(["view", "site/sky.fits", "--offline", "--threads", "1"]).options;
        let seen = std::cell::OnceCell::new();
        let show = |f: &Frame<'_>| {
            seen.set(f.pixels.iter().map(|x| x.to_bits()).collect::<Vec<_>>()).unwrap();
        };
        let measured = build(&options, false, false, Some(&show)).unwrap();
        assert_eq!(seen.into_inner().unwrap(), measured.pixels.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
        assert_eq!(measured.data["detections"], 72);
        assert_eq!(measured.sha256.unwrap(), crate::identify::sha256(&options.image).unwrap());
        assert!(measured.grid.is_some());
        assert!(measured.data["picture"]["png"].is_null());
        let page = build(&options, false, true, None).unwrap();
        assert!(page.sha256.is_none());
        assert!(page.data["picture"]["png"].is_string());
    }

    #[test]
    fn a_read_error_reaches_the_window_without_waiting_for_a_display() {
        let o = ViewArgs::parse_from(["view", "missing-view-example.fits", "--offline"]).options;
        let controller = Opening::start(&o, false, Arc::new(OnceLock::new())).unwrap();
        match controller.updates.recv_timeout(Duration::from_secs(10)) {
            Ok(Update::Ready(Err(why))) => assert!(why.contains(&o.image)),
            _ => panic!("a failed read must reach the CLI"),
        }
    }
}
