//! Against files written by CFITSIO and Astropy (`scripts/crabfits-samples.py` makes them).
use crabfits::{Check, Content, Error, Fits, Kind, Numbers, Pixel, open};
use std::path::PathBuf;

const PACKED: [&str; 19] = [
    "rice_u8",
    "rice_i16",
    "rice_u16_tiles",
    "rice_i32",
    "rice_noise",
    "rice_f32_dither1",
    "rice_f32_dither2",
    "rice_f64_plain",
    "rice_cube",
    "gzip1_i16",
    "gzip2_i32",
    "gzip2_f32_exact",
    "plio_mask",
    "hcompress_i16",
    "hcompress_i32",
    "hcompress_f32",
    "hcompress_lossy_sharp",
    "hcompress_lossy_smooth",
    "nocompress_f32",
];

fn sample(name: &str) -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests/samples", &format!("{name}.fits")].iter().collect()
}

/// Exact, with NaN equal to NaN.
fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|x| if x.is_nan() { f64::NAN.to_bits() } else { x.to_bits() }).collect()
}

fn all_bits(v: &Numbers) -> Vec<u64> {
    match v {
        Numbers::U8(v) => v.iter().map(|x| *x as u64).collect(),
        Numbers::I16(v) => v.iter().map(|x| *x as u64).collect(),
        Numbers::U16(v) => v.iter().map(|x| *x as u64).collect(),
        Numbers::I32(v) => v.iter().map(|x| *x as u64).collect(),
        Numbers::F32(v) => bits(&v.iter().map(|x| *x as f64).collect::<Vec<_>>()),
        Numbers::F64(v) => bits(v),
        _ => panic!("no sample has this type"),
    }
}

#[test]
fn every_compression_gives_what_the_reference_gives() {
    for name in PACKED {
        let (packed, plain) = (open(sample(name)).unwrap(), open(sample(&format!("{name}.plain"))).unwrap());
        let (a, b) = (packed.image(1).unwrap(), plain.image(0).unwrap());
        assert!(a.is_compressed() && !b.is_compressed());
        assert_eq!((a.shape(), a.kind()), (b.shape(), b.kind()), "{name}");
        let (x, y) = (a.numbers().unwrap(), b.numbers().unwrap());
        assert_eq!(all_bits(&x), all_bits(&y), "{name}");
        let one = open(sample(name)).unwrap().threads(1);
        assert_eq!(all_bits(&one.image(1).unwrap().numbers().unwrap()), all_bits(&x), "{name} with one thread");
    }
}

#[test]
fn a_part_is_the_same_as_cutting_the_whole() {
    let mut seed = 12_345u64;
    let mut any = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % n
    };
    for name in PACKED.iter().map(|n| n.to_string()).chain(PACKED.iter().map(|n| format!("{n}.plain"))) {
        let f = open(sample(&name)).unwrap();
        let image = f.first_image().unwrap();
        let whole = image.read::<f64>().unwrap();
        let shape = image.shape().to_vec();
        for _ in 0..60 {
            let ranges: Vec<_> = shape
                .iter()
                .map(|n| {
                    let start = any(*n);
                    start..start + any(n - start + 1)
                })
                .collect();
            let mut expected = vec![];
            for (i, v) in whole.iter().enumerate() {
                let mut left = i;
                let inside = shape.iter().zip(&ranges).fold(true, |all, (n, r)| {
                    let at = left % n;
                    left /= n;
                    all && r.contains(&at)
                });
                if inside {
                    expected.push(*v);
                }
            }
            assert_eq!(bits(&image.region::<f64>(&ranges).unwrap()), bits(&expected), "{name} {ranges:?}");
        }
        assert!(image.region::<f64>(&vec![0..1; shape.len() + 1]).is_err());
        let mut beyond = vec![0..1; shape.len()];
        beyond[0] = 0..shape[0] + 1;
        assert!(image.region::<f64>(&beyond).is_err());
    }
}

