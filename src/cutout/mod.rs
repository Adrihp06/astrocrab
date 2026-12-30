//! `astrocrab cutout`: a place of an image next to the same place in a public survey. The contract is in docs/cutout.md.
mod panel;
pub(crate) mod picture;
pub(crate) mod survey;

use crate::fits;
use crate::geo::Position;
use crate::model::{Error, clean};
use crate::net::{Answer, Net};
use crate::trace;
use crabfits::{Content, Fits, Header, Kind, ReadAt, Sky};
use panel::{Grid, finest};
use picture::Panel;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use survey::Answers;

#[derive(clap::Args)]
pub struct Options {
    /// FITS image that knows its place in the sky (.fits, .fits.fz or .fits.gz)
    image: String,
    /// Right ascension: degrees (187.27) or hours (12:29:06.7)
    #[arg(requires = "dec", required_unless_present = "list")]
    ra: Option<String>,
    /// Declination: degrees (-2.05) or sexagesimal (-02:03:08)
    #[arg(allow_hyphen_values = true)]
    dec: Option<String>,
    /// What `astrocrab unknown --json` wrote, or `-` for the standard input: one picture for each detection that nobody
    /// has or that could not be known
    #[arg(long, value_name = "FILE", conflicts_with = "ra")]
    list: Option<String>,
    /// Most pictures to make from a list
    #[arg(long, default_value_t = 20, requires = "list")]
    limit: usize,
    /// Restrict extraction to this image HDU, numbered from zero
    #[arg(long)]
    part: Option<usize>,
    /// Plane from one, with axis 3 varying fastest
    #[arg(long, default_value_t = 1)]
    plane: usize,
    /// Worker threads for FITS decoding
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u16).range(1..))]
    threads: u16,
    /// Side of the square of sky, in arcseconds
    #[arg(long, default_value_t = 60.0, value_name = "ARCSEC", value_parser = side)]
    size: f64,
    /// Ask no survey: only your image, without any network
    #[arg(long)]
    no_survey: bool,
    /// Picture to write (.png) or, with --list, folder for them [default: cutout_RA_DEC.png, or cutouts]
    #[arg(long, short, value_name = "PATH")]
    output: Option<PathBuf>,
}

fn side(s: &str) -> Result<f64, String> {
    s.parse().ok().filter(|x| (5.0..=600.0).contains(x)).ok_or("expected a number from 5 to 600".into())
}

/// Points a side of a panel, at least and at most.
const POINTS: (usize, usize) = (480, 2400);

type Part = (usize, Sky, usize, usize);

/// The user's image, open.
struct Photo {
    file: Fits<Box<dyn ReadAt + Send>>,
    /// Parts with pixels and a place in the sky, with their size
    parts: Vec<Part>,
    plane: usize,
}

/// One place of it.
struct Piece {
    part: usize,
    plane: usize,
    x: f64,
    y: f64,
    filter: Option<String>,
    date: Option<String>,
    values: Vec<f32>,
    /// Whether the pixel at the position has data
    data: bool,
}

impl Photo {
    fn open(path: &str) -> Result<Self, String> {
        Self::selected(crabfits::open(path).map_err(|e| e.to_string())?.threads(1), None, 1)
    }

    fn selected(file: fits::Opened, part: Option<usize>, plane: usize) -> Result<Self, String> {
        if plane == 0 {
            return Err("planes start at one".into());
        }
        let (mut parts, mut why) = (vec![], None);
        for i in (0..file.parts().len()).filter(|i| file.parts()[*i].content() == Content::Image) {
            if part.is_some_and(|p| p != i) {
                continue;
            }
            let image = file.image(i).map_err(|e| e.to_string())?;
            let [width, height, planes @ ..] = image.shape() else { continue };
            if *width == 0 || *height == 0 || planes.contains(&0) {
                continue;
            }
            if part.is_some() {
                fits::plane_ranges(planes, plane)?;
            }
            match file.sky(i) {
                Ok(s) => parts.push((i, s, *width, *height)),
                Err(e) => why = why.or(Some(e.to_string())),
            }
        }
        if parts.is_empty() {
            return Err(why.unwrap_or_else(|| match part {
                Some(i) => format!("no usable image at HDU {i}"),
                None => "the file has no images".into(),
            }));
        }
        Ok(Self { file, parts, plane })
    }

    /// The part of the file that holds a position, and its pixel there.
    fn find(&self, p: Position) -> Result<(&Part, f64, f64), String> {
        let inside = |v: f64, size: usize| (0.5..size as f64 + 0.5).contains(&v);
        let found = self.parts.iter().find_map(|part| {
            let (x, y) = part.1.to_pixel(p.ra, p.dec)?;
            (inside(x, part.2) && inside(y, part.3)).then_some((part, x, y))
        });
        found.ok_or_else(|| format!("{:.6} {:+.6} is outside the image", p.ra, p.dec))
    }

