//! Tables of detections written by other programs, recognised by what is in them. The contract is in docs/tables.md.
use crate::fits;
use crate::geo::{Observatory, Position};
use crate::model::clean;
use chrono::{DateTime, Utc};
use crabfits::{Fits, Numbers, ReadAt};
use std::io::Read;

/// One thing found in an image.
#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    /// Row of the table it comes from; the first one is 1
    pub row: usize,
    /// Its identifier there. Two can have the same: the row is what tells them apart
    pub name: String,
    /// Pixel, if known. As in FITS, the centre of the first one is 1,1
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub pos: Position,
    /// Position error, 1 sigma, in arcseconds
    pub error: f64,
    /// What the program that found it warns about
    pub flags: Vec<String>,
}

/// A row that cannot be asked about, and why.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Unusable {
    pub row: usize,
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct List {
    pub detections: Vec<Detection>,
    pub unusable: Vec<Unusable>,
    /// Date and observatory of each detection, only if the table has those columns
    pub when: Vec<(Option<DateTime<Utc>>, Option<Observatory>)>,
    /// Which columns were taken, for the user
    pub told: Vec<String>,
}

/// The formal error of a centroid says nothing about how well the image is placed in the sky, nor about how far apart
/// two surveys put the same thing. This much is added to those measured on the pixels (in squares), in arcseconds: SExtractor,
/// `detect`, and whatever is also given in pixels.
pub const PLACING: f64 = 0.3;
/// For tables without errors, in arcseconds. The same as in the rest of the program.
const DEFAULT_ERROR: f64 = 1.0;
const LARGEST_ERROR: f64 = 60.0;
const LEAST_ERROR: f64 = 0.01;
/// Nobody measures positions this well in arcseconds: they must be degrees.
const IMPOSSIBLE_ERROR: f64 = 0.001;

#[derive(Debug, Clone, PartialEq)]
struct Column {
    name: String,
    unit: String,
}

type Reader<'a> = dyn Fn(&str) -> crabfits::Result<Vec<String>> + 'a;

enum Cells<'a> {
    Text(Vec<Vec<String>>),
    /// Reads a column by its name: only the ones that are needed
    Fits(Box<Reader<'a>>),
}

struct Table<'a> {
    format: String,
    columns: Vec<Column>,
    cells: Cells<'a>,
}

/// `--columns`: which column is what, when the names do not say it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Given(Vec<(String, String, Option<Unit>)>);

const ROLES: &[&str] = &["ra", "dec", "x", "y", "error", "id", "flags", "table"];

impl std::str::FromStr for Given {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let mut all = vec![];
        for part in s.split(',') {
            let (role, column) = part.split_once('=').ok_or(HOW)?;
            let (role, column) = (role.trim().to_ascii_lowercase(), column.trim());
            if !ROLES.contains(&role.as_str()) || column.is_empty() || all.iter().any(|(r, _, _)| *r == role) {
                return Err(HOW.into());
            }
            let (column, unit) = match column.rsplit_once(':').filter(|_| role == "error") {
                Some((c, u)) => (c, Some(Unit::named(u).ok_or("the unit must be deg, arcsec, mas or pixel")?)),
                None => (column, None),
            };
            all.push((role, column.to_string(), unit));
        }
        let has = |r: &str| all.iter().any(|x| x.0 == r);
        if has("ra") != has("dec") || has("x") != has("y") {
            return Err("a position needs both columns: ra and dec, or x and y".into());
        }
        Ok(Self(all))
    }
}

impl Given {
    fn get(&self, role: &str) -> Option<&(String, String, Option<Unit>)> {
        self.0.iter().find(|x| x.0 == role)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

const HOW: &str = "expected ROLE=COLUMN, separated by commas. Roles: ra, dec, x, y, error, id, flags and table. The \
                   error takes its unit (deg, arcsec, mas or pixel): --columns ra=ALPHA,dec=DELTA,error=SIGMA:deg";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Unit {
    Degree,
    Arcsec,
    Mas,
    Pixel,
}

impl Unit {
    fn named(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "deg" | "degree" | "degrees" => Self::Degree,
            "arcsec" | "arcsecs" | "arcsecond" | "arcseconds" | "\"" => Self::Arcsec,
            "mas" | "milliarcsec" => Self::Mas,
            "pix" | "pixel" | "pixels" => Self::Pixel,
            _ => return None,
        })
    }
    fn words(self) -> &'static str {
        match self {
            Self::Degree => "degrees",
            Self::Arcsec => "arcseconds",
            Self::Mas => "milliarcseconds",
            Self::Pixel => "pixels",
        }
    }
}

