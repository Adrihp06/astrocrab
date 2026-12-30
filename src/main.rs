use astrocrab::engine::{Engine, Question, fields};
use astrocrab::ephemeris::Thresholds;
use astrocrab::fits;
use astrocrab::geo::{Observatory, Position, decimal_year, parse_angle};
use astrocrab::model::{Error, Kind, Match, Outcome, Status, Verdict, decide};
use astrocrab::region::Region;
use astrocrab::sources::{self, Source};
use astrocrab::table::{self, Given, List};
use astrocrab::trace::{self, Attempt, Failure};
use astrocrab::unknown::{self, Writer};
use astrocrab::{
    annotate, archive, bulk, check, compare, cutout, detect, doctor, identify, imaging, local, moving, past, registry,
    report, samp, store, transits, view,
};
use chrono::{DateTime, Utc};
use clap::{Args, Parser, Subcommand};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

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
    /// Tell every request on the standard error as it ends: server, result, size and time
    #[arg(short, long, global = true)]
    verbose: bool,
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
    /// IAU code of the observatory (950, Z84...). Without it, asteroids are placed as seen from the centre
    /// of the Earth, which can be many arcseconds off for the closest ones
    #[arg(long, default_value = "500")]
    observatory: Observatory,
    /// Show only these kinds. Every source is still asked and the verdict does not change
    #[arg(long = "type", value_enum, value_delimiter = ',')]
    kinds: Vec<Kind>,
    /// Also ask every VizieR catalogue covering the point and every registry service (slow)
    #[arg(long)]
    all: bool,
    /// Show what there is after this many seconds and go on; 0 waits for everything. With `--json`, each result
    /// is one line, and the last one has `"complete": true` [default: 10, and 0 with --json]
    #[arg(long, value_name = "SECONDS")]
    partial: Option<u64>,
    #[arg(long)]
    json: bool,
    /// Write a report of the answer (.html, .md or .json, by the name; it can be repeated). It does not change the
    /// output. See docs/identify.md
    #[arg(long, value_name = "PATH")]
    report: Vec<std::path::PathBuf>,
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
    /// Look many positions up. Reads lines `RA,DEC[,NAME[,ERROR[,DATE[,OBSERVATORY]]]]`, or a table of SExtractor,
    /// Gnuastro or any program that names its columns, and writes one JSON object per line, in the order they finish,
    /// each with its `name`. Positions close together with the same date share their requests
    Batch {
        /// File with the positions, or `-` for the standard input. Tables: FITS, text, CSV or TSV (docs/tables.md)
        file: String,
        /// Which columns to use, if their names do not say it: ra=ALPHA,dec=DELTA,error=SIGMA:deg,id=N
        #[arg(long, value_name = "ROLE=COLUMN,...", default_value = "", hide_default_value = true, value_parser = given)]
        columns: Given,
        /// FITS image the positions belong to: lines are then `X,Y[,NAME[,ERROR]]`, in pixels, the first one being
        /// 1,1. The date also comes from the image
        #[arg(long)]
        image: Option<String>,
        /// Date of the lines without one, UTC. Defaults to that of the image, or now
        #[arg(long)]
        date: Option<DateTime<Utc>>,
        /// IAU code of the observatory, for the lines without one
        #[arg(long, default_value = "500")]
        observatory: Observatory,
        /// Also write what there is after this many seconds, with `"complete": false`
        #[arg(long, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(1..))]
        partial: Option<u64>,
        /// Fields at a time. Each server still gets only a few requests at once
        #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u8).range(1..=8))]
        jobs: u8,
    },
    /// Say which detections of an image nobody explains. Reads the table that a program wrote after finding them, asks
    /// the archives by whole fields, and only what is left one by one. See docs/unknown.md
    Unknown {
        /// Table of SExtractor, Gnuastro or any program that names its columns, or `-` for the standard input
        file: String,
        /// The FITS image they come from: it gives the date, and the sky position of the pixels
        #[arg(long)]
        image: Option<String>,
        /// When the image was taken, UTC, if it does not say so itself. Asteroids depend on it
        #[arg(long)]
        date: Option<DateTime<Utc>>,
        /// IAU code of the observatory, or of the nearest one: from another place, asteroids are many arcseconds off and
        /// look unknown. 500 is the centre of the Earth
        #[arg(long)]
        observatory: Observatory,
        /// Which columns to use, if their names do not say it: ra=ALPHA,dec=DELTA,error=SIGMA:deg,id=N
        #[arg(long, value_name = "ROLE=COLUMN,...", default_value = "", hide_default_value = true, value_parser = given)]
        columns: Given,
        /// Most detections to ask about. With more, it stops before asking anything
        #[arg(long, default_value_t = 5000)]
        limit: usize,
        /// One JSON object per line: a header, each detection as soon as it is settled, and the summary
        #[arg(long)]
        json: bool,
    },
    /// Say where a FITS image looks at, and when. It reads the header, not the pixels
    Image {
        file: String,
        #[arg(long)]
        json: bool,
    },
    /// Find the sources of a FITS image and measure them: place, flux, size, shape and what may be wrong with each one.
    /// No network. Writes a table (CSV) that `batch` can read. Made for stars and small galaxies. See docs/detect.md
    Detect(detect::Options),
    /// Show a place of a FITS image next to the same place in a public survey, with the same scale and north up, in one
    /// PNG picture. Exits with 3 if the surveys could not be asked. See docs/cutout.md
    #[command(allow_negative_numbers = true)]
    Cutout(cutout::Options),
    /// Say what is at one pixel of a FITS image: measure the source there and ask the services about it, with a report.
    /// Exits with 3 if some services could not answer. See docs/identify.md
    #[command(allow_negative_numbers = true)]
    Identify(identify::Options),
    /// Mark an image: what is detected in it, what only a catalogue lists there, and what cannot be told apart.
    /// PNG, SVG, CSV for Siril and regions for DS9. Exits with 3 if some catalogue did not answer. See docs/annotate.md
    #[command(allow_negative_numbers = true)]
    Annotate(annotate::Options),
    /// Measure the field and list each catalogue record near each detection. Offline unless --online.
    /// See docs/field.md. Status 3 means the report has gaps
    Field(astrocrab::field::Options),
    /// Look at a FITS image: pick a source or click a pixel, and see its place in the sky, what is measured there and what saved
    /// catalogues list near it. This build has no window: it writes one local HTML page and opens it in your browser (it is
    /// only written on a server or in CI). Nothing is asked when it is made unless you give --online. See docs/view.md
    #[cfg_attr(
        feature = "desktop",
        command(
            about = "Look at a FITS image in a native window, or as an HTML page: zoom, pan, click a source or a pixel and press Query (Q) to ask the catalogues",
            long_about = "Look at a FITS image in a native window (this build) or as a local HTML page.\n\nWindow: wheel zoom, drag pan, click a source or any pixel for its measures and sky position, then press Query (Q) to ask about that selection. Field (G) fits a sky solution from local stars, a reference image or indexes and cross-matches the whole field. Tools (A) runs image commands. Requests require an explicit action or --online. Use --offline to block them.\n\nOpen a local folder and press O for Observatory to scan exposures, inspect light curves and motion, and record decisions. Planes from 32 million pixels use region reads automatically and need a screen. Select --tiles to force region reads or --full for full analysis.\n\nUse --window to require a display. Use --html, -o or --no-open to export the full HTML page. Without a display or in CI only smaller planes fall back to HTML automatically. See docs/view-native.md"
        )
    )]
    #[command(allow_negative_numbers = true)]
    View(view::Options),
    /// Solve or replace the WCS of one FITS plane from a local star catalogue, reference image or index. See docs/solve.md
    Solve(astrocrab::solve::Options),
    /// Review host geometry, catalogue depth and optional spectroscopic evidence offline
    Host(astrocrab::host::evidence::Options),
    /// Calibrate one detector image with master files before measuring it
    Calibrate(imaging::stack::calibration::Single),
    /// Align FITS exposures on the first frame and combine them. The second HDU records support per pixel
    Stack(imaging::stack::Options),
    /// Make a separate display FITS with noise-limited sharpening or Richardson-Lucy deconvolution
    Restore(imaging::restore::Options),
    /// Check an image before trusting it: the FITS file, date, scale, WCS, stars, saturation and empty zones, and whether the
    /// WCS puts the stars where a reference catalogue does. Nothing is written and, without --online, nothing is asked.
    /// Exits with 0 if every check is ok, 2 for warnings, 3 if nothing is wrong but a check could not be evaluated, 4 for
    /// failures. See docs/doctor.md
    #[command(allow_negative_numbers = true)]
    Doctor(doctor::Options),
    /// Find what moves between exposures of the same sky, with dates: tracks with rate and direction, sensor defects told from
    /// motion, a comparison with ephemerides (minor bodies, satellites) and optionally with SkyBoT and JPL, a CSV of pending
    /// candidates and a check animation. Works without any catalogue or network. Exits with 0, 2 if something could not be
    /// used or completed, 4 if fewer than 3 exposures have a date. See docs/moving.md
    #[command(allow_negative_numbers = true)]
    Moving(moving::Options),
    /// Investigate detections across dated FITS exposures. Separate repeated positions, motion,
    /// sensor defects and catalogue coverage. Local files only. See docs/investigate.md
    #[command(allow_negative_numbers = true)]
    Investigate(astrocrab::investigate::Options),
    /// Measure forced aperture flux at one sky position through time, optionally relative to
    /// comparison stars. Works offline. See docs/photometry.md
    #[command(allow_negative_numbers = true)]
    Photometry(astrocrab::photometry::Options),
    /// Look for diffuse light at multiple scales in a FITS image. Inspect both positive and
    /// negative regions. Runs locally. See docs/deep.md
    #[command(allow_negative_numbers = true)]
    Deep(astrocrab::deep::Options),
    /// Subtract a reference from an image of the same sky and say what is left: a FITS file or a public survey (--survey) as
    /// the reference, aligned by the WCS and the stars, matched in flux, background and PSF, with the significance of every
    /// positive and negative residual calibrated against its own noise, checks on bands and references, a negative control,
    /// optional catalogue associations, injections to measure what is found, a difference image and cutouts. A residual is a
    /// measurement, never a discovery. Exits with 0, 2 if the comparison is degraded, 3 if a survey or service could not be
    /// asked, 4 if the pair was rejected. See docs/compare.md
    #[command(allow_negative_numbers = true)]
    Compare(compare::Options),
    /// Send a table, an image or a position to the programs connected to a SAMP hub on this computer (TOPCAT, Aladin, DS9...).
    /// Needs a hub that is already running, and sends the address of a local file, not the data. Exits with 3 if there is
    /// no hub or no application listens, 2 if one refused. See docs/interchange.md
    #[command(allow_negative_numbers = true)]
    Samp(samp::Options),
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
        /// IAU code of the observatory
        #[arg(long, default_value = "500")]
        observatory: Observatory,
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
    /// Say how each source has been doing, what failed and why. With a source, its latest failures one by one.
    /// It is kept on this computer only, for 90 days, and without the positions
    Log {
        source: Option<String>,
        /// How far back to look
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u16).range(1..=90))]
        days: u16,
        /// Failures to show
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Work with the copies kept on this computer: TNS and the confirmed exoplanets, and no other catalogue
    #[command(subcommand)]
    Local(Local),
    /// List the sources and their health
    Sources {
        /// Download the worldwide registry again
        #[arg(long)]
        update: bool,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum Local {
    /// Compare many positions with the copies, without any network and without writing anything. Reads one JSON
    /// object per line, `{"id": "a", "ra": 210.91, "dec": 54.31}`, with optional `error_arcsec` and `radius_arcsec`,
    /// and writes a header and one JSON object per line, in the same order. See docs/local-match.md
    Match {
        /// The least that a copy must reach to say `absent`: tns=2026-12-24T11:00:00Z. Can be repeated
        #[arg(long, value_name = "SOURCE=UTC", value_parser = bulk::parse_need)]
        need: Vec<(&'static str, DateTime<Utc>)>,
        /// Ask what TNS had received by this time instead: 2026-12-21T00:00:00Z, or `each` if every line brings its
        /// own `known_at`. The answer goes in `known_at`, apart from the usual one. See docs/known-at.md
        #[arg(long, value_name = "UTC|each", value_parser = bulk::parse_known_at)]
        known_at: Option<bulk::KnownAt>,
    },
    /// Add an old daily file of TNS (.csv.zip or .csv) to the history that --known-at uses, without any network
    LoadTns { file: std::path::PathBuf },
    /// Say what the copies list for many TESS stars (TIC), and compare a period and an epoch with it, without any
    /// network and without writing anything. Reads one JSON object per line, `{"id": "a", "tic": 307210830,
    /// "period_days": 3.69, "epoch": 1356.2, "epoch_system": "BTJD"}`. It is evidence, not a verdict. See
    /// docs/local-transits.md
    Transits {
        /// The least that a copy must reach to say `absent`: toi=2026-12-24T11:00:00Z. Can be repeated
        #[arg(long, value_name = "SOURCE=UTC", value_parser = transits::parse_need)]
        need: Vec<(&'static str, DateTime<Utc>)>,
        #[command(flatten)]
        limits: Limits,
    },
    /// Download what is new. Sends no position. Exits with 3 if a copy could not be updated
    Update,
}

/// Where `local transits` draws its lines. The header repeats them.
#[derive(Args)]
struct Limits {
    /// Largest relative difference between periods that agree
    #[arg(long, value_parser = positive, default_value_t = Thresholds::default().period_tolerance)]
    period_tolerance: f64,
    /// Largest difference between epochs that agree, in days
    #[arg(long, value_parser = positive, default_value_t = Thresholds::default().epoch_tolerance_days)]
    epoch_tolerance_days: f64,
    /// The same in parts of the period. The smaller of both counts
    #[arg(long, value_parser = positive, default_value_t = Thresholds::default().epoch_tolerance_phase)]
    epoch_tolerance_phase: f64,
    /// A difference within these sigmas is not called one
    #[arg(long, value_parser = positive, default_value_t = Thresholds::default().sigmas)]
    sigmas: f64,
    /// Error of the periods that have none, relative
    #[arg(long, value_parser = positive, default_value_t = Thresholds::default().assumed_period_error)]
    assumed_period_error: f64,
    /// Error of the epochs that have none, in days
    #[arg(long, value_parser = positive, default_value_t = Thresholds::default().assumed_epoch_error_days)]
    assumed_epoch_error_days: f64,
}

fn given(s: &str) -> Result<Given, String> {
    if s.is_empty() { Ok(Given::default()) } else { s.parse() }
}

fn positive(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|x: &f64| x.is_finite() && *x > 0.0).ok_or("expected a number over 0".into())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let r = match cli.command {
        // Before the engine and the async runtime: these must not even be able to use the network.
        Command::Local(Local::Match { need, known_at }) => local_match(&need, known_at),
        Command::Local(Local::Transits { need, limits }) => local_transits(&need, limits),
        Command::Local(Local::LoadTns { file }) => load_tns(&file),
        Command::Detect(options) => detect::run(&options, cli.verbose).map(|()| ExitCode::SUCCESS),
        // Cutout starts its own runtime only when a survey is requested.
        Command::Cutout(options) => cutout::run(&options, cli.verbose),
        // Same: it asks the services with a runtime of its own, or none at all with --offline.
        Command::Identify(options) => identify::run(&options, cli.verbose),
        Command::Annotate(options) => annotate::run(&options, cli.verbose),
        Command::Field(options) => astrocrab::field::run(&options, cli.verbose),
        Command::View(options) => view::run(&options, cli.verbose),
        Command::Solve(options) => astrocrab::solve::run(&options),
        Command::Host(options) => astrocrab::host::evidence::run(&options),
        Command::Calibrate(options) => imaging::stack::calibration::run(&options),
        Command::Stack(options) => imaging::stack::run(&options, cli.verbose),
        Command::Restore(options) => imaging::restore::run(&options, cli.verbose),
        Command::Doctor(options) => doctor::run(&options, cli.verbose),
        Command::Deep(options) => astrocrab::deep::run(&options, cli.verbose),
        Command::Photometry(options) => astrocrab::photometry::run(&options, cli.verbose),
        Command::Investigate(options) => astrocrab::investigate::run(&options, cli.verbose),
        Command::Moving(options) => moving::run(&options, cli.verbose),
        Command::Compare(options) => compare::run(&options, cli.verbose),
        Command::Samp(options) => samp::run(&options, cli.verbose),
        command => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())
            .and_then(|t| t.block_on(run(command, cli.verbose))),
    };
    match r {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

fn local_match(need: &[(&'static str, DateTime<Utc>)], known_at: Option<bulk::KnownAt>) -> Result<ExitCode, String> {
    let (input, output) = (std::io::stdin().lock(), std::io::stdout().lock());
    if let Some(known_at) = known_at {
        let (copies, past) = bulk::read_with_past(&bulk::base()?)?;
        bulk::run_known_at(&copies, Some((&past, known_at)), need, Utc::now(), input, output)?;
    } else {
        bulk::run(&bulk::read(&bulk::base()?)?, need, Utc::now(), input, output)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn load_tns(file: &std::path::Path) -> Result<ExitCode, String> {
    let mut db = store::open()?;
    let (until, rows, gone) = past::load(&mut db, file, local::MIN_TNS).map_err(|e| e.to_string())?;
    out!("tns history: added the file that ends on {until}: {rows} objects");
    if gone > 0 {
        out!("{gone} objects that TNS had before are not in it: noted as withdrawn by then");
    }
    Ok(ExitCode::SUCCESS)
}

fn local_transits(need: &[(&'static str, DateTime<Utc>)], l: Limits) -> Result<ExitCode, String> {
    let thresholds = Thresholds {
        period_tolerance: l.period_tolerance,
        epoch_tolerance_days: l.epoch_tolerance_days,
        epoch_tolerance_phase: l.epoch_tolerance_phase,
        sigmas: l.sigmas,
        assumed_period_error: l.assumed_period_error,
        assumed_epoch_error_days: l.assumed_epoch_error_days,
    };
    let copies = transits::read(&bulk::base()?)?;
    transits::run(&copies, need, &thresholds, Utc::now(), std::io::stdin().lock(), std::io::stdout().lock())?;
    Ok(ExitCode::SUCCESS)
}

async fn local_update(engine: &Engine, all: &[Source]) -> ExitCode {
    let mut code = 0;
    let mut tell = |id: &str, r: Result<(), Error>| {
        // `refresh` forgives a failure while the copy is recent.
        let failed = engine.with_db(|d| store::meta(d, &format!("{id}_failure"))).is_some_and(|x| !x.is_empty());
        if r.is_err() || failed {
            code = 3;
        }
        match (engine.with_db(|d| local::describe(d, id)), r) {
            (Some(text), _) => out!("{:<11} {text}", id),
            (None, Err(e)) => out!("{:<11} no copy: {e}", id),
            (None, Ok(())) => out!("{:<11} no copy", id),
        }
    };
    for f in all.iter().filter(|f| f.protocol.is_local()) {
        tell(&f.id, engine.refresh(f).await);
        if f.id == "tns" {
            out!("{:<11} {}", "tns history", engine.with_db(past::describe));
        }
    }
    for table in [&archive::PLANETS, &archive::TOI] {
        tell(table.id, archive::refresh(engine, table).await);
    }
    ExitCode::from(code)
}

fn json(v: &impl serde::Serialize) -> Result<(), String> {
    out!("{}", serde_json::to_string_pretty(v).map_err(|e| e.to_string())?);
    Ok(())
}

fn write_reports(r: &Outcome, a: &LookArgs, pos: Position) -> Result<(), String> {
    if a.report.is_empty() {
        return Ok(());
    }
    let value = serde_json::to_value(r).map_err(|e| e.to_string())?;
    let ctx = report::Context {
        sky: report::Sky::Asked,
        why: None,
        solar_system_asked: true,
        query: Some(pos),
        clicked: None,
        measured: None,
    };
    let doc = report::document("look", vec![], Some(value), &ctx);
    report::write(&doc, &a.report)?;
    for p in &a.report {
        eprintln!("report written: {}", p.display());
    }
    Ok(())
}

async fn look(engine: Arc<Engine>, all: Vec<Source>, pos: Position, a: LookArgs) -> Result<(), String> {
    check_error(a.error)?;
    report::check_paths(&a.report)?;
    let q = Question { pos, error: a.error, date: a.date.unwrap_or_else(Utc::now), observatory: a.observatory };
    engine.recall_down();
    let sweep = async { if a.all { Some(engine.clone().sweep(&all, q, decimal_year(q.date)).await) } else { None } };
    let partial = a.partial.unwrap_or(if a.json { 0 } else { 10 });
    let outcome = |mut v: Vec<Vec<_>>, sweep| {
        decide(pos, a.error, q.date.to_rfc3339(), v.pop().unwrap_or_default(), sweep).filtered(&a.kinds)
    };
    let mut shown = false;
    let tell = |v| {
        let r = outcome(v, None);
        if a.json {
            out!("{}", serde_json::to_string(&r).unwrap_or_default());
        } else if !shown {
            print(&r);
            out!("\nStill asking: {}. The full answer comes next.\n", r.pending.join(", "));
        } else if !r.complete {
            eprintln!("still asking: {}", r.pending.join(", "));
        }
        shown = true;
    };
    let look = engine.clone().look(all.clone(), vec![q], (partial > 0).then(|| Duration::from_secs(partial)), tell);
    let (reports, sweep) = tokio::join!(look, sweep);
    engine.save_down();
    let r = outcome(reports, sweep);
    write_reports(&r, &a, pos)?;
    if a.json && partial > 0 {
        out!("{}", serde_json::to_string(&r).map_err(|e| e.to_string())?);
        return Ok(());
    }
    if a.json {
        return json(&r);
    }
    print(&r);
    Ok(())
}

/// What the lines of a batch leave out.
struct Defaults {
    image: Option<fits::Image>,
    date: DateTime<Utc>,
    observatory: Observatory,
}

fn read_line(line: &str, d: &Defaults) -> Result<(String, Question), String> {
    let c: Vec<&str> = line.split(',').map(str::trim).collect();
    let [ra, dec, rest @ ..] = c.as_slice() else { return Err("expected two coordinates".into()) };
    let given = |i: usize| rest.get(i).copied().filter(|x| !x.is_empty());
    let error = given(1).map_or(Ok(1.0), str::parse).map_err(|_| "the error is not a number")?;
    check_error(error)?;
    let date = given(2).map_or(Ok(d.date), str::parse).map_err(|_| "invalid date")?;
    let observatory = given(3).map_or(Ok(d.observatory), str::parse)?;
    if rest.len() > 4 {
        return Err("too many values".into());
    }
    let name = given(0).map_or_else(|| format!("{ra} {dec}"), str::to_string);
    let pos = match &d.image {
        Some(i) => {
            let pixel = |s: &str| s.parse::<f64>().map_err(|_| format!("not a pixel: {s:?}"));
            i.at(pixel(ra)?, pixel(dec)?)?
        }
        None => Position::parse(ra, dec)?,
    };
    Ok((name, Question { pos, error, date, observatory }))
}

enum Input {
    Table(List),
    /// `RA,DEC,NAME...`, without a header
    Lines(String),
}

/// Reads a file or the standard input, and says which columns were taken.
fn detections(file: &str, columns: &Given, image: Option<&fits::Image>) -> Result<Input, String> {
    let mut piped = vec![];
    if file == "-" {
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut piped).map_err(|e| format!("{file}: {e}"))?;
    }
    let bytes = (file == "-").then_some(piped.as_slice());
    let table = table::read(file, bytes, columns, image).map_err(|e| format!("{file}: {e}"))?;
    let Some(t) = table else {
        let text = if file == "-" {
            String::from_utf8(piped).map_err(|e| e.to_string())
        } else {
            std::fs::read_to_string(file).map_err(|e| e.to_string())
        };
        return Ok(Input::Lines(text.map_err(|e| format!("{file}: {e}"))?));
    };
    for l in &t.told {
        eprintln!("{file}: {l}");
    }
    if let Some(u) = t.unusable.first() {
        eprintln!("{file}: {} rows are not asked. The first one, row {}: {}", t.unusable.len(), u.row, u.reason);
    }
    Ok(Input::Table(t))
}

async fn unknown(
    engine: Arc<Engine>,
    all: Vec<Source>,
    t: List,
    date: DateTime<Utc>,
    observatory: Observatory,
    limit: usize,
    json: bool,
) -> Result<(), String> {
    let qs: Vec<Question> =
        t.detections.iter().map(|d| Question { pos: d.pos, error: d.error, date, observatory }).collect();
    let (least, most) = unknown::expected(&all, &qs);
    let each = (most - least).div_ceil(qs.len().max(1));
    if qs.len() > limit {
        return Err(format!(
            "{} detections are over the limit of {limit}. It would take about {least} requests for the whole image, and \
             up to {each} more for each one that stays unexplained. Nothing was asked. Keep the best ones, for instance \
             those with more signal, or go on with --limit {}",
            qs.len(),
            qs.len()
        ));
    }
    eprintln!(
        "asking about {} detections: about {least} requests for the whole image, and up to {each} more for each one that \
         stays unexplained",
        qs.len()
    );
    engine.recall_down();
    let mut w = Writer { out: std::io::stdout(), json };
    w.header(qs.len(), &t.unusable, date, observatory, (least, most))?;
    let (total, mut done) = (qs.len(), 0);
    let r = unknown::run(&engine, &all, t.detections, date, observatory, |s| {
        done += 1;
        if done % 100 == 0 && done < total {
            eprintln!("{done} of {total} settled");
        }
        w.settled(s)
    })
    .await;
    engine.save_down();
    w.summary(&r?, &t.unusable, unknown::sent(&engine))
}

async fn batch(
    engine: Arc<Engine>,
    all: Vec<Source>,
    file: &str,
    columns: &Given,
    defaults: Defaults,
    partial: Option<Duration>,
    jobs: usize,
) -> Result<(), String> {
    let mut list = vec![];
    // Everything is read before asking anything: a mistake must not show up halfway.
    match detections(file, columns, defaults.image.as_ref())? {
        Input::Table(t) => {
            for u in &t.unusable {
                let v = serde_json::json!({"name": u.name, "row": u.row, "error": u.reason});
                out!("{v}");
            }
            for (d, (date, place)) in t.detections.into_iter().zip(t.when) {
                let (date, observatory) = (date.unwrap_or(defaults.date), place.unwrap_or(defaults.observatory));
                list.push(((d.name, Some(d.row)), Question { pos: d.pos, error: d.error, date, observatory }));
            }
        }
        Input::Lines(text) => {
            for (n, l) in text.lines().enumerate() {
                if !l.trim().is_empty() && !l.starts_with('#') {
                    let (name, q) = read_line(l, &defaults).map_err(|e| format!("line {}: {e}", n + 1))?;
                    list.push(((name, None), q));
                }
            }
        }
    }
    engine.recall_down();
    type Name = (String, Option<usize>);
    fn write((name, row): &Name, q: Question, reports: Vec<astrocrab::model::Report>) -> Result<(), String> {
        use std::io::Write;
        let r = decide(q.pos, q.error, q.date.to_rfc3339(), reports, None);
        let mut v = serde_json::to_value(&r).map_err(|e| e.to_string())?;
        v["name"] = name.as_str().into();
        if let Some(row) = row {
            v["row"] = (*row).into();
        }
        writeln!(std::io::stdout(), "{v}").map_err(|e| e.to_string())
    }
    let mut left = fields(list).into_iter();
    let mut running = tokio::task::JoinSet::new();
    loop {
        while running.len() < jobs
            && let Some(field) = left.next()
        {
            let (engine, all) = (engine.clone(), all.clone());
            running.spawn(async move {
                let qs = field.iter().map(|x| x.1).collect();
                let show = |v: Vec<Vec<_>>| {
                    for ((name, q), reports) in field.iter().zip(v) {
                        // If nobody reads any more, the final answers will find out.
                        let _ = write(name, *q, reports);
                    }
                };
                let reports = engine.look(all, qs, partial, show).await;
                (field, reports)
            });
        }
        let Some(done) = running.join_next().await else { break };
        let (field, reports) = done.map_err(|e| e.to_string())?;
        for ((name, q), reports) in field.into_iter().zip(reports) {
            // If the reader is gone there is nobody to look anything else up for.
            write(&name, q, reports)?;
        }
    }
    engine.save_down();
    Ok(())
}

fn check_error(e: f64) -> Result<(), String> {
    if (0.01..=60.0).contains(&e) { Ok(()) } else { Err("the error must be between 0.01 and 60 arcseconds".into()) }
}

async fn run(command: Command, verbose: bool) -> Result<ExitCode, String> {
    if verbose {
        trace::tell_live();
    }
    let all = sources::load()?;
    let engine = Arc::new(Engine::new(matches!(command, Command::Check { .. }))?);
    match command {
        Command::Look { ra, dec, args } => {
            look(engine, all, Position::parse(&ra, &dec)?, args).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Batch { file, columns, image, date, observatory, partial, jobs } => {
            let image = image.map(|i| fits::open(&i)).transpose()?;
            if image.as_ref().is_some_and(|i| i.date.is_none()) && date.is_none() {
                eprintln!(
                    "warning: the image does not say when it was taken; without --date, asteroids are those of now"
                );
            }
            let date = date.or(image.as_ref().and_then(|i| i.date)).unwrap_or_else(Utc::now);
            let d = Defaults { image, date, observatory };
            batch(engine, all, &file, &columns, d, partial.map(Duration::from_secs), jobs.into()).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Unknown { file, image, date, observatory, columns, limit, json } => {
            let image = image.map(|i| fits::open(&i)).transpose()?;
            let Input::Table(t) = detections(&file, &columns, image.as_ref())? else {
                return Err(format!("{file}: it needs a table that names its columns, for instance `ra,dec,name`"));
            };
            let mut dates: Vec<_> = t.when.iter().filter_map(|w| w.0).collect();
            dates.dedup();
            let mut places: Vec<_> = t.when.iter().filter_map(|w| w.1).collect();
            places.dedup();
            if dates.len() > 1 || places.iter().any(|p| *p != observatory) {
                return Err(format!("{file}: these are not of one image: use `astrocrab batch`"));
            }
            let own = image.as_ref().and_then(|i| i.date).or(dates.pop());
            let date = date.or(own).ok_or(
                "say when the image was taken, with --date 2026-12-23T01:02:03Z or with an --image that says it: without \
                 it, asteroids would look like something unknown",
            )?;
            unknown(engine, all, t, date, observatory, limit, json).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Image { file, json: j } => {
            let s = fits::open(&file)?.summary();
            if j {
                json(&s)?;
            } else {
                out!("Centre  {:.6} {:+.6}", s.centre.ra, s.centre.dec);
                out!("Size    {} x {} pixels of {:.3}\"", s.width_pixels, s.height_pixels, s.arcsec_per_pixel);
                out!("Radius  {:.1}' to the corners", s.radius_arcsec / 60.0);
                out!("Date    {}", s.date.as_deref().unwrap_or("unknown"));
            }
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
        Command::Region { ra, dec, radius, kinds, date, observatory, limit, json: j } => {
            if radius > 7200.0 {
                return Err("the radius cannot be larger than 2 degrees".into());
            }
            if let Some(k) = kinds.iter().find(|k| matches!(k, Kind::Other | Kind::Unknown)) {
                return Err(format!("cannot list objects of type {k:?}"));
            }
            let q = Question {
                pos: Position::parse(&ra, &dec)?,
                error: 1.0,
                date: date.unwrap_or_else(Utc::now),
                observatory,
            };
            engine.recall_down();
            let r = engine.clone().region(all, q, radius, kinds).await;
            engine.save_down();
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
                    if let Some(f) = &x.failure {
                        print_failure(f, &x.attempts);
                    }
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
        Command::Log { source, days, limit, json: j } => {
            if let Some(s) = &source
                && !all.iter().any(|f| f.id == *s)
            {
                return Err("unknown source; see `astrocrab sources`".into());
            }
            print_log(&engine, source.as_deref(), days, limit, j)?;
            Ok(ExitCode::SUCCESS)
        }
        // The others never get here: `main` runs them without an engine.
        Command::Detect(_)
        | Command::Cutout(_)
        | Command::Identify(_)
        | Command::Field(_)
        | Command::Annotate(_)
        | Command::Solve(_)
        | Command::Host(_)
        | Command::Calibrate(_)
        | Command::Stack(_)
        | Command::Restore(_)
        | Command::View(_)
        | Command::Doctor(_)
        | Command::Deep(_)
        | Command::Photometry(_)
        | Command::Investigate(_)
        | Command::Moving(_)
        | Command::Compare(_)
        | Command::Samp(_) => {
            unreachable!("handled before starting the shared runtime")
        }
        Command::Local(_) => Ok(local_update(&engine, &all).await),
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

/// `2026-12-24 07:45`, in UTC.
fn minute(utc: &str) -> String {
    utc.get(..16).unwrap_or(utc).replace('T', " ")
}

fn print_log(engine: &Engine, source: Option<&str>, days: u16, limit: usize, j: bool) -> Result<(), String> {
    let since = Utc::now() - chrono::TimeDelta::days(days.into());
    let (mut records, events) = engine
        .with_db(|d| -> rusqlite::Result<_> {
            Ok((store::records(d, since)?, store::events(d, source, since, limit)?))
        })
        .map_err(|e| e.to_string())?;
    records.retain(|r| source.is_none_or(|s| s == r.source));
    if j {
        return json(&serde_json::json!({"days": days, "sources": records, "events": events}));
    }
    if records.is_empty() {
        out!("Nothing in the log for the last {days} days");
        return Ok(());
    }
    records.sort_by(|a, b| {
        let failing = |r: &store::Record| r.failing_since.is_some();
        failing(b)
            .cmp(&failing(a))
            .then((b.failed * a.asked).cmp(&(a.failed * b.asked)))
            .then(b.rescued.cmp(&a.rescued))
    });
    out!("Last {days} days. Rescued: something failed, and another try or address answered\n");
    out!("{:<13} {:>6} {:>9} {:>8} {:>7} {:>8}  state", "source", "asked", "answered", "rescued", "failed", "typical");
    for r in &records {
        let usual = r.usual_problem.map(|p| format!("usual problem: {}", p.explain())).unwrap_or_default();
        let state = match (&r.failing_since, &r.last_answer) {
            (Some(s), Some(l)) => format!("FAILING since {} (last answer {}); {usual}", minute(s), minute(l)),
            (Some(s), None) => format!("FAILING since {}; {usual}", minute(s)),
            _ => usual,
        };
        out!(
            "{:<13} {:>6} {:>8.0}% {:>8} {:>7} {:>6.1} s  {state}",
            r.source,
            r.asked,
            100.0 * (r.asked - r.failed) as f64 / r.asked as f64,
            r.rescued,
            r.failed,
            r.median_ms as f64 / 1000.0
        );
    }
    if source.is_none() {
        out!("\n`astrocrab log SOURCE` tells its failures one by one");
        return Ok(());
    }
    for e in &events {
        out!("\n{}  {}  {}", minute(&e.utc), e.result, e.explanation.unwrap_or(""));
        for a in &e.attempts {
            out!("    {a}");
        }
    }
    if events.is_empty() {
        out!("\nNo failures");
    }
    Ok(())
}

fn print_failure(f: &Failure, attempts: &[Attempt]) {
    out!("    What happened  {}", f.explanation);
    for a in attempts.iter().filter(|a| a.problem.is_some()) {
        out!("                   - {}", a.line());
    }
    out!("    What to do     {}", f.advice);
    let since = f.failing_since.as_deref().map(|s| format!("{} UTC", minute(s)));
    let last = f.last_answer.as_deref().map(|l| format!("; it last answered on {} UTC", minute(l)));
    out!(
        "    Since when     {}{}",
        since.as_deref().unwrap_or("this is the first failure"),
        last.as_deref().unwrap_or_default()
    );
}

/// What failed and why. What failed and was solved takes one line: it changes nothing.
fn print_failures(r: &Outcome) {
    let failed: Vec<_> = r.sources.iter().filter_map(|s| Some((s, s.failure.as_ref()?))).collect();
    let asked = r.sources.iter().filter(|s| s.status != Status::Pending).count();
    if !failed.is_empty() {
        out!("\nWhat failed: {} of {asked} sources", failed.len());
    }
    if r.warning.is_some() {
        out!("All for the same reason, so they are not told one by one. The log does not count this against them");
        return;
    }
    for (s, f) in failed {
        out!("\n  {} ({}, {})", s.source, s.title, s.country);
        print_failure(f, &s.attempts);
        out!("    What it means  {}", f.consequence);
    }
    let rescued: Vec<_> = r.sources.iter().filter(|s| s.rescued()).map(|s| s.source.as_str()).collect();
    if !rescued.is_empty() {
        out!("\nAnswered in the end, after a failure (nothing is missing): {}", rescued.join(", "));
        out!("`--verbose` tells every request, and `astrocrab log SOURCE` what went wrong before");
    }
}

fn by_chance(p: f64) -> String {
    match p * 100.0 {
        p if p < 0.1 => "chance <0.1%".into(),
        p if p < 10.0 => format!("chance {p:.1}%"),
        p => format!("chance {p:.0}%"),
    }
}

fn print_matches(title: &str, v: &[Match]) {
    if !v.is_empty() {
        out!("\n{title}");
    }
    for c in v {
        out!(
            "  {:<11} {:<30} {:<26} {:>8.2}\"  {:<13}{}{}",
            c.source,
            c.name,
            c.class.as_deref().unwrap_or("-"),
            c.separation_arcsec,
            c.chance.map(by_chance).unwrap_or_default(),
            if c.compatible { "" } else { "  (nearby)" },
            c.date.as_ref().map(|f| format!("  {f}")).unwrap_or_default()
        );
    }
}

fn print_hosts(r: &Outcome) {
    let Some(best) = &r.host else { return };
    match &best.doubt {
        None => out!("\nHost candidate by geometry. Physical association unconfirmed."),
        Some(why) => out!("\nPossible host galaxies, none is clear: {why}"),
    }
    out!("  {}", r.host_evidence.summary());
    for h in r.possible_hosts.iter().take(if best.sure { 1 } else { 5 }) {
        let z = h.redshift.map(|z| format!("  z={z:.4}")).unwrap_or_default();
        let kpc = h.separation_kpc.map(|k| format!("  {k:.1} kpc")).unwrap_or_default();
        out!(
            "  {:<30} {:>8.2}\"  {:.2} of its radius{kpc}{z}  ({})",
            h.name,
            h.separation_arcsec,
            h.radii,
            h.sources.join(", ")
        );
        if h.redshift.is_none() {
            for part in &h.merged_from {
                if let Some(z) = part.redshift {
                    out!("    {} {}  z = {z}", part.source, part.name);
                }
            }
        }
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
    if let Some(w) = &r.warning {
        out!("Warning: {w}");
    }
    if !r.filter.is_empty() && r.matches.is_empty() && r.possible_hosts.is_empty() {
        out!("Nothing of the requested type here");
    }
    print_matches("Matches", &r.matches);
    print_hosts(r);
    out!("\nSources");
    for f in &r.sources {
        let e = match f.status {
            Status::Match => "match",
            Status::Empty if f.coverage_known => "empty",
            Status::Empty => "empty (covered?)",
            Status::NotCovered => "not covered",
            Status::Failed => "FAILED",
            Status::Quarantined => "QUARANTINED",
            Status::Pending => "still asking",
        };
        let said = f.failure.as_ref().map(|x| x.explanation.as_str()).or(f.detail.as_deref());
        out!("  {:<12} {:<17} {:>5.1} s  {}", f.source, e, f.ms as f64 / 1000.0, said.unwrap_or(""));
    }
    print_failures(r);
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
        let mut why = std::collections::BTreeMap::new();
        for p in s.failures.iter().filter_map(|f| f.problem) {
            *why.entry(p).or_insert(0) += 1;
        }
        let mut why: Vec<_> = why.into_iter().collect();
        why.sort_by_key(|x| std::cmp::Reverse(x.1));
        for (p, n) in why {
            out!("  {n:>5} failed: {}", p.explain());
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
        if let Some(f) = r.failures.get(s) {
            print_failure(f, &[]);
        }
    }
    for (main, backup) in &r.replaced {
        out!("{main} failed, and its backup {backup} answered instead; `astrocrab log {main}` tells why");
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