#[test]
fn narrow_integer_window_only_requires_selected_pixels_to_fit() {
    let mut broken = vec![];
    for name in [
        "rice_i16",
        "rice_f32_dither2",
        "rice_f64_plain",
        "gzip1_i16",
        "gzip2_i32",
        "gzip2_f32_exact",
        "plio_mask",
        "hcompress_i16",
        "hcompress_i32",
        "hcompress_lossy_smooth",
    ] {
        let packed = open(sample(name)).unwrap();
        let image = packed.image(1).unwrap();
        let truth = open(sample(&format!("{name}.plain"))).unwrap().image(0).unwrap().read::<f64>().unwrap();
        let fits = |v: f64| (v as u8) as f64 == v;
        let window = truth.chunks_exact(image.shape()[0]).enumerate().find_map(|(y, row)| {
            let x = row.windows(2).position(|p| !fits(p[0]) && fits(p[1]))?;
            Some((x, y, row[x + 1] as u8))
        });
        let (x, y, wanted) = window.unwrap_or_else(|| panic!("no mixed pair in {name}"));
        assert!(image.region::<u8>(&[x..x + 2, y..y + 1]).is_err(), "{name}");
        if image.region::<u8>(&[x + 1..x + 2, y..y + 1]).ok() != Some(vec![wanted]) {
            broken.push(name);
        }
    }
    assert!(broken.is_empty(), "refused a pixel which fits in u8 in {broken:?}");
}

#[test]
fn linear_i16_preserves_every_code_the_blank_and_a_short_tail() {
    let mut file = header(&[
        "SIMPLE  =                    T",
        "BITPIX  =                   16",
        "NAXIS   =                    2",
        "NAXIS1  =                65539",
        "NAXIS2  =                    1",
        "BSCALE  =              -0.0031",
        "BZERO   =                 1.22",
        "BLANK   =                   -7",
    ]);
    let inputs = || (i16::MIN..=i16::MAX).chain([-7, 0, 7]);
    for v in inputs() {
        file.extend(v.to_be_bytes());
    }
    file.resize(file.len().next_multiple_of(2880), 0);
    let f = Fits::new(file).unwrap();
    let image = f.image(0).unwrap();
    let a = image.read::<f64>().unwrap();
    let b = image.read::<f32>().unwrap();
    for (i, v) in inputs().enumerate() {
        if v == -7 {
            assert!(a[i].is_nan() && b[i].is_nan());
        } else {
            let expected = f64::from(v) * -0.0031 + 1.22;
            assert_eq!(a[i].to_bits(), expected.to_bits());
            assert_eq!(b[i].to_bits(), (expected as f32).to_bits());
        }
    }
    assert!(image.read::<i32>().is_err());
}

#[test]
fn row_groups_on_a_plane_boundary_and_with_a_single_selected_row() {
    let mut file = header(&[
        "SIMPLE  =                    T",
        "BITPIX  =                   16",
        "NAXIS   =                    3",
        "NAXIS1  =                  317",
        "NAXIS2  =                  127",
        "NAXIS3  =                    5",
    ]);
    let value = |x: usize, y: usize, z: usize| (x + 71 * y + 1031 * z) as i16;
    for z in 0..5 {
        for y in 0..127 {
            for x in 0..317 {
                file.extend(value(x, y, z).to_be_bytes());
            }
        }
    }
    file.resize(file.len().next_multiple_of(2880), 0);
    let f = Fits::new(file).unwrap();
    let image = f.image(0).unwrap();
    for [xs, ys, zs] in
        [[5..316, 1..126, 1..5], [0..317, 119..127, 0..5], [4..167, 15..16, 0..4], [316..317, 126..127, 4..5]]
    {
        let mut got = vec![i16::MIN; xs.len() * ys.len() * zs.len()];
        image.region_into(&[xs.clone(), ys.clone(), zs.clone()], &mut got).unwrap();
        let mut rows = got.chunks_exact(xs.len());
        for z in zs {
            for y in ys.clone() {
                let expected: Vec<_> = xs.clone().map(|x| value(x, y, z)).collect();
                assert_eq!(rows.next().unwrap(), expected);
            }
        }
    }
}

