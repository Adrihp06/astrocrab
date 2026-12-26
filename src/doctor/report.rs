//! What a check says, and how the checks are put together in a report. Method and limits: docs/doctor.md.
use serde::Serialize;
use serde_json::{Value, json};

/// "1 star", "2 stars": a count with its noun in the right number.
pub fn n(count: usize, one: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{count} {one}s") }
}

/// The result of one check. The order is the order of severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Measured, and nothing wrong was found
    Ok,
    /// The data needed to decide are not there: nothing is said, in either direction
    NotEvaluable,
    /// Measured, and something is degraded or could not be confirmed
    Warning,
    /// Measured, and something is wrong
    Fail,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::NotEvaluable => "not evaluable",
            Status::Warning => "warning",
            Status::Fail => "FAIL",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub id: &'static str,
    pub title: &'static str,
    pub status: Status,
    pub summary: String,
    /// Numbers and values as measured or read, with their units in the key names
    pub measurements: Value,
    /// Short statements of what was seen, each one traceable to the measurements
    pub evidence: Vec<String>,
    /// What to do about it. Each one is tied to a finding of this check and written as a condition, never as a fact
    pub remedies: Vec<String>,
    /// What this check cannot tell
    pub limits: Vec<String>,
}

impl Check {
    pub fn new(id: &'static str, title: &'static str) -> Self {
        Self {
            id,
            title,
            status: Status::Ok,
            summary: String::new(),
            measurements: json!({}),
            evidence: vec![],
            remedies: vec![],
            limits: vec![],
        }
    }

    pub fn say(mut self, status: Status, summary: impl Into<String>) -> Self {
        self.status = status;
        self.summary = summary.into();
        self
    }

    pub fn measured(mut self, v: Value) -> Self {
        self.measurements = v;
        self
    }

    pub fn saw(&mut self, s: impl Into<String>) {
        self.evidence.push(s.into());
    }

    pub fn fix(&mut self, s: impl Into<String>) {
        self.remedies.push(s.into());
    }

    pub fn limit(&mut self, s: impl Into<String>) {
        self.limits.push(s.into());
    }

    /// A check that could not run, and why.
    pub fn cannot(id: &'static str, title: &'static str, why: impl Into<String>) -> Self {
        Self::new(id, title).say(Status::NotEvaluable, why)
    }
}

/// Overall verdict and exit code: failures 4, warnings 2, nothing wrong but something not evaluable 3, all ok 0.
pub fn overall(checks: &[Check]) -> (&'static str, u8) {
    let worst = checks.iter().map(|c| c.status).max().unwrap_or(Status::Ok);
    match worst {
        Status::Fail => ("failures", 4),
        Status::Warning => ("warnings", 2),
        Status::NotEvaluable => ("incomplete", 3),
        Status::Ok => ("healthy", 0),
    }
}

pub fn counts(checks: &[Check]) -> Value {
    let n = |s: Status| checks.iter().filter(|c| c.status == s).count();
    json!({"ok": n(Status::Ok), "warning": n(Status::Warning), "fail": n(Status::Fail), "not_evaluable": n(Status::NotEvaluable)})
}

/// The text a person reads in the terminal.
pub fn text(file: &str, part: Option<usize>, reference: &str, checks: &[Check]) -> String {
    let mut out = format!("astrocrab doctor {file}");
    if let Some(p) = part {
        out += &format!(" (part {p})");
    }
    out += &format!("\nReference catalogue: {reference}\n\n");
    for c in checks {
        out += &format!("[{:^13}] {:<11} {}\n", c.status.word(), c.id, c.summary);
        for e in &c.evidence {
            out += &format!("                 - {e}\n");
        }
        if c.status != Status::Ok {
            for r in &c.remedies {
                out += &format!("                 remedy: {r}\n");
            }
        }
        if c.status != Status::Ok || c.id == "astrometry" {
            for l in &c.limits {
                out += &format!("                 limit: {l}\n");
            }
        }
    }
    let (verdict, code) = overall(checks);
    let n = |s: Status| checks.iter().filter(|c| c.status == s).count();
    out += &format!(
        "\nResult: {verdict} ({} ok, {} warning, {} fail, {} not evaluable). Exit code {code}.\n",
        n(Status::Ok),
        n(Status::Warning),
        n(Status::Fail),
        n(Status::NotEvaluable)
    );
    out
}
