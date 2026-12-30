//! Run our installed binary, never a shell or a user-selected executable.
//! Only the UI can publish a file. Dropping this task revokes its reply
//! channel and reaps any child, even if the image changed mid-analysis.
use super::{
    egui,
    files::{Inputs, Stage},
    plan::{Plan, Tool},
};
use crate::view::{MAX_JSON, footprints};
use serde_json::Value;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU8, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Control {
    cancelled: AtomicBool,
    phase: AtomicU8,
    child: Mutex<Option<Child>>,
}

impl Control {
    fn check(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Acquire) { Err("Cancelled".into()) } else { Ok(()) }
    }

    fn stop(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(mut slot) = self.child.lock()
            && let Some(mut child) = slot.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn run(&self, plan: &Plan, stage: Option<&str>) -> Result<(Vec<u8>, String, i32), String> {
        let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        cmd.args(plan.argv(stage)?).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let lock = || self.child.lock().map_err(|_| "Worker stopped");
        let (reader, errors) = {
            let mut slot = lock()?;
            self.check()?;
            let mut child = cmd.spawn().map_err(|e| format!("Cannot run {}. {e}", plan.command))?;
            let pipes = (child.stdout.take(), child.stderr.take());
            *slot = Some(child);
            pipes
        };
        let stderr = std::thread::spawn(move || {
            let mut log = Vec::new();
            if let Some(mut pipe) = errors {
                let _ = pipe.by_ref().take(65536).read_to_end(&mut log);
                // Keep draining after the display limit. The child can still
                // finish and write a valid report when there are many warnings.
                let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            }
            crate::model::clean(String::from_utf8_lossy(&log).trim())
        });
        let mut bytes = Vec::new();
        if let Some(reader) = reader {
            reader.take(MAX_JSON + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        }
        if bytes.len() as u64 > MAX_JSON {
            self.stop();
            return Err("The report exceeds 64 MiB. Use a smaller field or raise the threshold.".into());
        }
        let status = loop {
            self.check()?;
            {
                let mut slot = lock()?;
                if let Some(exit) = slot.as_mut().ok_or("Worker stopped")?.try_wait().map_err(|e| e.to_string())? {
                    slot.take();
                    break exit;
                }
            }
            std::thread::sleep(Duration::from_millis(12));
        };
        let error = stderr.join().unwrap_or_default();
        let code = status.code().unwrap_or(-1);
        let accepted = matches!(
            (plan.command, code),
            (_, 0) | ("doctor", 2..=4) | ("compare", 2..=4) | ("deep", 2) | ("annotate", 3)
        );
        if !accepted {
            return Err(if error.is_empty() { format!("{} stopped ({status}).", plan.command) } else { error });
        }
        Ok((bytes, error, code))
    }
}

pub(super) struct ResultView {
    pub plan: Plan,
    pub inputs: Inputs,
    pub doc: Value,
    pub message: String,
    pub preview: Option<egui::ColorImage>,
    pub layer: Option<footprints::Layer>,
    pub bytes: u64,
    pub saved: Option<String>,
    stage: Option<Stage>,
}

impl ResultView {
    pub fn publish(&mut self) -> Result<(), String> {
        self.inputs.check()?;
        if let Some(stage) = self.stage.take() {
            self.saved = Some(stage.publish(&self.plan)?);
        }
        Ok(())
    }
}

fn analyse(plan: Plan, ctl: &Control, path: Option<&str>) -> Result<ResultView, String> {
    ctl.check()?;
    let inputs = Inputs::read(&plan, &|| ctl.check())?;
    ctl.check()?;
    ctl.phase.store(1, Ordering::Release);
    let (stdout, err, code) = ctl.run(&plan, path)?;
    ctl.check()?;
    ctl.phase.store(2, Ordering::Release);
    let bytes = path.map(Stage::complete).transpose()?.unwrap_or(0);
    let preview = if let Some(s) = path
        && s.ends_with(".png")
    {
        Some(super::preview::thumbnail(s, || ctl.check())?)
    } else {
        None
    };
    let mut layer = None;
    let mut message = String::new();
    let mut doc = Value::Null;
    let f = &plan.frame;
    if plan.command == "view" {
        message = err;
    } else if plan.tool == Tool::Cutout {
        if String::from_utf8_lossy(&stdout).contains("no data at the place itself") {
            message = "No data at the central pixel.".into();
        }
    } else {
        doc = serde_json::from_slice(&stdout).map_err(|e| format!("Missing {} report. {e}", plan.command))?;
        let image_matches =
            |d: &Value| d["part"] == f.part && d["plane"] == f.plane && d["sha256"] == inputs.science.hash;
        let valid = match plan.tool {
            Tool::Doctor => doc["part"] == f.part && doc["plane"] == f.plane && doc["overall"]["exit_code"] == code,
            Tool::Compare => {
                let reference = &doc["reference"]["image"];
                image_matches(&doc["science"])
                    && doc["reference"]["source"]["kind"] == "file"
                    && doc["simulated_injection"] == false
                    && doc["exit_code"] == code
                    && inputs.reference.as_ref().is_some_and(|input| reference["sha256"] == input.hash)
                    && plan.reference.as_ref().is_some_and(|(_, hdu, plane)| {
                        reference["plane"] == *plane && hdu.is_none_or(|v| reference["part"] == v)
                    })
            }
            Tool::Deep | Tool::Export => image_matches(&doc["image"]),
            Tool::Cutout => false,
        };
        if !valid || doc["schema"] != format!("astrocrab.{}", plan.command) || doc["version"] != 1 {
            return Err("The result does not match the requested inputs.".into());
        }
        if plan.tool == Tool::Deep {
            layer = Some(footprints::decode(&stdout, &inputs.science.hash, f.part, f.plane, f.size.0, f.size.1)?);
            if let Some(regions) = doc["regions"].as_array_mut() {
                for row in regions {
                    if let Some(obj) = row.as_object_mut() {
                        obj.remove("runs");
                    }
                }
            }
        }
        if plan.tool == Tool::Export {
            doc = doc["counts"].take();
            if code == 3 {
                message = "Incomplete catalogue. Check the coverage of the local table.".into();
            }
        }
    }
    ctl.check()?;
    inputs.verify(&|| ctl.check())?;
    Ok(ResultView { plan, inputs, doc, message, preview, layer, stage: None, bytes, saved: None })
}

pub(super) struct Task {
    pub plan: Plan,
    pub since: Instant,
    // Keep ownership in the window so close/cancel also cleans up when a
    // worker has not finished draining its pipes at process exit.
    stage: Option<Stage>,
    ctl: Arc<Control>,
    replies: mpsc::Receiver<Result<ResultView, String>>,
}

impl Task {
    pub fn start(ctx: &egui::Context, plan: Plan) -> Result<Self, String> {
        let stage = plan.destination.map(|(_, ext)| Stage::new(ext)).transpose()?;
        let path = stage.as_ref().map(|s| s.path.clone());
        let (send, replies) = mpsc::channel();
        let ctl = Arc::new(Control::default());
        let control = ctl.clone();
        let work = plan.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("viewer tools".into())
            .spawn(move || {
                let result = analyse(work, &control, path.as_deref());
                control.stop();
                if send.send(result).is_ok() {
                    ctx.request_repaint();
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { plan, stage, since: Instant::now(), ctl, replies })
    }
    pub fn phase(&self) -> &'static str {
        match self.ctl.phase.load(Ordering::Acquire) {
            0 => "Checking inputs",
            1 => self.plan.command,
            _ => "Verifying result",
        }
    }
    pub fn poll(&mut self) -> Option<Result<ResultView, String>> {
        match self.replies.try_recv() {
            Ok(answer) => Some(answer.map(|mut result| {
                result.stage = self.stage.take();
                result
            })),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("Tool stopped.".into())),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.ctl.stop();
    }
}