/// Reads the whole table. `Ok(None)` if it is the plain `RA,DEC,NAME...` list without a header.
pub fn read(
    file: &str,
    bytes: Option<&[u8]>,
    given: &Given,
    image: Option<&fits::Image>,
) -> Result<Option<List>, String> {
    let mut start = vec![];
    match bytes {
        Some(b) => start.extend(b.iter().take(9)),
        None => {
            let f = std::fs::File::open(file).map_err(|e| e.to_string())?;
            f.take(9).read_to_end(&mut start).map_err(|e| e.to_string())?;
        }
    }
    if start == b"SIMPLE  =" || start.starts_with(&[0x1f, 0x8b]) {
        let wrong = |e: crabfits::Error| e.to_string();
        let list = match bytes {
            Some(b) => from_fits(&crabfits::from_reader(b).map_err(wrong)?, given)?.list(given, image),
            None => from_fits(&crabfits::open(file).map_err(wrong)?, given)?.list(given, image),
        };
        return list.map(Some);
    }
    let whole;
    let bytes = match bytes {
        Some(b) => b,
        None => {
            whole = std::fs::read(file).map_err(|e| e.to_string())?;
            &whole
        }
    };
    let text = std::str::from_utf8(bytes).map_err(|_| "it is neither a FITS table nor text")?;
    match from_text(text.trim_start_matches('\u{feff}'))? {
        Some(t) => t.list(given, image).map(Some),
        None if given.is_empty() => Ok(None),
        None => Err("--columns needs a table that names its columns, and this one has no header".into()),
    }
}

fn from_fits<'a, S: ReadAt>(f: &'a Fits<S>, given: &Given) -> Result<Table<'a>, String> {
    let mut all = vec![];
    for (i, p) in f.parts().iter().enumerate().filter(|(_, p)| p.content() == crabfits::Content::Table) {
        let name = p.name().unwrap_or_default();
        let t = f.table(i).map_err(|e| format!("part {i} ({name}): {e}"))?;
        let columns = t.columns().iter().filter(|c| !c.variable && (c.repeat == 1 || c.letter == 'A'));
        let columns = columns
            .map(|c| Column { name: c.name.trim().into(), unit: c.unit.clone().unwrap_or_default().trim().into() })
            .collect();
        let format = format!("FITS table {}", if name.is_empty() { i.to_string() } else { clean(&name) });
        all.push((i, name, Table { format, columns, cells: Cells::Fits(Box::new(move |c| fits_column(f, i, c))) }));
    }
    if all.is_empty() {
        return Err("this FITS file has no tables. If it is an image, a program has to find its objects first".into());
    }
    let list = |v: &[(usize, String, Table)]| {
        v.iter().map(|(i, n, _)| format!("{i} ({})", clean(n))).collect::<Vec<_>>().join(", ")
    };
    if let Some((_, wanted, _)) = given.get("table") {
        let found = list(&all);
        let is = |i: usize, n: &str| wanted.parse() == Ok(i) || n.eq_ignore_ascii_case(wanted);
        let mut chosen: Vec<_> = all.into_iter().filter(|(i, n, _)| is(*i, n)).collect();
        return match (chosen.pop(), chosen.is_empty()) {
            (Some(t), true) => Ok(t.2),
            _ => Err(format!("table={wanted} must name one table; the file has: {found}")),
        };
    }
    // The first table is not always the good one: in FITS_LDAC it holds the header of the image.
    if all.len() > 1 {
        let useful = |t: &Table| t.position(given).is_ok_and(|p| p.is_some());
        let (good, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|x| useful(&x.2));
        if good.len() > 1 {
            return Err(format!(
                "several tables have positions: {}. Choose one: --columns table={}",
                list(&good),
                good[0].0
            ));
        }
        all = if good.is_empty() { rest } else { good };
    }
    Ok(all.swap_remove(0).2)
}

fn fits_column<S: ReadAt>(f: &Fits<S>, part: usize, name: &str) -> crabfits::Result<Vec<String>> {
    let t = f.table(part)?;
    macro_rules! texts {
        ($($k:ident)*) => {
            match t.numbers(name)? { $(Numbers::$k(v) => v.iter().map(ToString::to_string).collect()),* }
        };
    }
    Ok(match t.column(name)?.letter {
        'A' if t.column(name)?.repeat > 0 => t.text(name)?,
        // With empty cells these would come as decimals, and a long identifier would lose its last figures.
        'K' if t.read::<i64>(name).is_err() && t.read::<u64>(name).is_err() => {
            let one = |i| t.read_rows::<i64>(name, i..i + 1).map(|v| v[0].to_string()).unwrap_or_default();
            (0..t.rows()).map(one).collect()
        }
        _ => texts!(U8 I8 I16 U16 I32 U32 I64 U64 F32 F64),
    })
}

