//! Preserve the supplied file's identity and the selected plane's sample bits
//! independently of the f32 detector. Scratch belongs to the open file.
use crate::{fits, scratch::Scratch};
use crabfits::{Fits, ReadAt};
use flate2::read::MultiGzDecoder;
use std::fs::File;
use std::io::{Read, Seek};

const GZIP_LIMIT: u64 = 768 << 20;
const PLANE_LIMIT: usize = 64_000_000;
const TILE_LIMIT: usize = 4 << 20;

fn expand(mut file: File, limit: u64) -> Result<(File, Option<Scratch>), String> {
    let mut magic = [0; 2];
    file.read_at(&mut magic, 0).map_err(|e| e.to_string())?;
    if magic != [0x1f, 0x8b] {
        return Ok((file, None));
    }
    file.rewind().map_err(|e| e.to_string())?;
    let scratch = Scratch::new()?;
    let mut fits = File::create_new(scratch.path().join("image.fits")).map_err(|e| e.to_string())?;
    // Consume every member through EOF, including its CRC and uncompressed size.
    let count = std::io::copy(&mut MultiGzDecoder::new(file).take(limit + 1), &mut fits)
        .map_err(|e| format!("Cannot expand gzip FITS: {e}"))?;
    if count > limit {
        return Err(format!("Expanded gzip FITS exceeds {limit} bytes. Export just the required FITS image first"));
    }
    fits.rewind().map_err(|e| e.to_string())?;
    Ok((fits, Some(scratch)))
}

fn open(file: File) -> Result<fits::Opened, String> {
    Fits::new(Box::new(file) as Box<dyn ReadAt + Send>).map_err(|e| e.to_string())
}

/// Keep the scratch guard alive until the returned FITS reader is dropped.
#[cfg(any(feature = "desktop", test))]
pub(crate) fn open_reference(file: File) -> Result<(fits::Opened, Option<Scratch>), String> {
    let (file, scratch) = expand(file, GZIP_LIMIT)?;
    Ok((open(file)?, scratch))
}

pub(super) struct Source {
    file: File,
    scratch: Option<Scratch>,
}

impl Source {
    pub fn new(file: File) -> Result<Self, String> {
        let (file, scratch) = expand(file, GZIP_LIMIT)?;
        Ok(Self { file, scratch })
    }

    pub fn reader(&self) -> Result<fits::Opened, String> {
        open(self.file.try_clone().map_err(|e| e.to_string())?)
    }

    pub fn gzip(&self) -> bool {
        self.scratch.is_some()
    }
}

enum Layout {
    Plain(u64),
    Tiled { part: usize, plane: usize },
}

pub(super) struct Samples {
    source: Source,
    layout: Layout,
    pub bitpix: i64,
    pub bytes: usize,
}

fn plane_bytes(w: usize, h: usize, bitpix: i64) -> Result<usize, String> {
    let pixels = w
        .checked_mul(h)
        .filter(|n| w.min(h) >= 32 && *n <= PLANE_LIMIT)
        .ok_or("Solve needs axes of at least 32 pixels and at most 64 million pixels per plane")?;
    let width = match bitpix {
        8 => 1,
        16 => 2,
        32 | -32 => 4,
        64 | -64 => 8,
        _ => return Err("Invalid FITS sample type".into()),
    };
    pixels.checked_mul(width).ok_or_else(|| "Plane size overflow".into())
}

