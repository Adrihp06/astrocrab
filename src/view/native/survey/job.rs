//! A job has a private answer channel. Replacing the job revokes that
//! channel. Commands always name this executable and receive typed arguments.
use super::flow::{Done, Request};
use crate::scratch::Scratch;
use eframe::egui;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(super) struct Job {
    cancel: Arc<AtomicBool>,
    updates: mpsc::Receiver<String>,
    result: mpsc::Receiver<Result<Done, String>>,
    pub handle: JoinHandle<()>,
    pub phase: String,
}

impl Job {
    pub fn start(request: Request, ctx: egui::Context) -> Result<Self, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (send, updates) = mpsc::channel();
        let (answer, result) = mpsc::sync_channel(1);
        let handle = std::thread::Builder::new()
            .name("astrocrab-field".into())
            .spawn(move || {
                let task = Scratch::new().and_then(|temp| {
                    let mut control = Control { cancel: flag, send, temp, ctx: &ctx, commands: vec![] };
                    request.execute(&mut control)
                });
                let _ = answer.send(task);
                ctx.request_repaint();
            })
            .map_err(|e| format!("Cannot start the analysis: {e}"))?;
        Ok(Self { cancel, updates, result, handle, phase: "Checking the image".into() })
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Result<Done, String>> {
        for phase in self.updates.try_iter() {
            self.phase = phase;
        }
        match self.result.try_recv() {
            Ok(reply) => Some(reply),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("Field worker stopped".into())),
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(150));
                None
            }
        }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}

pub(super) struct Control<'a> {
    cancel: Arc<AtomicBool>,
    send: mpsc::Sender<String>,
    temp: Scratch,
    ctx: &'a egui::Context,
    pub commands: Vec<Vec<String>>,
}

impl Control<'_> {
    pub fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Acquire) { Err("Analysis cancelled".into()) } else { Ok(()) }
    }

    pub fn progress(&self, phase: &str) -> Result<(), String> {
        self.check()?;
        let _ = self.send.send(phase.to_owned());
        self.ctx.request_repaint();
        Ok(())
    }

    pub fn run(&mut self, phase: &str, args: Vec<String>) -> Result<(), String> {
        self.progress(phase)?;
        let program = std::env::current_exe().map_err(|e| format!("Cannot locate Astrocrab: {e}"))?;
        let diagnostics = self.temp.path().join("diagnostics");
        let cancel_file = self.temp.path().join("cancel");
        let log = std::fs::File::create(&diagnostics).map_err(|e| e.to_string())?;
        let extended = args[0] == "field" && args.iter().any(|a| a == "--all");
        let mut process = Command::new(program);
        if extended {
            process.env("ASTROCRAB_VIEW_FIELD_PROGRESS", "1");
        }
        process
            .args(&args)
            .env("ASTROCRAB_SOLVE_CANCEL", &cancel_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            process.creation_flags(0x08000000);
        }
        let mut child = process.spawn().map_err(|e| format!("{}: {e}", args[0]))?;
        let blind = args[0] == "solve" && args.iter().any(|a| a == "--index-dir");
        self.commands.push(args);
        let cmd = self.commands.last().unwrap()[0].as_str();
        let mut activity = Instant::now();
        let mut progress = (Instant::now(), String::new());
        let mut cancelling = None;
        loop {
            if extended && cancelling.is_none() && progress.0.elapsed() > Duration::from_millis(450) {
                progress.0 = Instant::now();
                if let Some(line) = extended_progress(&diagnostics)
                    && line != progress.1
                {
                    activity = Instant::now();
                    let _ = self.progress(&format!("Extended field search · {line}"));
                    progress.1 = line;
                }
            }
            let expired = activity.elapsed() > Duration::from_secs(300);
            let stop = expired || self.cancel.load(Ordering::Acquire);
            if stop && cancelling.is_none() {
                // In blind mode let the solver reap its own engine before
                // stopping it. This file is private to the current job.
                cancelling = Some(Instant::now());
                let _ = std::fs::File::create_new(&cancel_file);
            }
            if let Some(t) = cancelling
                && (!blind || t.elapsed() > Duration::from_secs(2))
            {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if expired { format!("{cmd} timed out") } else { "Analysis cancelled".into() });
            }
            match child.try_wait() {
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                Ok(Some(status)) => {
                    self.check()?;
                    if expired {
                        return Err(format!("{cmd} timed out"));
                    }
                    let code = status.code().unwrap_or(-1);
                    if matches!((cmd, code), (_, 0) | ("field", 3) | ("doctor", 2..=4)) {
                        return Ok(());
                    }
                    return Err(diagnosis(&diagnostics, cmd, code));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{cmd}: {e}"));
                }
            }
        }
    }
}

fn extended_progress(path: &Path) -> Option<String> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let off = f.metadata().ok()?.len().saturating_sub(256);
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut text = String::new();
    f.take(256).read_to_string(&mut text).ok()?;
    text.lines().rev().find_map(|s| {
        let n = s.strip_prefix("extended ")?;
        let (a, b) = n.split_once('/')?;
        Some(format!("{}/{}", a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))
    })
}

fn diagnosis(file: &Path, cmd: &str, code: i32) -> String {
    let mut bytes = vec![];
    if let Ok(f) = std::fs::File::open(file) {
        let _ = f.take(65536).read_to_end(&mut bytes);
    }
    let text = String::from_utf8_lossy(&bytes);
    let why = text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or_default();
    if why.is_empty() {
        format!("{cmd} stopped with code {code}")
    } else {
        format!("{cmd} · {}", crate::model::clean(why).chars().take(500).collect::<String>())
    }
}