    fn piece(&self, pos: Position, size: f64) -> Result<(Grid, Piece), String> {
        let ((part, sky, width, height), x, y) = self.find(pos)?;
        // Two points for each pixel, in its narrowest direction: however they are turned, none is skipped.
        let least = (2.0 * size / finest(sky, x, y)).ceil();
        if least.is_nan() || least > POINTS.1 as f64 {
            let most = (size * POINTS.1 as f64 / least).floor();
            return Err(format!("the pixels of this image are too small for {size}\": use --size {most} or less"));
        }
        let grid = Grid::new(pos, size, POINTS.0.max(least as usize));
        let places = grid.onto(sky);
        let area = places.needs(*width, *height);
        let image = self.file.image(*part).map_err(|e| e.to_string())?;
        let mut ranges = area.to_vec();
        ranges.extend(fits::plane_ranges(&image.shape()[2..], self.plane)?);
        let mut pixels: Vec<f32> = image.region(&ranges).map_err(|e| e.to_string())?;
        if let Some(first) = pixels.iter().find(|p| p.is_finite())
            && pixels.iter().all(|p| !p.is_finite() || p == first)
        {
            pixels.fill(f32::NAN);
        } else if matches!(image.kind(), Kind::F32 | Kind::F64) {
            padding(&mut pixels, area[0].len());
        }
        let at = (y.round() as usize - 1 - area[1].start) * area[0].len() + x.round() as usize - 1 - area[0].start;
        let parts = self.file.parts();
        let header =
            if *part == 0 { parts[0].header.clone() } else { parts[*part].header.with_primary(&parts[0].header) };
        let date = fits::date(&header).map_err(|e| e.to_string())?;
        let piece = Piece {
            part: *part,
            plane: self.plane,
            x,
            y,
            filter: filter(&header),
            date: date.map(|d| d.format("%Y-%m-%d %H:%M UT").to_string()),
            data: pixels.get(at).is_some_and(|v| v.is_finite()),
            values: places.take(&pixels, &area, 1),
        };
        Ok((grid, piece))
    }
}

pub(crate) fn filter(h: &Header) -> Option<String> {
    let all = ["FILTER", "FPA.FILTERID", "FILTNAM", "FILTER1"].iter().filter_map(|k| h.text(k));
    all.map(|f| clean(&f)).find(|f| !f.is_empty())
}

/// Zeros side by side in an image of decimals only fill the place of what is missing. In one of counts they are real.
fn padding(pixels: &mut [f32], width: usize) {
    if pixels.iter().all(|v| !v.is_finite() || v.fract() == 0.0) {
        return;
    }
    let zero: Vec<bool> = pixels.iter().map(|v| *v == 0.0).collect();
    let near = |i: usize| {
        let (x, y) = (i % width, i / width);
        let square = |a: usize, b: usize| {
            (b..b + 3).all(|j| (a..a + 3).all(|i| i < width && zero.get(j * width + i) == Some(&true)))
        };
        (x.saturating_sub(2)..=x).any(|a| (y.saturating_sub(2)..=y).any(|b| square(a, b)))
    };
    for i in (0..pixels.len()).filter(|i| zero[*i]) {
        if near(i) {
            pixels[i] = f32::NAN;
        }
    }
}

/// What the survey says about the place, for people. The first line goes on the picture too.
fn verdict(a: &Answers) -> Vec<String> {
    let mut out = vec![];
    match &a.shot {
        Some(s) if s.at_the_place => {}
        Some(s) => out.push(format!("{}: gap at centre", s.survey.name)),
        None if a.failed.is_empty() => out.push("no coverage in these surveys".into()),
        None => out.push("survey coverage unknown".into()),
    }
    out.extend(a.failed.iter().map(|(name, e)| format!("{name} could not be asked: {}", clean(e.message()))));
    out
}

/// A round length for the scale: about a fifth of the side.
fn bar(size: f64) -> f64 {
    [60.0, 30.0, 20.0, 10.0, 5.0, 2.0].into_iter().find(|b| *b <= size / 4.0).unwrap_or(1.0)
}