fn from_text(text: &str) -> Result<Option<Table<'static>>, String> {
    let data = || text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#'));
    if let Some((columns, widths)) = gnuastro_columns(text) {
        let mut rows = vec![];
        for (n, l) in data() {
            let cells = gnuastro_row(l, &widths);
            rows.push(cells.ok_or_else(|| format!("line {}: expected {} columns", n + 1, columns.len()))?);
        }
        return Ok(Some(Table { format: "Gnuastro text table".into(), columns, cells: Cells::Text(rows) }));
    }
    if let Some(all) = sextractor_columns(text).filter(|_| data().next().is_none_or(|(_, l)| !l.contains(','))) {
        let mut rows = vec![];
        for (n, l) in data() {
            let cells: Vec<&str> = l.split_whitespace().collect();
            let row = all.iter().map(|(i, _)| cells.get(i - 1).map(|c| c.to_string())).collect::<Option<Vec<_>>>();
            rows.push(row.ok_or_else(|| format!("line {}: expected {} columns", n + 1, all[all.len() - 1].0))?);
        }
        let columns = all.into_iter().map(|x| x.1).collect();
        return Ok(Some(Table { format: "SExtractor table".into(), columns, cells: Cells::Text(rows) }));
    }
    let Some((at, first)) = data().next() else { return Ok(None) };
    if first.trim_start().starts_with(['{', '[']) {
        return Err("it is JSON, and only tables are read. `astrocrab detect` writes one without --json".into());
    }
    let tab = first.contains('\t') && !first.contains(',');
    let start: Vec<&str> = first.split(if tab { '\t' } else { ',' }).map(str::trim).collect();
    // A list without a header starts with two coordinates. If any of them is one, a mistake is told as always.
    let coordinate = |s: &&&str| s.starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c));
    if start.len() < 2 || start.iter().take(2).any(|s| coordinate(&s)) {
        return Ok(None);
    }
    let skip: usize = text.split_inclusive('\n').take(at).map(str::len).sum();
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(if tab { b'\t' } else { b',' })
        .comment(Some(b'#'))
        .trim(csv::Trim::All)
        .from_reader(&text.as_bytes()[skip..]);
    let columns: Vec<Column> = reader
        .headers()
        .map_err(|e| e.to_string())?
        .iter()
        .map(|n| Column { name: n.into(), unit: String::new() })
        .collect();
    let mut rows = vec![];
    for r in reader.records() {
        let r = r.map_err(|e| format!("{e}. The header is in line {}", at + 1))?;
        rows.push(r.iter().map(str::to_string).collect());
    }
    let format = if tab { "TSV with a header" } else { "CSV with a header" };
    Ok(Some(Table { format: format.into(), columns, cells: Cells::Text(rows) }))
}

/// `# Column 4: RA [deg, f64, nan] comment`. With them, how many characters the columns of text take.
fn gnuastro_columns(text: &str) -> Option<(Vec<Column>, Vec<Option<usize>>)> {
    let mut out = vec![];
    for l in text.lines().filter(|l| l.starts_with('#')) {
        let Some(rest) = l[1..].trim_start().strip_prefix("Column ") else { continue };
        let Some((n, rest)) = rest.split_once(':') else { continue };
        if n.trim().parse() != Ok(out.len() + 1) {
            return None;
        }
        let (name, rest) = rest.split_once('[').unwrap_or((rest, ""));
        let mut about = rest.split(']').next().unwrap_or("").split(',').map(str::trim);
        let (unit, kind) = (about.next().unwrap_or(""), about.next().unwrap_or(""));
        let width = kind.strip_prefix("str").map(|w| w.parse().ok()).unwrap_or(None);
        out.push((Column { name: name.trim().into(), unit: unit.into() }, width));
    }
    (!out.is_empty()).then(|| out.into_iter().unzip())
}

/// Texts take a fixed number of characters and can hold spaces; the rest is separated by spaces or commas.
fn gnuastro_row(line: &str, widths: &[Option<usize>]) -> Option<Vec<String>> {
    let between = |c: char| c.is_whitespace() || c == ',';
    let mut left = line;
    let mut out = vec![];
    for w in widths {
        left = left.trim_start_matches(between);
        let end = match w {
            Some(w) => left.char_indices().nth(*w).map_or(left.len(), |x| x.0),
            None => left.find(between).unwrap_or(left.len()),
        };
        if end == 0 {
            return None;
        }
        out.push(left[..end].trim().to_string());
        left = &left[end..];
    }
    Some(out)
}

