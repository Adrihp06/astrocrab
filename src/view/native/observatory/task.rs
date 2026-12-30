//! Run only our three local commands. Closing the workspace kills and reaps
//! the child, and drops its private reply channel. Workers never write files.
use super::Reply;
use eframe::egui;
use serde_json::Value;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Control {
    cancelled: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Control {
    pub fn check(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Acquire) { Err("Cancelled".into()) } else { Ok(()) }
    }

    fn stop(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Ok(mut slot) = self.child.lock()
            && let Some(mut c) = slot.take()
        {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    pub fn run(&self, name: &str, threads: usize, options: &[String], files: &[&str]) -> Result<Value, String> {
        // Never allow an empty reference to select compare's survey branch.
        match name {
            "compare" if files.len() == 2 => (),
            "investigate" | "photometry" if !files.is_empty() => (),
            _ => return Err("Missing local inputs".into()),
        }
        let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        cmd.arg(name)
            .args(["--json", "--threads", &threads.to_string()])
            .args(options)
            .arg("--")
            .args(files)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let slot = || self.child.lock().map_err(|_| "worker lock");
        let (output, errors) = {
            let mut slot = slot()?;
            self.check()?;
            let mut child = cmd.spawn().map_err(|e| format!("Cannot start {name}. {e}"))?;
            let pipes = (child.stdout.take(), child.stderr.take());
            *slot = Some(child);
            pipes
        };
        let stderr = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(err) = errors {
                let _ = err.take(65536).read_to_end(&mut bytes);
            }
            crate::model::clean(String::from_utf8_lossy(&bytes).trim())
        });
        let mut bytes = Vec::new();
        if let Some(out) = output {
            out.take(crate::view::MAX_JSON + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        }
        let status = loop {
            self.check()?;
            {
                let mut slot = slot()?;
                let child = slot.as_mut().ok_or("Worker stopped")?;
                if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                    slot.take();
                    break status;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let error = stderr.join().unwrap_or_default();
        if bytes.len() as u64 > crate::view::MAX_JSON {
            return Err("Report exceeds 64 MiB. Use fewer exposures or a higher detection threshold.".into());
        }
        let doc = serde_json::from_slice::<Value>(&bytes).ok();
        if let Some(v) = doc
            && v["schema"] == format!("astrocrab.{name}")
            && v["version"] == 1
            && (matches!(status.code(), Some(0 | 2)) || (name == "compare" && status.code() == Some(4)))
        {
            return Ok(v);
        }
        Err(if error.is_empty() { format!("{name} returned no usable report ({status}).") } else { error })
    }
}

pub(super) struct Task {
    pub label: &'static str,
    pub since: Instant,
    control: Arc<Control>,
    receive: mpsc::Receiver<Result<Reply, String>>,
}

impl Task {
    pub fn start(
        ctx: &egui::Context,
        label: &'static str,
        work: impl FnOnce(&Control) -> Result<Reply, String> + Send + 'static,
    ) -> Result<Self, String> {
        let control = Arc::new(Control::default());
        let (send, receive) = mpsc::channel();
        let worker = control.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("observatory".to_string())
            .spawn(move || {
                let result = work(&worker);
                if send.send(result).is_ok() {
                    ctx.request_repaint();
                }
            })
            .map_err(|e| format!("Cannot start analysis. {e}"))?;
        Ok(Self { label, since: Instant::now(), control, receive })
    }

    pub fn poll(&self, ctx: &egui::Context) -> Option<Result<Reply, String>> {
        match self.receive.try_recv() {
            Ok(reply) => Some(reply),
            Err(TryRecvError::Disconnected) => Some(Err("Analysis stopped".into())),
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(250));
                None
            }
        }
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.control.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_before_spawn_disallows_work() {
        let control = Control::default();
        control.stop();
        assert_eq!(control.run("investigate", 1, &[], &["sky.fits"]).unwrap_err(), "Cancelled");
        assert!(control.child.lock().unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn cancelling_reaps_the_running_child_even_with_its_pipe_open() {
        let control = Control::default();
        let mut child = Command::new("sleep").arg("30").stdout(Stdio::piped()).spawn().unwrap();
        let mut pipe = child.stdout.take().unwrap();
        *control.child.lock().unwrap() = Some(child);
        control.stop();
        assert!(control.child.lock().unwrap().is_none());
        assert_eq!(pipe.read(&mut [0]).unwrap(), 0);
    }
}