#[test]
fn every_type_of_plain_image() {
    let f = open(sample("images")).unwrap();
    let kinds = [
        ("U1", Kind::U8, 0),
        ("I1", Kind::I8, 100),
        ("I2", Kind::I16, 100),
        ("U2", Kind::U16, 0),
        ("I4", Kind::I32, 100),
        ("U4", Kind::U32, 0),
        ("I8", Kind::I64, 100),
        ("U8", Kind::U64, 0),
        ("F4", Kind::F32, 100),
        ("F8", Kind::F64, 100),
    ];
    for (name, kind, less) in kinds {
        let i = f.image(f.find(name).unwrap()).unwrap();
        assert_eq!((i.kind(), i.shape()), (kind, &[7usize, 6, 5][..]), "{name}");
        let expected: Vec<i64> =
            (0..210).map(|v| v - less).map(|v| if name == "I1" { v as i8 as i64 } else { v }).collect();
        assert_eq!(i.read::<i64>().unwrap(), expected, "{name}");
        assert_eq!(i.read::<f32>().unwrap(), expected.iter().map(|v| *v as f32).collect::<Vec<_>>());
        // An integer that does not fit is refused, never cut.
        assert_eq!(i.read::<u16>().is_err(), less > 0, "{name}");
    }
    let scaled = f.image(f.find("scaled").unwrap()).unwrap();
    let v = scaled.read::<f32>().unwrap();
    assert!(v[0].is_nan() && v[1] == -99.0 * 0.25 + 3.0 && v[209] == 109.0 * 0.25 + 3.0);
    assert!(matches!(scaled.numbers().unwrap(), Numbers::F32(_)));
    assert!(matches!(scaled.read::<i32>(), Err(Error::Request(_))));

    let blank = f.image(f.find("blank").unwrap()).unwrap();
    assert!(blank.read::<f64>().unwrap()[1].is_nan() && blank.read::<i32>().is_err());
    assert_eq!(blank.blank(), Some(-99));
    let Numbers::I16(v) = blank.numbers().unwrap() else { panic!() };
    assert_eq!(v[..3], [-100, -99, -98]);
}

