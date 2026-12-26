//! One process per measurement: `readers-harness ENGINE FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE] [DUMP]`.
//!
//! ENGINE: crabfits | fitsio-pure | fits-well | fitsrs
//! OP: header | full | center      DTYPE: f32 | f64     HDU: 0-based      THREADS: 0 = the library's default
//!
//! Each repetition opens the file, finds the HDU, reads the pixels into a NEW vector and drops the file, so the numbers
//! are "open + read", with the library already loaded and warm. The result of the last repetition is summed (outside the
//! timing) so that nothing can stay lazy, and written raw (little endian) to DUMP if given. One JSON line goes to stdout.
use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::ops::Range;
use std::time::Instant;

struct Args {
    engine: String,
    file: String,
    hdu: usize,
    op: String,
    f64: bool,
    reps: usize,
    warmup: usize,
    threads: usize,
    plane: Option<usize>,
}

enum Pix {
    F32(Vec<f32>),
    F64(Vec<f64>),
    None,
}

struct Got {
    nx: usize,
    ny: usize,
    bitpix: i64,
    pix: Pix,
    /// false when the library had no way to read a part and the harness cut the crop from the whole image
    native_region: bool,
}

const CROP: usize = 256;

fn crop_box(nx: usize, ny: usize) -> (Range<usize>, Range<usize>) {
    let (w, h) = (CROP.min(nx), CROP.min(ny));
    let (x0, y0) = ((nx - w) / 2, (ny - h) / 2);
    (x0..x0 + w, y0..y0 + h)
}

fn cut<T: Copy>(all: &[T], nx: usize, ny: usize) -> Vec<T> {
    let (xr, yr) = crop_box(nx, ny);
    let mut out = Vec::with_capacity(xr.len() * yr.len());
    for y in yr {
        out.extend_from_slice(&all[y * nx + xr.start..y * nx + xr.end]);
    }
    out
}

// ------------------------------------------------------------------ crabfits
fn crab(a: &Args) -> Result<Got, String> {
    let e = |e: crabfits::Error| e.to_string();
    let mut fits = crabfits::open(&a.file).map_err(e)?;
    if a.threads > 0 {
        fits = fits.threads(a.threads);
    }
    let image = fits.image(a.hdu).map_err(e)?;
    let shape = image.shape().to_vec();
    let (nx, ny) = (shape[0], *shape.get(1).unwrap_or(&1));
    let h = &fits.parts()[a.hdu].header;
    let bitpix = h.int("ZBITPIX").map_err(e)?.or(h.int("BITPIX").map_err(e)?).unwrap_or(0);
    if a.op == "header" {
        return Ok(Got { nx, ny, bitpix, pix: Pix::None, native_region: true });
    }
    let mut ranges: Vec<Range<usize>> = shape.iter().map(|n| 0..*n).collect();
    if a.op == "center" {
        let (xr, yr) = crop_box(nx, ny);
        ranges[0] = xr;
        ranges[1] = yr;
    }
    if shape.len() > 2 {
        for (i, r) in ranges.iter_mut().enumerate().skip(2) {
            *r = if i == 2 { a.plane.unwrap_or(0)..a.plane.unwrap_or(0) + 1 } else { 0..1 };
        }
    }
    let pix = if a.f64 { Pix::F64(image.region::<f64>(&ranges).map_err(e)?) } else { Pix::F32(image.region::<f32>(&ranges).map_err(e)?) };
    Ok(Got { nx, ny, bitpix, pix, native_region: true })
}

