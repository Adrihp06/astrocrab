//! The question to the services, with the logic of `astrocrab look`, and the answers that are replayed.
use crate::engine::{Engine, Question};
use crate::geo::{Observatory, Position};
use crate::model::{Kind, decide};
use crate::sources::{self, Protocol, Source};
use crate::trace;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::sync::Arc;

pub struct Query {
    pub pos: Position,
    pub error: f64,
    /// `None` if the image has no date: then the Solar System is not asked
    pub date: Option<DateTime<Utc>>,
    pub observatory: Observatory,
    pub kinds: Vec<Kind>,
}

/// The services to ask. Without a date, the Solar System ones are left out, because their answer is about one night.
pub fn services(all: Vec<Source>, dated: bool) -> Vec<Source> {
    all.into_iter().filter(|s| dated || !matches!(s.protocol, Protocol::Skybot | Protocol::Jpl)).collect()
}

/// Asks every service with a runtime of its own. The flag says whether some could not answer.
pub fn ask(q: &Query, verbose: bool) -> Result<(Value, bool), String> {
    search(q, verbose, false)
}

pub(super) fn search(q: &Query, verbose: bool, extended: bool) -> Result<(Value, bool), String> {
    if verbose {
        trace::tell_live();
    }
    let all = services(sources::load()?, q.date.is_some());
    let engine = Arc::new(Engine::new(false)?);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let value = runtime.block_on(search_with(engine, all, q, extended));
    let unanswered =
        value["complete"] != true || value["essential_unanswered"].as_array().is_some_and(|a| !a.is_empty());
    let incomplete = extended
        && (value["sweep"]["failed"].as_u64().unwrap_or(0) > 0
            || value["sweep"]["missing_parts"].as_array().is_some_and(|v| !v.is_empty()));
    Ok((value, unanswered || incomplete))
}

/// The same with services and engine given: for tests that ask nobody on the network.
pub async fn ask_with(engine: Arc<Engine>, all: Vec<Source>, q: &Query) -> Value {
    search_with(engine, all, q, false).await
}

async fn search_with(engine: Arc<Engine>, all: Vec<Source>, q: &Query, extended: bool) -> Value {
    let date = q.date.unwrap_or_else(Utc::now);
    let question = Question { pos: q.pos, error: q.error, date, observatory: q.observatory };
    engine.recall_down();
    let work = engine.clone().look(all.clone(), vec![question], None, |_| {});
    let extra = async {
        if extended { Some(engine.clone().sweep(&all, question, crate::geo::decimal_year(date)).await) } else { None }
    };
    let (reports, sweep) = tokio::join!(work, extra);
    engine.save_down();
    let outcome = decide(q.pos, q.error, date.to_rfc3339(), reports.into_iter().next().unwrap_or_default(), sweep)
        .filtered(&q.kinds);
    serde_json::to_value(&outcome).unwrap_or(Value::Null)
}

/// An answer that `look --json` wrote before. It has to be of the same place, and says so if not.
pub fn replay(file: &std::path::Path, at: Position) -> Result<(Value, String), String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let whole: Result<Value, _> = serde_json::from_str(&text);
    let value = match whole {
        Ok(v) => v,
        // With `--partial`, one line for each state, the last one being the final one.
        Err(_) => text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .and_then(|l| serde_json::from_str(l).ok())
            .ok_or_else(|| format!("{}: not the JSON that `astrocrab look --json` writes", file.display()))?,
    };
    for key in ["schema_version", "position", "verdict", "sources", "matches"] {
        if value.get(key).is_none() {
            return Err(format!(
                "{}: not the JSON that `astrocrab look --json` writes ({key} is missing)",
                file.display()
            ));
        }
    }
    if value["schema_version"] != crate::model::SCHEMA_VERSION {
        return Err(format!(
            "{}: schema version {} is not the one this program reads",
            file.display(),
            value["schema_version"]
        ));
    }
    crate::sweep::validate_saved(&value)?;
    let there = Position {
        ra: value["position"]["ra"].as_f64().unwrap_or(f64::NAN),
        dec: value["position"]["dec"].as_f64().unwrap_or(f64::NAN),
    };
    let off = at.separation(&there);
    if !off.is_finite() {
        return Err(format!("{}: the position in it is not valid", file.display()));
    }
    let mut note = format!("replayed from {}", crate::model::clean(&file.display().to_string()));
    if off > 2.0 {
        note.push_str(&format!("; WARNING: it was asked {off:.1}\" away from this position"));
    }
    Ok((value, note))
}