#[test]
fn every_type_of_column() {
    let f = open(sample("tables")).unwrap();
    let t = f.table(1).unwrap();
    assert_eq!((t.rows(), t.columns().len()), (20, 16));
    fn row<T: Pixel>(f: impl Fn(i64) -> T) -> Vec<T> {
        (0..20).map(f).collect()
    }
    assert_eq!(t.read::<u8>("byte").unwrap(), row(|i| i as u8));
    assert_eq!(t.read::<i8>("SIGNED").unwrap(), row(|i| (i - 10) as i8));
    let short = t.read::<f64>("SHORT").unwrap();
    assert!(short[0].is_nan() && short[1..] == row(|i| i as f64 * 1000.0 - 9000.0)[1..]);
    assert!(t.read::<i16>("SHORT").is_err(), "an empty cell is not a number");
    assert_eq!(t.read::<u16>("USHORT").unwrap(), row(|i| (i * 3000) as u16));
    assert_eq!(t.read::<i32>("INT").unwrap(), row(|i| (i * 100_000_000 - 1_000_000_000) as i32));
    assert_eq!(t.read::<u32>("UINT").unwrap(), row(|i| (i * 200_000_000) as u32));
    assert_eq!(t.read::<i64>("LONG").unwrap(), row(|i| i * 400_000_000_000_000_000 - 4_000_000_000_000_000_000));
    assert_eq!(t.read::<f32>("REAL").unwrap(), row(|i| i as f32 / 4.0));
    assert_eq!(t.column("REAL").unwrap().unit.as_deref(), Some("mag"));
    let double = t.read::<f64>("DOUBLE").unwrap();
    assert_eq!((double.len(), &double[57..]), (60, &[19.0 / 8.0, 19.0, -19.0][..]));
    assert_eq!(t.column("DOUBLE").unwrap().shape, [3, 1]);
    assert_eq!(t.read::<f32>("COMPLEX").unwrap()[36..], [18.0, 36.0, 19.0, 38.0]);
    assert_eq!(t.read::<f64>("SCALED").unwrap(), row(|i| i as f64 / 2.0 + 10.0));
    assert!(matches!(t.numbers("SCALED").unwrap(), Numbers::F32(_)));
    assert_eq!(t.text("NAME").unwrap()[11], "star 11");
    let good: Vec<_> = (0..20).map(|i| Some(i % 3 == 0)).collect();
    assert_eq!(t.flags("GOOD").unwrap(), good);
    let bits = t.flags("BITS").unwrap();
    assert!(bits.iter().enumerate().all(|(k, b)| *b == Some((k / 11) >> (k % 11 % 5) & 1 == 1)));
    for i in 0..20usize {
        assert_eq!(t.cell::<f32>("LIST", i).unwrap(), (0..i % 4).map(|k| (k + i) as f32).collect::<Vec<_>>());
        let words: Vec<_> = (0..i % 3).map(|k| k as i16 * 1000 - i as i16).collect();
        assert_eq!(t.cell::<i16>("LONGLIST", i).unwrap(), words);
    }
    assert_eq!(t.read_rows::<i32>("BYTE", 5..8).unwrap(), [5, 6, 7]);
    assert!(t.read_rows::<i32>("BYTE", 5..21).is_err() && t.cell::<i16>("LONGLIST", 20).is_err());
    assert!(t.read::<f32>("NAME").is_err() && t.read::<f32>("LIST").is_err() && t.read::<f32>("NOPE").is_err());

    let t = f.table(f.find("text").unwrap()).unwrap();
    assert_eq!(t.read::<i32>("ID").unwrap(), row(|i| i as i32 * 7 - 20));
    assert_eq!(t.read::<f64>("MAG").unwrap()[1..3], [0.125, 0.25]);
    assert_eq!(t.read::<f64>("BIG").unwrap()[19], 19e200);
    assert_eq!(t.text("NAME").unwrap()[19], "n19");
}

#[test]
fn sums_notice_a_changed_byte() {
    let good = Check { data: Some(true), whole: Some(true) };
    for name in ["images", "tables"] {
        let bytes = std::fs::read(sample(name)).unwrap();
        let f = Fits::new(bytes.clone()).unwrap();
        assert!((0..f.parts().len()).all(|i| f.check(i).unwrap() == good));
        let mut changed = bytes;
        let last = changed.iter().rposition(|b| !matches!(b, 0 | b' ')).unwrap();
        changed[last] ^= 4;
        let f = Fits::new(changed).unwrap();
        assert_eq!(f.check(f.parts().len() - 1).unwrap(), Check { data: Some(false), whole: Some(false) });
    }
    let f = open(sample("rice_i16.plain")).unwrap();
    assert_eq!(f.check(0).unwrap(), Check { data: None, whole: None });
}

fn header(cards: &[&str]) -> Vec<u8> {
    let mut h: String = cards.iter().map(|c| format!("{c:<80}")).collect();
    h += &format!("{:<80}", "END");
    let n = h.len().next_multiple_of(2880);
    format!("{h:<n$}").into_bytes()
}

