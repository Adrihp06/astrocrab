//! Writes the pixels of an image as plain numbers of this machine, to compare them with other readers.
//! `dump FILE PART [first..last,first..last...]`; prints the type and the shape.
use crabfits::{Numbers, Result};
use std::io::Write;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let fits = crabfits::open(&args[1])?;
    let image = fits.image(args[2].parse().unwrap())?;
    let mut out = std::io::BufWriter::new(std::fs::File::create(&args[3])?);
    macro_rules! write {
        ($name:literal, $v:expr) => {{
            for x in $v {
                out.write_all(&x.to_ne_bytes())?;
            }
            println!("{} {:?}", $name, image.shape());
        }};
    }
    if let Some(r) = args.get(4) {
        let part = |t: &str| t.split_once("..").map(|(a, b)| a.parse().unwrap()..b.parse().unwrap()).unwrap();
        write!("<f8", image.region::<f64>(&r.split(',').map(part).collect::<Vec<_>>())?);
        return Ok(());
    }
    match image.numbers()? {
        Numbers::U8(v) => write!("<u1", v),
        Numbers::I8(v) => write!("<i1", v),
        Numbers::I16(v) => write!("<i2", v),
        Numbers::U16(v) => write!("<u2", v),
        Numbers::I32(v) => write!("<i4", v),
        Numbers::U32(v) => write!("<u4", v),
        Numbers::I64(v) => write!("<i8", v),
        Numbers::U64(v) => write!("<u8", v),
        Numbers::F32(v) => write!("<f4", v),
        Numbers::F64(v) => write!("<f8", v),
    }
    Ok(())
}