/// `#   2 ALPHA_J2000   Right ascension of barycenter (J2000)   [deg]`, with the number of each column. The numbers
/// jump after a column with several values.
fn sextractor_columns(text: &str) -> Option<Vec<(usize, Column)>> {
    let mut out: Vec<(usize, Column)> = vec![];
    for l in text.lines().take_while(|l| l.starts_with('#') || l.trim().is_empty()).filter(|l| l.starts_with('#')) {
        let mut words = l[1..].split_whitespace();
        let n: usize = words.next()?.parse().ok()?;
        let name = words.next()?;
        let shouted = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
        if !name.chars().all(shouted) || n <= out.last().map_or(0, |x| x.0) || (out.is_empty() && n != 1) {
            return None;
        }
        let unit = l.trim_end().strip_suffix(']').and_then(|l| l.rsplit_once('[')).map_or("", |x| x.1);
        out.push((n, Column { name: name.into(), unit: unit.trim().into() }));
    }
    (!out.is_empty()).then_some(out)
}

/// Names of a position, and of the errors that go with it.
type Pair = (&'static str, &'static str);

/// SExtractor can write the same position in several ways, and its manual says which one is better: in this order.
const SEXTRACTOR: &[&str] = &["WIN", "", "PSF", "PEAK"];

const SKY: &[Pair] = &[
    ("RA", "DEC"),
    ("RA", "DE"),
    ("RA_DEG", "DEC_DEG"),
    ("RADEG", "DECDEG"),
    ("RADEG", "DEDEG"),
    ("RAJ2000", "DEJ2000"),
    ("RAJ2000", "DECJ2000"),
    ("_RAJ2000", "_DEJ2000"),
    ("RA_J2000", "DEC_J2000"),
    ("RA2000", "DEC2000"),
    ("RA_ICRS", "DE_ICRS"),
    ("RA_ICRS", "DEC_ICRS"),
    ("RAICRS", "DEICRS"),
    ("RIGHT_ASCENSION", "DECLINATION"),
    ("ALPHA", "DELTA"),
];
const PIXEL: &[Pair] = &[("X", "Y"), ("X_PIXEL", "Y_PIXEL"), ("X_PIX", "Y_PIX"), ("XPIX", "YPIX")];
const SKY_ERRORS: &[Pair] = &[
    ("RA_ERR", "DEC_ERR"),
    ("RA_ERROR", "DEC_ERROR"),
    ("RAERR", "DECERR"),
    ("ERR_RA", "ERR_DEC"),
    ("E_RA", "E_DEC"),
    ("E_RAJ2000", "E_DEJ2000"),
    ("E_RA_ICRS", "E_DE_ICRS"),
    ("SIGMA_RA", "SIGMA_DEC"),
];
const PIXEL_ERRORS: &[Pair] = &[("X_ERR", "Y_ERR"), ("X_ERROR", "Y_ERROR"), ("XERR", "YERR"), ("ERR_X", "ERR_Y")];
const ERRORS: &[&str] = &[
    "ERROR",
    "ERR",
    "POS_ERR",
    "POSERR",
    "POS_ERROR",
    "POSERROR",
    "POSITION_ERROR",
    "RADEC_ERR",
    "RADEC_ERROR",
    "SIGMA_POS",
];
const NAMES: &[&str] = &[
    "NAME",
    "ID",
    "OBJ_ID",
    "OBJECT_ID",
    "OBJID",
    "SOURCE_ID",
    "NUMBER",
    "IDENTIFIER",
    "DESIGNATION",
    "LABEL",
    "OBJECT",
];

/// Two columns that say where something is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    pixels: bool,
    columns: (usize, usize),
    /// For those of SExtractor, which of its positions it is
    way: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq)]
struct Spread {
    columns: Vec<usize>,
    unit: Unit,
    /// They hold the square of the error
    squared: bool,
    /// Nobody says the unit: it is what Astrocrab writes under that name
    assumed: bool,
}