#[test]
fn keywords_as_people_write_them() {
    let f = Fits::new(header(&[
        "SIMPLE  =                    T / a comment",
        "BITPIX  =                    8",
        "NAXIS   =                    0",
        "OBJECT  = 'Barnard''s star  '  / with / bars",
        "EXPTIME =             1.5D+02",
        "GAIN    = '2.5     '",
        "EMPTY   =                      / nothing",
        "EXPTIME =                 7.0",
        "HIERARCH ESO DET CHIP1 ID = 'CCD-44  ' / long",
        "LONGTEXT= 'one &'",
        "CONTINUE  'two &'",
        "CONTINUE  'three' / end",
        "COMMENT = this is not a value",
        "COUNT   =                  12.",
    ]))
    .unwrap();
    let h = &f.parts()[0].header;
    assert_eq!(h.text("OBJECT").unwrap(), "Barnard's star");
    assert_eq!((h.float("EXPTIME").unwrap(), h.float("GAIN").unwrap()), (Some(150.0), Some(2.5)));
    assert_eq!((h.float("EMPTY").unwrap(), h.float("NOTHING").unwrap()), (None, None));
    assert_eq!(h.text("ESO DET CHIP1 ID").unwrap(), "CCD-44");
    assert_eq!(h.text("LONGTEXT").unwrap(), "one two three");
    assert_eq!(h.int("COUNT").unwrap(), Some(12));
    assert!(h.is_true("SIMPLE") && !h.has("COMMENT") && h.float("OBJECT").is_err() && h.int("EXPTIME").is_ok());
    assert_eq!((f.parts()[0].content(), h.cards().count()), (Content::Nothing, 14));
}

#[test]
fn short_pipe_reads_keep_the_prefix_and_retry_interrupted_gzip_input() {
    use std::io::{self, Read, Write};
    struct Pipe<'a>(&'a [u8], usize);
    impl Read for Pipe<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.1 += 1;
            if self.1.is_multiple_of(31) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let n = buf.len().min(1);
            self.0.read(&mut buf[..n])
        }
    }
    let bytes = std::fs::read(sample("gzip2_f32_exact")).unwrap();
    let expected = open(sample("gzip2_f32_exact")).unwrap().first_image().unwrap().numbers().unwrap();
    let mut packed = Vec::new();
    for chunk in bytes.chunks(2951) {
        let mut z = flate2::write::GzEncoder::new(&mut packed, flate2::Compression::fast());
        z.write_all(chunk).unwrap();
        z.finish().unwrap();
    }
    for source in [&bytes, &packed] {
        let f = crabfits::from_reader(Pipe(source, 0)).unwrap();
        assert_eq!(all_bits(&f.first_image().unwrap().numbers().unwrap()), all_bits(&expected));
    }
    packed.pop();
    assert!(crabfits::from_reader(Pipe(&packed, 0)).is_err());
}

#[test]
fn gzip_and_pipes() {
    use std::io::Write;
    let bytes = std::fs::read(sample("rice_i16")).unwrap();
    let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    z.write_all(&bytes).unwrap();
    let z = z.finish().unwrap();
    let expected = open(sample("rice_i16")).unwrap().first_image().unwrap().read::<i16>().unwrap();
    for b in [&bytes[..], &z[..]] {
        let f = crabfits::from_reader(b).unwrap();
        assert_eq!(f.first_image().unwrap().read::<i16>().unwrap(), expected);
    }
    assert!(crabfits::from_reader(&z[..z.len() / 2]).is_err());
    let path = std::env::temp_dir().join(format!("crabfits-{}.fits.gz", std::process::id()));
    std::fs::write(&path, &z).unwrap();
    let read = open(&path).and_then(|f| f.first_image()?.read::<i16>());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(read.unwrap(), expected);
}