// --------------------------------------------------------------- fitsio-pure
fn pure(a: &Args) -> Result<Got, String> {
    use fitsio_pure::hdu::HduInfo;
    use fitsio_pure::image::{Blank, Region, read_physical};
    let e = |e: fitsio_pure::Error| format!("{e:?}");
    let mut bytes = std::fs::read(&a.file).map_err(|e| e.to_string())?;
    if fitsio_pure::gzip::is_gzip(&bytes) {
        bytes = fitsio_pure::gzip::decompress(&bytes).map_err(e)?;
    }
    let fits = fitsio_pure::hdu::parse_fits(&bytes).map_err(e)?;
    let hdu = fits.get(a.hdu).ok_or("no such HDU")?;
    let dims = match &hdu.info {
        HduInfo::Image { .. } | HduInfo::Primary { .. } | HduInfo::CompressedImage { .. } => fitsio_pure::image::image_dimensions(hdu).map_err(e)?,
        _ => return Err("not an image HDU".into()),
    };
    let (nx, ny) = (dims[0], *dims.get(1).unwrap_or(&1));
    let bitpix = fitsio_pure::image::equivalent_bitpix(hdu).unwrap_or(0);
    if a.op == "header" {
        return Ok(Got { nx, ny, bitpix, pix: Pix::None, native_region: true });
    }
    let plane = a.plane.unwrap_or(0);
    let region = if a.op == "center" {
        let (xr, yr) = crop_box(nx, ny);
        let mut b = vec![xr, yr];
        for (i, n) in dims.iter().enumerate().skip(2) {
            b.push(if i == 2 { plane..plane + 1 } else { 0..*n.min(&1) });
        }
        Region::Box(b)
    } else if dims.len() > 2 {
        Region::Plane(plane)
    } else {
        Region::Whole
    };
    let pix = if a.f64 { Pix::F64(read_physical::<f64>(&bytes, hdu, &region, Blank::Nan).map_err(e)?) } else { Pix::F32(read_physical::<f32>(&bytes, hdu, &region, Blank::Nan).map_err(e)?) };
    Ok(Got { nx, ny, bitpix, pix, native_region: true })
}

// ----------------------------------------------------------------- fits-well
fn well(a: &Args) -> Result<Got, String> {
    use fits_well::FitsReader;
    let e = |e: fits_well::FitsError| format!("{e:?}");
    let mut magic = [0u8; 2];
    File::open(&a.file).and_then(|mut f| f.read_exact(&mut magic)).map_err(|e| e.to_string())?;
    if magic == [0x1f, 0x8b] {
        return Err("unsupported: the library reads no .fits.gz (its documentation says to inflate first)".into());
    }
    let mut reader = FitsReader::open(File::open(&a.file).map_err(|e| e.to_string())?).map_err(e)?;
    let mut image = reader.image(a.hdu).map_err(e)?;
    let md = image.metadata();
    let shape: Vec<usize> = md.shape.to_vec();
    use fits_well::image::Bitpix;
    let bitpix: i64 = match md.bitpix { Bitpix::U8 => 8, Bitpix::I16 => 16, Bitpix::I32 => 32, Bitpix::I64 => 64, Bitpix::F32 => -32, Bitpix::F64 => -64 };
    let (nx, ny) = (shape[0], *shape.get(1).unwrap_or(&1));
    if a.op == "header" {
        return Ok(Got { nx, ny, bitpix, pix: Pix::None, native_region: true });
    }
    let mut ranges: Vec<Range<usize>> = shape.iter().map(|n| 0..*n).collect();
    if a.op == "center" {
        let (xr, yr) = crop_box(nx, ny);
        ranges[0] = xr;
        ranges[1] = yr;
    }
    for (i, r) in ranges.iter_mut().enumerate().skip(2) {
        *r = if i == 2 { a.plane.unwrap_or(0)..a.plane.unwrap_or(0) + 1 } else { 0..1 };
    }
    let pix = if a.f64 {
        let mut out: Vec<f64> = Vec::new();
        image.physical_into(&ranges[..], &mut out).map_err(e)?;
        Pix::F64(out)
    } else {
        let mut out: Vec<f32> = Vec::new();
        image.physical_into(&ranges[..], &mut out).map_err(e)?;
        Pix::F32(out)
    };
    Ok(Got { nx, ny, bitpix, pix, native_region: true })
}