/// Makes a picture, and says in words what is in it. `None` if no survey was asked.
fn picture(pos: Position, size: f64, grid: &Grid, own: Piece, answers: Option<&Answers>) -> picture::Canvas {
    let side = grid.side;
    let missing = |v: &[f32]| v.iter().filter(|v| v.is_nan()).count() as f64 / v.len() as f64;
    let stripes = |v: &[f32]| match missing(v) {
        0.0 => String::new(),
        n => format!(", {:.0}% without data", (n * 100.0).ceil()),
    };
    let left = Panel {
        title: [
            format!("Your image, {}", own.filter.map_or("filter unknown".into(), |f| format!("filter {f}"))),
            format!("{}{}", own.date.unwrap_or("date unknown".into()), stripes(&own.values)),
        ],
        notice: if own.data { vec![] } else { vec!["no data at the place itself".into()] },
        values: own.values,
    };
    let length = bar(size);
    let points = (length / size * side as f64).round() as usize;
    let scale = format!("{length}\"");
    let Some(a) = answers else {
        let under = [
            format!("{:.5} {:+.5}   {size}\" wide", pos.ra, pos.dec),
            format!("HDU {} plane {}. North up, east left", own.part, own.plane),
            "Stripes mean no data".into(),
        ];
        return picture::draw(side, &[left], (points, &scale), &under);
    };
    let notice = verdict(a).into_iter().filter(|_| a.shot.as_ref().is_none_or(|s| !s.at_the_place)).take(1).collect();
    let (right, credit) = match &a.shot {
        None => (Panel { values: vec![f32::NAN; side * side], title: Default::default(), notice }, None),
        Some(s) => {
            let pixel = finest(&s.sky, s.side as f64 / 2.0, s.side as f64 / 2.0);
            let fine = (size / side as f64 / pixel).ceil().clamp(1.0, 3.0) as usize;
            let values = grid.onto(&s.sky).take(&s.pixels, &[0..s.side, 0..s.side], fine);
            let title =
                [format!("{}, band {}", s.survey.name, s.band), format!("{}{}", s.survey.years, stripes(&values))];
            (Panel { values, title, notice }, Some(s.survey.credit))
        }
    };
    let mut under = vec![format!("{:.5} {:+.5}, {size}\" wide. North is up, east is left", pos.ra, pos.dec)];
    under.push("Stripes mean no data".into());
    if let Some(c) = credit {
        under.push(format!("Credit: {c}"));
    }
    picture::draw(side, &[left, right], (points, &scale), &under)
}

/// One place to show, and the file for it.
struct Job {
    pos: Position,
    name: String,
    to: PathBuf,
}

/// The detections of the answer of `unknown --json` that somebody has to look at.
fn listed(text: &str, folder: &Path) -> Result<Vec<Job>, String> {
    let (mut jobs, mut whole) = (vec![], false);
    for (n, l) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let wrong = || format!("line {}: not what `astrocrab unknown --json` writes", n + 1);
        let v: serde_json::Value = serde_json::from_str(l).map_err(|_| wrong())?;
        if v["schema"] != crate::unknown::SCHEMA || v["version"] != crate::unknown::VERSION {
            return Err(wrong());
        }
        whole |= v["type"] == "summary";
        if v["type"] != "detection" || !(v["group"] == "nobody_has_it" || v["group"] == "could_not_be_known") {
            continue;
        }
        let (Some(ra), Some(dec), Some(row)) = (v["ra"].as_f64(), v["dec"].as_f64(), v["row"].as_u64()) else {
            return Err(wrong());
        };
        let name = format!("{} {}", v["group"].as_str().unwrap(), clean(v["name"].as_str().unwrap_or_default()));
        jobs.push(Job { pos: Position::new(ra, dec)?, name, to: folder.join(format!("{row}.png")) });
    }
    if !whole {
        eprintln!("warning: the list has no summary: `unknown` was cut before its end, and some may be missing");
    }
    Ok(jobs)
}

async fn ask(net: &Net, url: reqwest::Url) -> Result<Answer, Error> {
    net.get(url, crate::engine::MAX_BYTES, 40, true).await
}

type Online = (tokio::runtime::Runtime, Net);

/// What making one picture said, and whether it could be written.
pub struct Made {
    /// The lines that the command prints
    pub lines: Vec<String>,
    /// The survey could not be asked, and nothing at the place was found
    pub unanswered: bool,
    /// What the survey side shows, if anything
    pub survey: Option<String>,
    /// The survey said that it has no data at this place, or it could not be asked: the words
    pub notes: Vec<String>,
    pub write_error: Option<String>,
}