/// Reads all there is, whatever comes out.
fn everything(bytes: Vec<u8>) -> usize {
    let Ok(f) = Fits::new(bytes) else { return 0 };
    let f = f.threads(1);
    let mut read = 1;
    for i in 0..f.parts().len() {
        if let Ok(image) = f.image(i)
            && image.shape().iter().product::<usize>() < 10_000_000
        {
            read += image.numbers().is_ok() as usize;
            let middle: Vec<_> = image.shape().iter().map(|n| n / 3..n / 3 + n.div_ceil(3)).collect();
            let _ = image.region::<f32>(&middle);
        }
        if let Ok(t) = f.table(i) {
            for c in t.columns() {
                read += (t.numbers(&c.name).is_ok() || t.text(&c.name).is_ok()) as usize;
                let _ = t.flags(&c.name);
                let _ = t.cell::<f64>(&c.name, 7);
            }
        }
        let _ = (f.check(i), f.sky(i));
    }
    read
}

#[test]
fn damage_never_breaks_it() {
    // CRABFITS_ROUNDS asks for a longer trial.
    let rounds = std::env::var("CRABFITS_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    let mut seed = 99u64;
    let mut any = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % n
    };
    let mut survived = 0;
    for name in PACKED.iter().chain(&["tables", "images"]) {
        let good = std::fs::read(sample(name)).unwrap();
        for round in 0..rounds {
            let mut bytes = good.clone();
            match round % 5 {
                0 => bytes.truncate(any(good.len())),
                // A digit of the header for another
                1 | 2 => {
                    let digits: Vec<_> = (0..bytes.len().min(14_400)).filter(|i| bytes[*i].is_ascii_digit()).collect();
                    for _ in 0..1 + any(3) {
                        bytes[digits[any(digits.len())]] = b'0' + any(10) as u8;
                    }
                }
                _ => {
                    for _ in 0..1 + any(6) {
                        let at = any(bytes.len());
                        bytes[at] = any(256) as u8;
                    }
                }
            }
            survived += everything(bytes);
        }
    }
    assert!(survived > 0);
}

#[test]
fn a_header_cannot_ask_for_all_the_memory() {
    let bomb = header(&[
        "SIMPLE  =                    T",
        "BITPIX  =                  -64",
        "NAXIS   =                    2",
        "NAXIS1  =           4000000000",
        "NAXIS2  =           4000000000",
    ]);
    assert!(matches!(Fits::new(bomb), Err(Error::Damaged(_))));
    let mut bytes = std::fs::read(sample("rice_i16")).unwrap();
    for key in ["ZNAXIS1 =", "ZTILE1  ="] {
        let at = bytes.windows(9).position(|w| w == key.as_bytes()).unwrap();
        bytes[at + 9..at + 30].copy_from_slice(format!("{:>21}", 2_000_000_000).as_bytes());
    }
    assert!(Fits::new(bytes).unwrap().image(1).and_then(|i| i.read::<f32>()).is_err());
}

/// A plain image of 16-bit integers, 37 x 29 (not a multiple of any block), written here.
fn plain_i16(extra: &[&str], cells: &[i16]) -> Vec<u8> {
    let mut cards =
        vec!["SIMPLE  =                    T", "BITPIX  =                   16", "NAXIS   =                    2"];
    cards.extend(["NAXIS1  =                   37", "NAXIS2  =                   29"]);
    cards.extend(extra);
    let mut b = header(&cards);
    b.extend(cells.iter().flat_map(|c| c.to_be_bytes()));
    b.resize(b.len().next_multiple_of(2880), 0);
    b
}

