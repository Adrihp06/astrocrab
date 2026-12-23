use astrocrab::engine::{Engine, Question};
use astrocrab::geo::{Position, decimal_year, parse_angle};
use astrocrab::model::{Kind, Match, Outcome, Status, Verdict, decide};
use astrocrab::region::Region;
use astrocrab::sources::{self, Source};
use astrocrab::{check, registry};
use chrono::{DateTime, Utc};
use clap::{Args, Parser, Subcommand};
use std::process::ExitCode;
use std::sync::Arc;

/// Like `println!`, but silent if the reader closes early (`astrocrab ... | head`).
macro_rules! out {
    ($($t:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), $($t)*);
    }};
}

#[derive(Parser)]
#[command(version, about = "Is this object already catalogued? Asks the public astronomical databases")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct LookArgs {
    /// Position error (1 sigma) in arcseconds
    #[arg(long, default_value_t = 1.0)]
    error: f64,
    /// Observation date, UTC (2026-12-23T00:00:00Z). Defaults to now; asteroids depend on it
    #[arg(long)]
    date: Option<DateTime<Utc>>,
    /// Show only these kinds. Every source is still asked and the verdict does not change
    #[arg(long = "type", value_enum, value_delimiter = ',')]
    kinds: Vec<Kind>,
    /// Also ask every VizieR catalogue covering the point and every registry service (slow)
    #[arg(long)]
    all: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Look a position up in every source
    #[command(allow_negative_numbers = true)]
    Look {
        /// Right ascension: degrees (187.27) or hours (12:29:06.7)
        ra: String,
        /// Declination: degrees (-2.05) or sexagesimal (-02:03:08)
        #[arg(allow_hyphen_values = true)]
        dec: String,
        #[command(flatten)]
        args: LookArgs,
    },
    /// Look an object up by name ("SN 2023ixf", "3C 273", "51 Peg b")
    Find {
        name: String,
        #[command(flatten)]
        args: LookArgs,
    },
    /// List the objects of some kinds in an area
    #[command(allow_negative_numbers = true)]
    Region {
        ra: String,
        #[arg(allow_hyphen_values = true)]
        dec: String,
        /// 30s, 10m or 1.5d (arcseconds, arcminutes, degrees)
        #[arg(long, value_parser = parse_angle)]
        radius: f64,
        #[arg(long = "type", value_enum, value_delimiter = ',', required = true)]
        kinds: Vec<Kind>,
        #[arg(long)]
        date: Option<DateTime<Utc>>,
        /// Objects to print; the JSON output always has them all
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Check with known objects that sources are still read correctly.
    /// Exits with 3 after a temporary outage and 4 if a source is quarantined
    Check {
        source: Option<String>,
        /// Also check this many registry services, the oldest checks first
        #[arg(long, default_value_t = 0)]
        rotate: usize,
        #[arg(long)]
        json: bool,
    },
    /// List the sources and their health
    Sources {
        /// Download the worldwide registry again
        #[arg(long)]
        update: bool,
        #[arg(long)]
        json: bool,
    },
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

fn json(v: &impl serde::Serialize) -> Result<(), String> {
    out!("{}", serde_json::to_string_pretty(v).map_err(|e| e.to_string())?);
    Ok(())
}

async fn look(engine: Arc<Engine>, all: Vec<Source>, pos: Position, a: LookArgs) -> Result<(), String> {
    if !(0.01..=60.0).contains(&a.error) {
        return Err("the error must be between 0.01 and 60 arcseconds".into());
    }
    let q = Question { pos, error: a.error, date: a.date.unwrap_or_else(Utc::now) };
    let before = engine.recall_down();
    let reports = engine.clone().look(all.clone(), q).await;
    let sweep = if a.all { Some(engine.clone().sweep(&all, q, decimal_year(q.date)).await) } else { None };
    engine.save_down(&before);
    let r = decide(pos, a.error, q.date.to_rfc3339(), reports, sweep).filtered(&a.kinds);
    if a.json {
        return json(&r);
    }
    print(&r);
    Ok(())
}

async fn run() -> Result<ExitCode, String> {
    let cli = Cli::parse();
    let all = sources::load()?;
    let engine = Arc::new(Engine::new()?);
    match cli.command {
        Command::Look { ra, dec, args } => {
            look(engine, all, Position::parse(&ra, &dec)?, args).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Find { name, args } => {
            for f in all.iter().filter(|f| f.protocol.is_local()) {
                // Names can also come from the network, so a stale copy does not stop the search.
                if let Err(e) = engine.refresh(f).await {
                    eprintln!("warning: {}: {e}", f.id);
                }
            }
            let r = engine.resolve(&name).await?;
            if !args.json {
                out!("{} is at {:.6} {:+.6} ({})\n", r.name, r.pos.ra, r.pos.dec, r.by);
            }
            look(engine, all, r.pos, args).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Region { ra, dec, radius, kinds, date, limit, json: j } => {
            if radius > 7200.0 {
                return Err("the radius cannot be larger than 2 degrees".into());
            }
            if let Some(k) = kinds.iter().find(|k| matches!(k, Kind::Other | Kind::Unknown)) {
                return Err(format!("cannot list objects of type {k:?}"));
            }
            let q = Question { pos: Position::parse(&ra, &dec)?, error: 1.0, date: date.unwrap_or_else(Utc::now) };
            let before = engine.recall_down();
            let r = engine.clone().region(all, q, radius, kinds).await;
            engine.save_down(&before);
            if j {
                json(&r)?
            } else {
                print_region(&r, limit)
            }
            Ok(ExitCode::from(if r.failed.is_empty() { 0 } else { 3 }))
        }
        Command::Check { source, rotate, json: j } => {
            let v: Vec<_> = all.into_iter().filter(|f| source.as_ref().is_none_or(|x| *x == f.id)).collect();
            if v.is_empty() {
                return Err("unknown source; see `astrocrab sources`".into());
            }
            let p = check::sources(engine.clone(), v).await;
            let rotation = if rotate > 0 { Some(check::rotate(engine, rotate).await?) } else { None };
            if j {
                json(&serde_json::json!({"sources": p, "registry": rotation}))?;
            } else {
                for x in &p {
                    let q = if x.quarantined { " [quarantined]" } else { "" };
                    out!("{:<9} {:<12} {}{q}", x.result, x.source, x.detail.as_deref().unwrap_or(""));
                }
                if let Some(r) = &rotation {
                    out!(
                        "\nRegistry services: {} checked, {} ok, {} down, {} unreadable, {} with an empty example",
                        r.checked,
                        r.ok,
                        r.outage,
                        r.unreadable,
                        r.unproven
                    );
                    for b in &r.newly_broken {
                        out!("  stopped working: {b}");
                    }
                }
            }
            let code = if p.iter().any(|x| x.quarantined) {
                4
            } else if p.iter().any(|x| x.result != "ok") {
                3
            } else {
                0
            };
            Ok(ExitCode::from(code))
        }
        Command::Sources { update, json: j } => {
            if update {
                registry::refresh(&engine, true).await.map_err(|e| e.to_string())?;
            }
            print_sources(&engine, &all, j)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn print_sources(engine: &Engine, all: &[Source], j: bool) -> Result<(), String> {
    let mut registry = std::collections::BTreeMap::new();
    engine
        .with_db(|d| -> rusqlite::Result<()> {
            let mut s = d.prepare("SELECT COALESCE(result,'unchecked'),COUNT(*) FROM services GROUP BY 1")?;
            for r in s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
                let (k, n) = r?;
                registry.insert(k, n);
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    if j {
        let v: Vec<_> = all
            .iter()
            .map(|f| {
                let h = engine.health(&f.id);
                serde_json::json!({"source": f.id, "title": f.title, "country": f.country, "essential": f.essential,
                    "last_good_check": h.last_good, "quarantine": h.quarantine})
            })
            .collect();
        return json(&serde_json::json!({"sources": v, "registry": registry}));
    }
    for f in all {
        let h = engine.health(&f.id);
        let state = match (&h.quarantine, &h.last_good) {
            (Some(_), _) => "quarantined".into(),
            (_, Some(u)) => format!("ok {}", u.get(..10).unwrap_or(u)),
            _ => "unchecked".to_string(),
        };
        let e = if f.essential.is_some() { "essential" } else { "" };
        out!("{:<12} {:<9} {:<14} {:<14} {}", f.id, e, state, f.country, f.title);
    }
    let total: i64 = registry.values().sum();
    let parts: Vec<_> = registry.iter().map(|(k, n)| format!("{n} {k}")).collect();
    out!(
        "\nWith --all: every VizieR catalogue covering the point, plus {total} registry services ({})",
        parts.join(", ")
    );
    Ok(())
}

fn print_matches(title: &str, v: &[Match]) {
    if !v.is_empty() {
        out!("\n{title}");
    }
    for c in v {
        out!(
            "  {:<11} {:<30} {:<26} {:>8.2}\"{}{}",
            c.source,
            c.name,
            c.class.as_deref().unwrap_or("-"),
            c.separation_arcsec,
            if c.compatible { "" } else { "  (nearby)" },
            c.date.as_ref().map(|f| format!("  {f}")).unwrap_or_default()
        );
    }
}

fn print(r: &Outcome) {
    let title = match r.verdict {
        Verdict::Identified => "IDENTIFIED",
        Verdict::Listed => "LISTED, UNCLASSIFIED",
        Verdict::Uncertain => "UNCERTAIN",
        Verdict::NotFound => "NOT FOUND",
        Verdict::Inconclusive => "INCONCLUSIVE",
    };
    out!("{title}: {}", r.reason);
    if !r.essential_unanswered.is_empty() {
        out!("Warning: no answer from {}", r.essential_unanswered.join(", "));
    }
    if !r.filter.is_empty() && r.matches.is_empty() && r.possible_hosts.is_empty() {
        out!("Nothing of the requested type here");
    }
    print_matches("Matches", &r.matches);
    print_matches("Nearby galaxies, possible hosts", &r.possible_hosts);
    out!("\nSources");
    for f in &r.sources {
        let e = match f.status {
            Status::Match => "match",
            Status::Empty if f.coverage_known => "empty",
            Status::Empty => "empty (covered?)",
            Status::NotCovered => "not covered",
            Status::Failed => "FAILED",
            Status::Quarantined => "QUARANTINED",
        };
        out!("  {:<12} {:<17} {:>5.1} s  {}", f.source, e, f.ms as f64 / 1000.0, f.detail.as_deref().unwrap_or(""));
    }
    if let Some(s) = &r.sweep {
        out!(
            "\nFull sweep: {} asked, {} with records, {} empty, {} failed, {} s",
            s.asked,
            s.with_records,
            s.empty,
            s.failed,
            s.seconds
        );
        for m in &s.missing_parts {
            out!("  MISSING: {m}");
        }
        for m in s.records.iter().take(40) {
            let class = m.class.as_deref().unwrap_or("-");
            out!("  {:>7.2}\"  {:<28} {:<14} {}", m.separation_arcsec, m.name, class, m.source);
        }
        if s.records.len() > 40 {
            out!("  ... and {} more (use --json)", s.records.len() - 40);
        }
    }
}

fn print_region(r: &Region, limit: usize) {
    out!("{} objects within {:.1}' (asked: {})", r.objects.len(), r.radius_arcsec / 60.0, r.asked.join(", "));
    for (s, e) in &r.failed {
        out!("INCOMPLETE: {s}: {e}");
    }
    for f in r.objects.iter().take(limit) {
        out!(
            "  {:<30} {:<24} {:>10.5} {:>+10.5} {:>8.1}\"  {}{}",
            f.name,
            f.class.as_deref().unwrap_or("-"),
            f.position.ra,
            f.position.dec,
            f.separation_arcsec,
            f.sources.join(","),
            f.date.as_ref().map(|d| format!("  {d}")).unwrap_or_default()
        );
    }
    if r.objects.len() > limit {
        out!("  ... and {} more (--limit)", r.objects.len() - limit);
    }
}