impl Samples {
    pub fn new(
        source: Source,
        reader: &fits::Opened,
        part: usize,
        plane: usize,
        science: bool,
    ) -> Result<Self, String> {
        let im = reader.image(part).map_err(|e| e.to_string())?;
        let [w, h, axes @ ..] = im.shape() else { return Err("Expected two spatial axes".into()) };
        fits::plane_ranges(axes, plane)?;
        let hdu = &reader.parts()[part];
        let header = &hdu.header;
        let int = |key| header.int(key).map_err(|e| e.to_string());
        let bitpix = int(if im.is_compressed() { "ZBITPIX" } else { "BITPIX" })?.ok_or("Missing FITS sample type")?;
        let bytes = plane_bytes(*w, *h, bitpix)?;
        if header.is_true("GROUPS")
            || int("GCOUNT")?.unwrap_or(1) != 1
            || int(if im.is_compressed() { "ZPCOUNT" } else { "PCOUNT" })?.unwrap_or(0) != 0
            || (im.is_compressed() && int("ZGCOUNT")?.unwrap_or(1) != 1)
        {
            return Err("Extract a regular FITS image from the groups before solving".into());
        }
        let layout = if let Some(tile) = im.tile_shape() {
            if tile.iter().try_fold(1usize, |n, t| n.checked_mul(*t)).is_none_or(|n| n > TILE_LIMIT) {
                return Err("Tile exceeds 4194304 samples. Export a separate FITS image with smaller tiles".into());
            }
            if science && !im.supports_stored_bytes() {
                return Err("Cannot guarantee exact sample bytes for this tile encoding or quantization. Use the original unquantized exposure, or explicitly export a separate decoded FITS plane. Decompression cannot undo previous losses".into());
            }
            if bitpix > 0 && int("ZBLANK")?.zip(int("BLANK")?).is_some_and(|(a, b)| a != b) {
                return Err("Conflicting ZBLANK and BLANK values in compressed image".into());
            }
            Layout::Tiled { part, plane }
        } else {
            let at = (bytes as u64)
                .checked_mul((plane - 1) as u64)
                .and_then(|n| hdu.data_offset().checked_add(n))
                .ok_or("Plane offset overflow")?;
            Layout::Plain(at)
        };
        Ok(Self { source, layout, bitpix, bytes })
    }

    pub fn copy_into(&self, out: &mut [u8]) -> Result<(), String> {
        if out.len() != self.bytes {
            return Err("Incorrect destination plane size".into());
        }
        match self.layout {
            Layout::Plain(offset) => self.source.file.read_at(out, offset).map_err(|e| e.to_string()),
            Layout::Tiled { part, plane } => {
                let reader = self.source.reader()?.threads(1);
                let im = reader.image(part).map_err(|e| e.to_string())?;
                let [w, h, axes @ ..] = im.shape() else { return Err("Expected two spatial axes".into()) };
                if plane_bytes(*w, *h, self.bitpix)? != self.bytes {
                    return Err("Image changed while solving".into());
                }
                // Bound the temporary integer conversion buffer. Read complete
                // tile rows where possible, including a partial last strip.
                let tile_rows = im.tile_shape().ok_or("Tile layout changed while solving")?[1];
                let rows = ((1 << 20) / w).max(1).min(*h);
                let rows = if rows < tile_rows { rows } else { rows / tile_rows * tile_rows };
                let mut ranges = vec![0..*w, 0..*h];
                ranges.extend(fits::plane_ranges(axes, plane)?);
                for (i, dst) in out.chunks_mut(rows * (self.bytes / h)).enumerate() {
                    ranges[1] = i * rows..((i + 1) * rows).min(*h);
                    im.stored_region_into(&ranges, dst).map_err(|e| e.to_string())?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn memory_bounds_without_allocating_large_images() {
        assert_eq!(plane_bytes(8000, 8000, -64).unwrap(), 512_000_000);
        assert!(plane_bytes(8001, 8000, -32).is_err());
        assert!(plane_bytes(usize::MAX, 32, 8).is_err());
        assert!(plane_bytes(32, 32, i64::MIN).is_err());
        assert!(plane_bytes(31, 32, 16).is_err());
    }

    #[test]
    fn gzip_limit_and_private_reference_lifetime() {
        let dir = Scratch::new().unwrap();
        let path = dir.path().join("fits");
        let mut raw = vec![b' '; 2880];
        for (i, card) in [
            "SIMPLE  =                    T",
            "BITPIX  =                    8",
            "NAXIS   =                    2",
            "NAXIS1  =                   32",
            "NAXIS2  =                   32",
            "END",
        ]
        .iter()
        .enumerate()
        {
            raw[80 * i..80 * i + card.len()].copy_from_slice(card.as_bytes());
        }
        raw.resize(5760, 0);
        let mut gz = flate2::write::GzEncoder::new(File::create_new(&path).unwrap(), flate2::Compression::fast());
        gz.write_all(&raw).unwrap();
        drop(gz.finish().unwrap());
        assert!(expand(File::open(&path).unwrap(), raw.len() as u64 - 1).is_err());
        let (reader, guard) = open_reference(File::open(&path).unwrap()).unwrap();
        let temp = guard.as_ref().unwrap().path().to_path_buf();
        assert!(temp.is_dir());
        assert_eq!(reader.image(0).unwrap().shape(), [32, 32]);
        drop(reader);
        drop(guard);
        assert!(!temp.exists());
    }
}