/// Reading into a vector that is already there (what `moving` does for the second exposure and after) gives exactly what
/// a new vector gives, even if the old one is full of other numbers: every pixel is written, with BLANK, scale, extremes
/// and a part of the image that starts and ends away from the edges.
#[test]
fn reading_into_an_old_vector_is_the_same_as_a_new_one() {
    let mut cells: Vec<i16> = (0..37 * 29).map(|i: i32| (i * 977 % 65536 - 32768) as i16).collect();
    cells[0] = i16::MIN;
    cells[1] = i16::MAX;
    cells[500] = -999;
    for extra in [
        &[][..],
        &["BLANK   =                 -999"],
        &["BSCALE  =                  1.5", "BZERO   =                250.25", "BLANK   =                 -999"],
    ] {
        let f = Fits::new(plain_i16(extra, &cells)).unwrap();
        let image = f.image(0).unwrap();
        let whole: Vec<std::ops::Range<usize>> = vec![0..37, 0..29];
        for ranges in [whole, vec![3..30, 5..24], vec![36..37, 28..29]] {
            let new = image.region::<f32>(&ranges).unwrap();
            for dirt in [f32::NAN, 12345.0, -0.0] {
                let mut old = vec![dirt; new.len()];
                image.region_into::<f32>(&ranges, &mut old).unwrap();
                let (a, b): (Vec<u32>, Vec<u32>) =
                    (new.iter().map(|x| x.to_bits()).collect(), old.iter().map(|x| x.to_bits()).collect());
                assert_eq!(a, b, "{extra:?} {ranges:?} over {dirt}");
            }
            let mut small = vec![0f32; new.len() + 1];
            assert!(image.region_into::<f32>(&ranges, &mut small).is_err(), "a vector of another size is refused");
        }
    }
    // BLANK is NaN in f32, and the integers of the file are exact in f32
    let f = Fits::new(plain_i16(&["BLANK   =                 -999"], &cells)).unwrap();
    let v = f.image(0).unwrap().read::<f32>().unwrap();
    assert!(v[500].is_nan() && v[0] == -32768.0 && v[1] == 32767.0 && v[2] == cells[2] as f32);
}

/// Every sample: into an old vector equals new, for compressed and plain, and a cut file fails both ways.
#[test]
fn every_sample_reads_into_an_old_vector_the_same() {
    for name in PACKED {
        let f = open(sample(name)).unwrap();
        let image = f.image(1).unwrap();
        let ranges: Vec<_> = image.shape().iter().map(|n| 0..*n).collect();
        let new = image.region::<f32>(&ranges).unwrap();
        let mut old = vec![f32::NAN; new.len()];
        image.region_into::<f32>(&ranges, &mut old).unwrap();
        let (a, b): (Vec<u32>, Vec<u32>) =
            (new.iter().map(|x| x.to_bits()).collect(), old.iter().map(|x| x.to_bits()).collect());
        assert_eq!(a, b, "{name}");
    }
    let cells = vec![7i16; 37 * 29];
    let bytes = plain_i16(&[], &cells);
    assert!(Fits::new(bytes[..2880 + 100].to_vec()).and_then(|f| f.image(0)?.read::<f32>()).is_err(), "cut data");
}

#[test]
fn data_offset_accounts_for_padding_and_multiple_header_blocks() {
    let mut raw = vec![];
    for (first, sample) in [(true, 23), (false, 91)] {
        let start = if first { "SIMPLE  =                    T" } else { "XTENSION= 'IMAGE   '" };
        for card in [
            start,
            "BITPIX  =                    8",
            "NAXIS   =                    1",
            "NAXIS1  =                    1",
        ] {
            raw.extend(format!("{card:<80}").bytes());
        }
        if !first {
            raw.extend(
                format!("{:<80}{:<80}", "PCOUNT  =                    0", "GCOUNT  =                    1").bytes(),
            );
            raw.extend(" ".repeat(80 * 34).bytes());
        }
        raw.extend(format!("{:<80}", "END").bytes());
        raw.resize(raw.len().next_multiple_of(2880), b' ');
        raw.push(sample);
        raw.resize(raw.len().next_multiple_of(2880), 0);
    }
    let file = Fits::new(raw.as_slice()).unwrap();
    for (i, start) in [2880, 11520].into_iter().enumerate() {
        assert_eq!(file.parts()[i].data_offset(), start as u64);
        assert_eq!(file.image(i).unwrap().read::<u8>().unwrap(), [raw[start]]);
    }
}