// -------------------------------------------------------------------- fitsrs
/// fitsrs gives the stored numbers (no BSCALE, BZERO or BLANK). The harness only changes their type; a file whose
/// header asks for more is reported as unsupported for the physical read, not "corrected" here.
fn rs(a: &Args) -> Result<Got, String> {
    use fitsrs::hdu::data::bintable::data::BinaryTableData;
    use fitsrs::hdu::data::bintable::tile_compressed::pixels::Pixels as TcPixels;
    use fitsrs::{Fits, HDU, Pixels};
    let mut magic = [0u8; 2];
    File::open(&a.file).and_then(|mut f| f.read_exact(&mut magic)).map_err(|e| e.to_string())?;
    if magic == [0x1f, 0x8b] {
        return Err("unsupported: no .fits.gz in the API used (the gz module exists but the plain reader needs a seekable file)".into());
    }
    let mut list = Fits::from_reader(BufReader::new(File::open(&a.file).map_err(|e| e.to_string())?));
    let mut i = 0;
    macro_rules! conv {
        ($it:expr, $nx:expr, $ny:expr, $bitpix:expr, $bs:expr, $bz:expr, $blank:expr) => {{
            let (nx, ny): (usize, usize) = ($nx, $ny);
            if a.op == "header" {
                return Ok(Got { nx, ny, bitpix: $bitpix, pix: Pix::None, native_region: false });
            }
            if $bs != 1.0 || $bz != 0.0 || $blank {
                return Err(format!("unsupported: the library returns stored numbers only (BSCALE={}, BZERO={}, BLANK={})", $bs, $bz, $blank));
            }
            let pix = if a.f64 { Pix::F64($it.map(|v| v as f64).collect()) } else { Pix::F32($it.map(|v| v as f32).collect()) };
            let pix = if a.op == "center" {
                match pix {
                    Pix::F32(v) => Pix::F32(cut(&v, nx, ny)),
                    Pix::F64(v) => Pix::F64(cut(&v, nx, ny)),
                    p => p,
                }
            } else {
                pix
            };
            return Ok(Got { nx, ny, bitpix: $bitpix, pix, native_region: false });
        }};
    }
    macro_rules! pixels {
        ($P:ident, $px:expr, $nx:expr, $ny:expr, $bitpix:expr, $bs:expr, $bz:expr, $bl:expr) => {
            match $px {
                $P::U8(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
                $P::I16(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
                $P::I32(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
                $P::I64(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
                $P::F32(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
                $P::F64(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
            }
        };
    }
    macro_rules! pixels_tc {
        ($P:ident, $px:expr, $nx:expr, $ny:expr, $bitpix:expr, $bs:expr, $bz:expr, $bl:expr) => {
            match $px {
                $P::U8(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
                $P::I16(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
                $P::I32(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
                $P::F32(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
                $P::F64(it) => conv!(it, $nx, $ny, $bitpix, $bs, $bz, $bl),
            }
        };
    }
    while let Some(next) = list.next() {
        let hdu = next.map_err(|e| format!("{e:?}"))?;
        if i != a.hdu {
            i += 1;
            continue;
        }
        macro_rules! head {
            ($h:expr) => {{
                let h = $h.get_header();
                let bs = h.get_parsed::<f64>("BSCALE").ok().unwrap_or(1.0);
                let bz = h.get_parsed::<f64>("BZERO").ok().unwrap_or(0.0);
                let bl = h.get_parsed::<i64>("BLANK").ok().is_some();
                (bs, bz, bl)
            }};
        }
        match hdu {
            HDU::Primary(h) | HDU::XImage(h) => {
                let (bs, bz, bl) = head!(h);
                let axes = h.get_header().get_xtension().get_naxis().to_vec();
                let bitpix = h.get_header().get_xtension().get_bitpix() as i64;
                if axes.len() < 2 {
                    return Err("not a 2-D image".into());
                }
                let (nx, ny) = (axes[0] as usize, axes[1] as usize);
                if axes.len() > 2 && a.op != "header" {
                    return Err("unsupported: a cube would need the harness to seek planes; not done for this library".into());
                }
                let data = list.get_data(&h);
                pixels!(Pixels, data.pixels(), nx, ny, bitpix, bs, bz, bl)
            }
            HDU::XBinaryTable(h) => {
                let hd = h.get_header();
                if hd.get_parsed::<bool>("ZIMAGE").ok() != Some(true) {
                    return Err("not an image HDU".into());
                }
                let nx = hd.get_parsed::<u32>("ZNAXIS1").ok().ok_or("no ZNAXIS1")? as usize;
                let ny = hd.get_parsed::<u32>("ZNAXIS2").ok().ok_or("no ZNAXIS2")? as usize;
                let bitpix = hd.get_parsed::<i64>("ZBITPIX").ok().unwrap_or(0);
                let (bs, bz, bl) = {
                    let bs = hd.get_parsed::<f64>("BSCALE").ok().unwrap_or(1.0);
                    let bz = hd.get_parsed::<f64>("BZERO").ok().unwrap_or(0.0);
                    let bl = hd.get_parsed::<i64>("ZBLANK").ok().is_some() || hd.get_parsed::<i64>("BLANK").ok().is_some();
                    (bs, bz, bl)
                };
                if a.op == "header" {
                    return Ok(Got { nx, ny, bitpix, pix: Pix::None, native_region: false });
                }
                match list.get_data(&h) {
                    BinaryTableData::TileCompressed(px) => pixels_tc!(TcPixels, px, nx, ny, bitpix, bs, bz, bl),
                    _ => return Err("compressed HDU not read as tiles".into()),
                }
            }
            _ => return Err("not an image HDU".into()),
        }
    }
    let _ = Cursor::new(Vec::<u8>::new());
    Err("no such HDU".into())
}

// --------------------------------------------------------------------- main
fn run_once(a: &Args) -> Result<Got, String> {
    match a.engine.as_str() {
        "crabfits" => crab(a),
        "fitsio-pure" => pure(a),
        "fits-well" => well(a),
        "fitsrs" => rs(a),
        e => Err(format!("unknown engine {e}")),
    }
}

fn sum_of(p: &Pix) -> (f64, usize, usize) {
    // sum of finite values, count of NaN, count
    let (mut s, mut nan, mut n) = (0.0f64, 0usize, 0usize);
    match p {
        Pix::F32(v) => v.iter().for_each(|x| {
            n += 1;
            if x.is_nan() { nan += 1 } else if x.is_finite() { s += *x as f64 }
        }),
        Pix::F64(v) => v.iter().for_each(|x| {
            n += 1;
            if x.is_nan() { nan += 1 } else if x.is_finite() { s += *x }
        }),
        Pix::None => {}
    }
    (s, nan, n)
}

fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "'").replace('\n', " "))
}

/// `check`: DATASUM and CHECKSUM of one HDU, as `crabfits::Fits::check` gives them (what `astrocrab doctor` reports).
fn check_run(a: &Args) {
    let mut times = vec![];
    let mut last = String::new();
    for i in 0..a.warmup + a.reps {
        let t = Instant::now();
        let r = crabfits::open(&a.file).and_then(|f| { let f = if a.threads > 0 { f.threads(a.threads) } else { f }; f.check(a.hdu) });
        let dt = t.elapsed().as_nanos();
        match r {
            Ok(c) => last = format!("\"data\":\"{:?}\",\"whole\":\"{:?}\"", c.data, c.whole),
            Err(e) => { println!("{{\"engine\":\"crabfits\",\"status\":\"error\",\"op\":\"check\",\"msg\":{},\"times_ns\":[]}}", json_str(&e.to_string())); return; }
        }
        if i >= a.warmup { times.push(dt); }
    }
    println!("{{\"engine\":\"crabfits\",\"status\":\"ok\",\"op\":\"check\",{},\"times_ns\":{:?}}}", last, times);
}

/// `readers-harness date TEXT...`: does fits-well read this text as a FITS date? (the one reader here with a public date parser)
fn date_run(texts: &[String]) {
    for t in texts {
        match t.parse::<fits_well::time::Datetime>() {
            Ok(d) => println!("{{\"engine\":\"fits-well\",\"text\":{},\"ok\":true,\"parsed\":{}}}", json_str(t), json_str(&format!("{d:?}"))),
            Err(e) => println!("{{\"engine\":\"fits-well\",\"text\":{},\"ok\":false,\"parsed\":{}}}", json_str(t), json_str(&format!("{e:?}"))),
        }
    }
}

fn main() {
    let v: Vec<String> = std::env::args().collect();
    if v.get(1).map(String::as_str) == Some("date") {
        return date_run(&v[2..]);
    }
    if v.len() < 9 {
        eprintln!("usage: readers-harness ENGINE FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE|-] [DUMP]");
        std::process::exit(2);
    }
    let a = Args {
        engine: v[1].clone(),
        file: v[2].clone(),
        hdu: v[3].parse().unwrap(),
        op: v[4].clone(),
        f64: v[5] == "f64",
        reps: v[6].parse().unwrap(),
        warmup: v[7].parse().unwrap(),
        threads: v[8].parse().unwrap(),
        plane: v.get(9).and_then(|p| p.parse().ok()),
    };
    let dump = v.get(10);
    if a.op == "check" {
        return check_run(&a);
    }
    let mut times = vec![];
    let mut last: Option<Result<Got, String>> = None;
    // READERS_DROP=1: the previous result is released BEFORE the next read starts (default: it stays alive until the
    // next read has finished, like the C and Python runners, so the allocator cannot reuse it).
    let drop_previous = std::env::var("READERS_DROP").is_ok_and(|v| v == "1");
    for i in 0..a.warmup + a.reps {
        if drop_previous {
            last = None;
        }
        let t = Instant::now();
        let r = std::panic::catch_unwind(|| run_once(&a)).unwrap_or_else(|_| Err("panic".into()));
        let dt = t.elapsed().as_nanos();
        let failed = r.is_err();
        if i >= a.warmup {
            times.push(dt);
        }
        last = Some(r);
        if failed {
            break;
        }
    }
    let version = match a.engine.as_str() {
        "crabfits" => "crabfits 0.1.0 (path)",
        "fitsio-pure" => "fitsio-pure 0.31.3",
        "fits-well" => "fits-well 0.5.0",
        _ => "fitsrs 0.4.1",
    };
    match last.unwrap() {
        Ok(g) => {
            let (s, nan, n) = sum_of(&g.pix);
            if let (Some(path), true) = (dump, a.op != "header") {
                let bytes: Vec<u8> = match &g.pix {
                    Pix::F32(v) => v.iter().flat_map(|x| x.to_le_bytes()).collect(),
                    Pix::F64(v) => v.iter().flat_map(|x| x.to_le_bytes()).collect(),
                    Pix::None => vec![],
                };
                std::fs::write(path, bytes).unwrap();
            }
            println!(
                "{{\"engine\":\"{}\",\"version\":\"{}\",\"status\":\"ok\",\"op\":\"{}\",\"nx\":{},\"ny\":{},\"bitpix\":{},\"n\":{},\"nan\":{},\"sum\":{:e},\"native_region\":{},\"times_ns\":{:?}}}",
                a.engine, version, a.op, g.nx, g.ny, g.bitpix, n, nan, s, g.native_region, times
            );
        }
        Err(m) => {
            let status = if m.starts_with("unsupported") { "unsupported" } else { "error" };
            println!("{{\"engine\":\"{}\",\"version\":\"{}\",\"status\":\"{}\",\"op\":\"{}\",\"msg\":{},\"times_ns\":[]}}", a.engine, version, status, a.op, json_str(&m));
        }
    }
}