impl Table<'_> {
    fn find(&self, name: &str) -> Result<Option<usize>, String> {
        let mut same = self.columns.iter().enumerate().filter(|(_, c)| c.name.eq_ignore_ascii_case(name));
        match (same.next(), same.next()) {
            (Some(_), Some(_)) => Err(format!("two columns are called {name}. {}", self.help())),
            (x, _) => Ok(x.map(|x| x.0)),
        }
    }

    /// The column that the user names, as written or without minding capital letters.
    fn named(&self, name: &str) -> Result<usize, String> {
        if let Some(i) = self.columns.iter().position(|c| c.name == name) {
            return Ok(i);
        }
        self.find(name)?.ok_or_else(|| format!("there is no column {name:?}. {}", self.help()))
    }

    fn help(&self) -> String {
        let one = |c: &Column| match c.unit.as_str() {
            "" => clean(&c.name),
            u => format!("{} [{}]", clean(&c.name), clean(u)),
        };
        let all = self.columns.iter().map(one).collect::<Vec<_>>().join(", ");
        format!(
            "Its columns are: {all}. Say which ones to use, for instance `--columns ra=RA,dec=DEC` or `--columns \
             x=X,y=Y`, with `error=NAME:UNIT` and `id=NAME` if there are"
        )
    }

    fn pair(&self, (a, b): Pair) -> Result<Option<(usize, usize)>, String> {
        Ok(self.find(a)?.zip(self.find(b)?))
    }

    /// The only pair of the list that is there. With two, nobody can know which one is meant.
    fn only(&self, all: &[Pair]) -> Result<Option<(usize, usize)>, String> {
        let mut found: Vec<(usize, usize)> = vec![];
        for p in all {
            found.extend(self.pair(*p)?.filter(|x| !found.contains(x)));
        }
        if found.len() > 1 {
            let names = |(a, b): &(usize, usize)| format!("{}, {}", self.columns[*a].name, self.columns[*b].name);
            let all = found.iter().map(names).collect::<Vec<_>>().join("; ");
            return Err(format!("several columns could be the same thing: {all}. {}", self.help()));
        }
        Ok(found.pop())
    }

    fn sextractor(&self, a: &str, b: &str, ends: &[&str]) -> Result<Option<Place>, String> {
        for end in ends {
            for way in SEXTRACTOR {
                let (a, b) = (format!("{a}{way}_{end}"), format!("{b}{way}_{end}"));
                if let Some(columns) = self.find(&a)?.zip(self.find(&b)?) {
                    return Ok(Some(Place { pixels: *end == "IMAGE", columns, way: Some(way) }));
                }
            }
        }
        Ok(None)
    }

    /// Where the position is. Sky first, and then pixels.
    fn position(&self, given: &Given) -> Result<Option<Place>, String> {
        for (a, b, pixels) in [("ra", "dec", false), ("x", "y", true)] {
            if let (Some(a), Some(b)) = (given.get(a), given.get(b)) {
                let way =
                    |n: &str| SEXTRACTOR.iter().find(|w| n.to_ascii_uppercase().contains(&format!("{w}_"))).copied();
                let columns = (self.named(&a.1)?, self.named(&b.1)?);
                let ours = ["ALPHA", "X"].iter().any(|s| a.1.to_ascii_uppercase().starts_with(s)) && a.1.contains('_');
                return Ok(Some(Place { pixels, columns, way: way(&a.1).filter(|_| ours) }));
            }
        }
        let theirs = self.sextractor("ALPHA", "DELTA", &["J2000", "SKY"])?;
        match (theirs, self.only(SKY)?) {
            (Some(_), Some((a, _))) => {
                return Err(format!(
                    "there is a position of SExtractor and another one ({}). {}",
                    self.columns[a].name,
                    self.help()
                ));
            }
            (Some(p), None) => return Ok(Some(p)),
            (None, Some(columns)) => return Ok(Some(Place { pixels: false, columns, way: None })),
            (None, None) => {}
        }
        self.pixels()
    }

    fn pixels(&self) -> Result<Option<Place>, String> {
        if let Some(p) = self.sextractor("X", "Y", &["IMAGE"])? {
            return Ok(Some(p));
        }
        Ok(self.only(PIXEL)?.map(|columns| Place { pixels: true, columns, way: None }))
    }

    /// The unit that the table gives, or the end of the name.
    fn unit(&self, i: usize) -> Result<Option<Unit>, String> {
        let c = &self.columns[i];
        if !c.unit.is_empty() {
            let known = Unit::named(&c.unit);
            return known.map(Some).ok_or_else(|| {
                format!(
                    "{} is in {:?}, and Astrocrab reads errors in deg, arcsec, mas or pixel. Leave it out with \
                     `--columns error=none`: they will count as {DEFAULT_ERROR}\"",
                    c.name,
                    clean(&c.unit)
                )
            });
        }
        Ok(c.name.rsplit_once('_').and_then(|x| Unit::named(x.1)))
    }

    /// Columns that hold the whole error, with or without its unit at the end of the name.
    fn single_errors(&self) -> impl Iterator<Item = usize> {
        self.columns.iter().enumerate().filter_map(|(i, c)| {
            let name = c.name.to_ascii_uppercase();
            let base = name.rsplit_once('_').filter(|x| Unit::named(x.1).is_some()).map_or(name.as_str(), |x| x.0);
            ERRORS.contains(&base).then_some(i)
        })
    }

    /// Whether the error is that of a centroid: only who measures on the pixels gives it in pixels.
    fn of_a_centroid(&self, at: Place, used: &Spread) -> bool {
        at.way.is_some()
            || used.unit == Unit::Pixel
            || self.single_errors().any(|i| matches!(self.unit(i), Ok(Some(Unit::Pixel))))
    }

    fn errors(&self, given: &Given, at: Place) -> Result<Option<Spread>, String> {
        let unknown = |i: usize| {
            let n = clean(&self.columns[i].name);
            format!(
                "nobody says the unit of {n}, and a wrong one would make everything match, or nothing. Say it with \
                 `--columns error={n}:arcsec` (or deg, mas, pixel), or leave it out with `--columns error=none`"
            )
        };
        if let Some((_, name, unit)) = given.get("error") {
            if name.eq_ignore_ascii_case("none") {
                return Ok(None);
            }
            let i = self.named(name)?;
            let unit = match unit {
                Some(u) => *u,
                None => self.unit(i)?.ok_or_else(|| unknown(i))?,
            };
            return Ok(Some(Spread { columns: vec![i], unit, squared: false, assumed: false }));
        }
        if let Some(way) = at.way {
            for (end, unit) in [("WORLD", Unit::Degree), ("IMAGE", Unit::Pixel)] {
                for (a, b, squared) in [("A", "B", false), ("X2", "Y2", true)] {
                    let both = [a, b].map(|x| self.find(&format!("ERR{x}{way}_{end}")));
                    let [a, b] = both;
                    let columns: Vec<usize> = a?.into_iter().chain(b?).collect();
                    // An axis alone could be the short one.
                    if columns.len() == 2
                        || (columns.len() == 1 && !squared && self.columns[columns[0]].name.contains("ERRA"))
                    {
                        for i in &columns {
                            let u = self.columns[*i].unit.trim_end_matches("**2");
                            if !u.is_empty() && Unit::named(u) != Some(unit) {
                                return Err(unknown(*i));
                            }
                        }
                        return Ok(Some(Spread { columns, unit, squared, assumed: false }));
                    }
                }
            }
            return Ok(None);
        }
        let mut found: Vec<(Vec<usize>, Option<Unit>)> = vec![];
        for i in self.single_errors() {
            found.push((vec![i], self.unit(i)?));
        }
        for ends in ["", "_ARCSEC", "_DEG", "_MAS"] {
            for (a, b) in SKY_ERRORS {
                if let Some((a, b)) = self.find(&format!("{a}{ends}"))?.zip(self.find(&format!("{b}{ends}"))?) {
                    if self.unit(a)? != self.unit(b)? {
                        return Err(unknown(b));
                    }
                    found.push((vec![a, b], self.unit(a)?));
                }
            }
        }
        if found.is_empty()
            && let Some((a, b)) = self.only(PIXEL_ERRORS)?
        {
            // The error of a pixel is in pixels, unless somebody says otherwise.
            found.push((vec![a, b], Some(self.unit(a)?.unwrap_or(Unit::Pixel))));
        }
        // The same error, also in pixels, as `detect` writes it: the angle needs no image.
        if found.iter().any(|x| x.1 != Some(Unit::Pixel)) {
            found.retain(|x| x.1 != Some(Unit::Pixel));
        }
        if found.len() > 1 {
            let all = found.iter().flat_map(|x| &x.0).map(|i| clean(&self.columns[*i].name)).collect::<Vec<_>>();
            return Err(format!("several columns could be the position error: {}. {}", all.join(", "), self.help()));
        }
        let Some((columns, unit)) = found.pop() else { return Ok(None) };
        // The name that Astrocrab itself uses, always in arcseconds.
        let ours = self.columns[columns[0]].name.eq_ignore_ascii_case("error");
        match unit {
            Some(unit) => Ok(Some(Spread { columns, unit, squared: false, assumed: false })),
            None if ours => Ok(Some(Spread { columns, unit: Unit::Arcsec, squared: false, assumed: true })),
            None => Err(unknown(columns[0])),
        }
    }

    fn column(&self, i: usize) -> Result<Vec<String>, String> {
        let name = &self.columns[i].name;
        match &self.cells {
            Cells::Text(rows) => Ok(rows.iter().map(|r| r[i].clone()).collect()),
            Cells::Fits(read) => read(name).map_err(|e| format!("column {name}: {e}")),
        }
    }

    fn list(&self, given: &Given, image: Option<&fits::Image>) -> Result<List, String> {
        let names = |v: &[usize]| v.iter().map(|i| clean(&self.columns[*i].name)).collect::<Vec<_>>().join(", ");
        let at = self
            .position(given)?
            .ok_or_else(|| format!("no column is clearly a position ({}). {}", self.format, self.help()))?;
        let both = [at.columns.0, at.columns.1];
        if at.pixels && image.is_none() {
            return Err(format!(
                "its positions are pixels ({}): say of which image, with `--image photo.fits`",
                names(&both)
            ));
        }
        for i in both {
            let unit = &self.columns[i].unit;
            let written = ["h:m:s", "hms", "d:m:s", "dms", "\"h:m:s\"", "\"d:m:s\""];
            let good = unit.is_empty()
                || match Unit::named(unit) {
                    Some(Unit::Pixel) => at.pixels,
                    Some(Unit::Degree) => !at.pixels,
                    _ => !at.pixels && written.contains(&unit.to_ascii_lowercase().as_str()),
                };
            if !good {
                let need = if at.pixels { "pixels" } else { "degrees" };
                return Err(format!("{} is in {:?}, and it must be in {need}", names(&[i]), clean(unit)));
            }
        }
        let theirs = at.way.is_some();
        let mut told = vec![];
        let place = if at.pixels { "pixels, the first one being 1,1" } else { "degrees, or hours if written 12:34:56" };
        told.push(format!("position from {} ({place})", names(&both)));
        if !at.pixels && image.is_some() {
            told.push("the image only gives the date: the table has its own sky positions".into());
        }
        let scale = image.map(|i| i.summary().arcsec_per_pixel);
        let mut spread = self.errors(given, at)?;
        if spread.as_ref().is_some_and(|s| s.unit == Unit::Pixel) && scale.is_none() {
            let s = spread.take().map(|s| names(&s.columns)).unwrap_or_default();
            told.push(format!("{s} not used: it is in pixels, and without --image their size is not known"));
        }
        let centroid = spread.as_ref().is_some_and(|s| self.of_a_centroid(at, s));
        told.push(match &spread {
            Some(s) => format!(
                "error from {} ({}{}{}){}",
                names(&s.columns),
                if s.columns.len() > 1 { "the larger one, in " } else { "in " },
                s.unit.words(),
                if s.squared {
                    ", squared"
                } else if s.assumed {
                    ", as Astrocrab writes it; if not, --columns error=NAME:UNIT"
                } else {
                    ""
                },
                if centroid { format!(", plus {PLACING}\" for the placing of the image") } else { String::new() }
            ),
            None => format!("no position errors: {DEFAULT_ERROR}\" for all"),
        });
        let id = self.identifier(given)?;
        told.push(match id.as_slice() {
            [] => "no identifier: only the number of the row".into(),
            v => format!("identifier from {}", names(v)),
        });
        let flags = match given.get("flags") {
            Some((_, n, _)) => Some(self.named(n)?),
            None => self.find("FLAGS")?,
        };
        if let Some(f) = flags {
            told.push(format!("flags from {}", names(&[f])));
        }
        let read = |v: &[usize]| v.iter().map(|i| self.column(*i)).collect::<Result<Vec<_>, _>>();
        let (first, second) = (self.column(both[0])?, self.column(both[1])?);
        let errors = read(spread.as_ref().map_or(&[], |s| &s.columns))?;
        let (ids, flags) = (read(&id)?, read(flags.as_slice())?);
        // Only to show them.
        let pixels = if at.pixels { None } else { self.pixels().ok().flatten() };
        let pixels = read(&pixels.map_or(vec![], |p| vec![p.columns.0, p.columns.1])).unwrap_or_default();
        // The same columns as in the list without a header. Only in text: in a catalogue they mean anything.
        let plain = self.format.contains("with a header");
        let maybe = |n: &str| if plain { self.find(n) } else { Ok(None) };
        let (dates, places) = (maybe("DATE")?, maybe("OBSERVATORY")?);
        let (dates, places) = (read(dates.as_slice())?, read(places.as_slice())?);
        if spread.as_ref().is_some_and(|s| s.assumed) {
            let largest = errors[0].iter().filter_map(|e| e.parse::<f64>().ok()).fold(0.0, f64::max);
            if largest > 0.0 && largest < IMPOSSIBLE_ERROR {
                return Err(format!(
                    "the errors would all be under {IMPOSSIBLE_ERROR}\", which nobody measures: they must be in degrees. \
                     If so, `--columns error={}:deg`",
                    names(&spread.iter().flat_map(|s| s.columns.clone()).collect::<Vec<_>>())
                ));
            }
        }
        let mut out = List { told, ..List::default() };
        let mut without_error = 0;
        for i in 0..first.len() {
            let row = i + 1;
            let wrong = |e: String| format!("row {row}: {e}");
            let name = ids.iter().map(|v| clean(&v[i])).filter(|x| !blank(x)).collect::<Vec<_>>().join("/");
            let name = if name.is_empty() { format!("row {row}") } else { name };
            let mut drop = |reason: String| out.unusable.push(Unusable { row, name: name.clone(), reason });
            let (a, b) = (&first[i], &second[i]);
            // Zeros in both are how some programs say that there is none.
            if blank(a) || blank(b) || (a.parse() == Ok(0.0) && b.parse() == Ok(0.0)) {
                drop("it has no position".into());
                continue;
            }
            let number = |s: &str| s.parse::<f64>().map_err(|_| wrong(format!("not a number: {:?}", clean(s))));
            let (pos, x, y) = match image.filter(|_| at.pixels) {
                Some(image) => {
                    let (x, y) = (number(a)?, number(b)?);
                    match image.at(x, y) {
                        Ok(p) => (p, Some(x), Some(y)),
                        Err(e) => {
                            drop(e);
                            continue;
                        }
                    }
                }
                None => {
                    let pixel =
                        |k: usize| pixels.get(k).and_then(|v| v[i].parse().ok()).filter(|x: &f64| x.is_finite());
                    (Position::parse(a, b).map_err(wrong)?, pixel(0), pixel(1))
                }
            };
            let mut error = f64::NAN;
            for v in &errors {
                if !blank(&v[i]) {
                    error = error.max(number(&v[i])?);
                }
            }
            let error = match &spread {
                Some(s) if error >= 0.0 => {
                    let error = if s.squared { error.sqrt() } else { error };
                    let factor = match s.unit {
                        Unit::Degree => 3600.0,
                        Unit::Arcsec => 1.0,
                        Unit::Mas => 1e-3,
                        Unit::Pixel => scale.unwrap_or(1.0),
                    };
                    if centroid { (error * factor).hypot(PLACING) } else { (error * factor).max(LEAST_ERROR) }
                }
                Some(_) => {
                    without_error += 1;
                    DEFAULT_ERROR
                }
                None => DEFAULT_ERROR,
            };
            if error > LARGEST_ERROR {
                drop(format!("its position error is over {LARGEST_ERROR}\""));
                continue;
            }
            let given = |v: &[Vec<String>]| v.first().map(|v| v[i].clone()).filter(|x| !blank(x));
            let date = given(&dates).map(|d| d.parse().map_err(|_| wrong(format!("invalid date {:?}", clean(&d)))));
            let place = given(&places).map(|o| o.parse().map_err(wrong));
            out.when.push((date.transpose()?, place.transpose()?));
            let flags = flags.first().map_or(vec![], |v| warnings(&v[i], theirs));
            // Six decimals are a few thousandths of an arcsecond at most.
            let error = (error * 1e6).round() / 1e6;
            out.detections.push(Detection { row, name, x, y, pos, error, flags });
        }
        if let (true, Some(u)) = (out.detections.is_empty(), out.unusable.first()) {
            return Err(format!("none of its {} rows can be used. Row {}: {}", first.len(), u.row, u.reason));
        }
        if without_error > 0 {
            out.told.push(format!("{without_error} rows have no position error: {DEFAULT_ERROR}\" for them"));
        }
        out.told.insert(0, format!("{}, {} rows", self.format, first.len()));
        Ok(out)
    }

    fn identifier(&self, given: &Given) -> Result<Vec<usize>, String> {
        if let Some((_, n, _)) = given.get("id") {
            return Ok(vec![self.named(n)?]);
        }
        // Gnuastro numbers the clumps inside each object.
        if let Some((a, b)) = self.pair(("HOST_OBJ_ID", "ID_IN_HOST_OBJ"))? {
            return Ok(vec![a, b]);
        }
        for n in NAMES {
            if let Some(i) = self.find(n)? {
                return Ok(vec![i]);
            }
        }
        Ok(vec![])
    }
}

fn blank(cell: &str) -> bool {
    matches!(
        cell.trim().to_ascii_lowercase().as_str(),
        "" | "nan" | "-nan" | "null" | "none" | "n/a" | "--" | "inf" | "-inf"
    )
}

/// `FLAGS` of SExtractor adds powers of two; its manual gives the meaning of each one. Anything else is already words.
fn warnings(cell: &str, sextractor: bool) -> Vec<String> {
    const BITS: [&str; 8] = [
        "neighbours",
        "blended",
        "saturated",
        "at-the-edge",
        "aperture-incomplete",
        "isophote-incomplete",
        "deblending-overflow",
        "extraction-overflow",
    ];
    match cell.trim().parse::<u32>() {
        Ok(0) => vec![],
        Ok(n) if sextractor && n < 256 => {
            (0..8).filter(|b| n >> b & 1 == 1).map(|b| BITS[b as usize].to_string()).collect()
        }
        Ok(n) => vec![format!("flags={n}")],
        Err(_) if blank(cell) => vec![],
        Err(_) => cell.split([' ', ';', '|', ',']).map(clean).filter(|x| !x.is_empty()).collect(),
    }
}