#[test]
fn extension_inheritance_respects_local_values_and_continued_strings() {
    let primary = header(&[
        "SIMPLE  = T",
        "BITPIX  = 8",
        "NAXIS   = 0",
        "EXTEND  = T",
        "CTYPE1  = 'RA---TAN'",
        "CTYPE2  = 'DEC--TAN'",
        "CRPIX1  = 1",
        "CRPIX2  = 1",
        "CRVAL1  = 10.0",
        "CRVAL2  = 20.0",
        "CDELT1  = -0.001",
        "CDELT2  = 0.001",
        "OBJECT  = 'Barnard''s &'",
        "CONTINUE  'star / &'",
        "CONTINUE  'control' / final",
        "CONTINUE  'orphan'",
        "FILTER  = 'wrong &'",
        "CONTINUE  'filter'",
        "GAIN    = 3.5",
    ]);
    for (flag, inherit) in [("", true), ("INHERIT = T", true), ("INHERIT = F / independent image", false)] {
        let mut bytes = primary.clone();
        bytes.extend(header(&[
            "XTENSION= 'IMAGE   '",
            "BITPIX  = 8",
            "NAXIS   = 2",
            "NAXIS1  = 2",
            "NAXIS2  = 2",
            "PCOUNT  = 0",
            "GCOUNT  = 1",
            flag,
            "FILTER  = 'r'",
        ]));
        bytes.extend([0u8; 2880]);
        let file = Fits::new(bytes).unwrap();
        let base = &file.parts()[0].header;
        let local = &file.parts()[1].header;
        let merged = local.with_primary(base);
        assert_eq!(file.sky(1).is_ok(), inherit);
        assert_eq!(merged.text("OBJECT").as_deref(), inherit.then_some("Barnard's star / control"));
        assert_eq!(merged.float("GAIN").unwrap(), inherit.then_some(3.5));
        assert_eq!(merged.text("FILTER").as_deref(), Some("r"));
        assert_eq!(merged.cards().filter(|c| c.key == "CONTINUE").count(), if inherit { 2 } else { 0 });
        assert_eq!(local.with(base).text("OBJECT"), base.text("OBJECT"));
    }
}

#[test]
fn stored_samples_match_unpacked_bytes_or_refuse_unproven_encodings() {
    for name in PACKED {
        let packed = open(sample(name)).unwrap();
        let image = packed.image(1).unwrap();
        let ranges = image.shape().iter().map(|n| 0..*n).collect::<Vec<_>>();
        let expected = matches!(
            name,
            "rice_u8"
                | "rice_i16"
                | "rice_u16_tiles"
                | "rice_i32"
                | "rice_noise"
                | "gzip1_i16"
                | "gzip2_i32"
                | "gzip2_f32_exact"
                | "nocompress_f32"
        );
        assert_eq!(image.supports_stored_bytes(), expected, "{name}");
        let bytes = std::fs::read(sample(&format!("{name}.plain"))).unwrap();
        let plain = Fits::new(bytes.as_slice()).unwrap();
        let start = plain.parts()[0].data_offset() as usize;
        let width = packed.parts()[1].header.int("ZBITPIX").unwrap().unwrap().unsigned_abs() as usize / 8;
        let size = image.shape().iter().product::<usize>() * width;
        let mut out = vec![0; size];
        let r = image.stored_region_into(&ranges, &mut out);
        if !expected {
            assert!(r.is_err(), "{name}");
            continue;
        }
        r.unwrap();
        assert!(out == bytes[start..start + size], "{name}");
        assert!(image.stored_region_into(&ranges, &mut out[1..]).is_err());
        let mut cut = ranges.clone();
        cut[0].start = 1;
        cut[1] = 1..3;
        let row = image.shape()[0] * width;
        let mut cropped = vec![0; 2 * (row - width)];
        image.stored_region_into(&cut, &mut cropped).unwrap();
        assert_eq!(cropped, [&out[row + width..2 * row], &out[2 * row + width..3 * row]].concat(), "{name}");
    }
}