/// One picture. An error means that nothing could be drawn for this place.
fn make(photo: &Photo, online: Option<&Online>, size: f64, job: &Job, image: &str) -> Result<Made, String> {
    let (grid, own) = photo.piece(job.pos, size)?;
    let wave = own.filter.as_deref().and_then(survey::wavelength);
    let answers = online.map(|(runtime, net)| {
        let fetch = async |url| ask(net, url).await;
        let work = survey::look(&fetch, job.pos, size, wave.unwrap_or(640.0));
        runtime.block_on(trace::follow("cutout", work)).0
    });
    let name = if job.name.is_empty() { String::new() } else { format!("{}: ", job.name) };
    let mut lines = vec![format!("{name}{}", job.to.display())];
    let part = if photo.parts.len() > 1 { format!(", part {}", own.part) } else { String::new() };
    lines.push(format!("  left   pixel {:.1},{:.1}{part} of {image}", own.x, own.y));
    if !own.data {
        lines.push("         your image has no data at the place itself".into());
    }
    let (mut unanswered, mut survey_side, mut notes) = (false, None, vec![]);
    if let Some(a) = &answers {
        let what = a.shot.as_ref().map(|s| format!("{}, band {}, {}", s.survey.name, s.band, s.survey.years));
        survey_side = what.clone();
        for l in what.into_iter().chain(verdict(a)) {
            lines.push(format!("  right  {l}"));
        }
        notes = verdict(a);
        if a.shot.is_some() && wave.is_none() {
            lines.push("         the filter of your image is not known: the band closest to r was taken".into());
        }
        unanswered = a.shot.as_ref().is_none_or(|s| !s.at_the_place) && !a.failed.is_empty();
    }
    let png = picture(job.pos, size, &grid, own, answers.as_ref()).png();
    let write_error = png.and_then(|p| std::fs::write(&job.to, p)).err().map(|e| format!("{}: {e}", job.to.display()));
    Ok(Made { lines, unanswered, survey: survey_side, notes, write_error })
}

/// The picture of one place, for other commands. Without `survey`, no network is used at all.
pub fn compare(image: &str, pos: Position, size: f64, survey: bool, to: &Path) -> Result<Made, String> {
    compare_open(None, image, pos, size, survey, to)
}

pub(crate) fn compare_open(
    file: Option<(fits::Opened, usize, usize)>,
    image: &str,
    pos: Position,
    size: f64,
    survey: bool,
    to: &Path,
) -> Result<Made, String> {
    if !to.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        return Err(format!("{}: the picture is a PNG, so its name has to end in .png", to.display()));
    }
    let photo = match file {
        Some((file, part, plane)) => Photo::selected(file.threads(1), Some(part), plane),
        None => Photo::open(image),
    }
    .map_err(|e| format!("{image}: {e}"))?;
    let online = if survey {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        Some((runtime, Net::new()?))
    } else {
        None
    };
    let job = Job { pos, name: String::new(), to: to.to_path_buf() };
    make(&photo, online.as_ref(), size, &job, image)
}

/// Code 3 if some place could not be compared because the surveys did not answer.
pub fn run(o: &Options, verbose: bool) -> Result<ExitCode, String> {
    if verbose {
        trace::tell_live();
    }
    let mut left_out = 0;
    let jobs = if let Some(list) = &o.list {
        let text = if list == "-" { std::io::read_to_string(std::io::stdin()) } else { std::fs::read_to_string(list) };
        let folder = o.output.clone().unwrap_or("cutouts".into());
        let mut jobs =
            text.map_err(|e| e.to_string()).and_then(|t| listed(&t, &folder)).map_err(|e| format!("{list}: {e}"))?;
        left_out = jobs.len().saturating_sub(o.limit);
        jobs.truncate(o.limit);
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        jobs
    } else {
        let pos = Position::parse(o.ra.as_deref().unwrap_or(""), o.dec.as_deref().unwrap_or(""))?;
        let to = o.output.clone().unwrap_or_else(|| format!("cutout_{:.5}_{:+.5}.png", pos.ra, pos.dec).into());
        // So that a slip never writes over an image.
        if !to.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
            return Err(format!("{}: the picture is a PNG, so its name has to end in .png", to.display()));
        }
        vec![Job { pos, name: String::new(), to }]
    };
    for job in &jobs {
        crate::fits::refuse_over_image("output", &o.image, &job.to)?;
        if let Some(list) = o.list.as_deref().filter(|l| *l != "-") {
            crate::fits::refuse_over_input("output", list, &job.to)?;
        }
    }
    let file = crabfits::open(&o.image).map_err(|e| format!("{}: {e}", o.image))?;
    let photo = Photo::selected(file.threads(usize::from(o.threads)), o.part, o.plane)
        .map_err(|e| format!("{}: {e}", o.image))?;
    let online = if o.no_survey {
        None
    } else {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        Some((runtime, Net::new()?))
    };
    let mut unanswered = false;
    for job in &jobs {
        let made = match make(&photo, online.as_ref(), o.size, job, &o.image) {
            Ok(m) => m,
            Err(e) if o.list.is_some() => {
                println!("{}: no picture: {e}", job.name);
                continue;
            }
            Err(e) => return Err(format!("{}: {e}", o.image)),
        };
        made.lines.iter().for_each(|l| println!("{l}"));
        if let Some(e) = made.write_error {
            return Err(e);
        }
        unanswered |= made.unanswered;
    }
    if o.list.is_some() && jobs.is_empty() {
        println!("nothing left to look at in the list");
    }
    if left_out > 0 {
        println!("{left_out} more in the list were left out: see --limit");
    }
    Ok(if unanswered { ExitCode::from(3) } else { ExitCode::SUCCESS })
}
