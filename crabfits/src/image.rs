use crate::error::{Error, Result, damaged, request};
use crate::header::Header;
use crate::parallel;
use crate::pixel::{Kind, Numbers, Pixel, Scaling, numbers};
use crate::source::ReadAt;
use crate::table::reserve;
use crate::tiles::Tiles;
use std::ops::Range;

const CHUNK: usize = 256 * 1024;
// Group nearby rows, but cap the scratch space used for the gaps between them.
const ROW_CHUNK: usize = 64 * 1024;

/// An image of any number of axes, compressed or not. Nothing is read until pixels are asked for.
///
/// Axes go as in the header: the first one (`NAXIS1`, "x") is the one that changes fastest in the vectors.
/// Pixels count from 0.
pub struct Image<'a, S: ?Sized> {
    pub(crate) source: &'a S,
    pub(crate) threads: usize,
    pub(crate) shape: Vec<usize>,
    pub(crate) scaling: Scaling,
    pub(crate) from: From,
}

#[derive(Clone)]
pub(crate) enum From {
    Plain { start: u64 },
    Tiles(Box<Tiles>),
}

/// Pixels in all, if that is a possible number.
pub(crate) fn count(shape: &[usize]) -> Result<usize> {
    if shape.is_empty() {
        return Ok(0);
    }
    let n = shape.iter().try_fold(1usize, |n, x| n.checked_mul(*x)).filter(|n| *n < isize::MAX as usize / 16);
    n.ok_or_else(|| Error::Damaged("an image of impossible size".into()))
}

impl<'a, S: ReadAt + ?Sized> Image<'a, S> {
    pub(crate) fn plain(source: &'a S, threads: usize, h: &Header, start: u64, bytes: u64) -> Result<Self> {
        let shape =
            (1..=h.need("NAXIS")?.min(999)).map(|i| h.need(&format!("NAXIS{i}"))).collect::<Result<Vec<_>>>()?;
        let scaling = scaling(h, h.int("BITPIX")?.unwrap_or(0), h.int("BLANK")?)?;
        if count(&shape)? as u64 * scaling.bytes() as u64 > bytes {
            return damaged("the image does not fit in the file");
        }
        Ok(Self { source, threads, shape, scaling, from: From::Plain { start } })
    }

    /// Size of each axis, in the order of the header.
    pub fn shape(&self) -> &[usize] {
        &self.shape
    }

    /// Type that holds these pixels, with the scale of the header applied.
    pub fn kind(&self) -> Kind {
        self.scaling.natural()
    }

    /// Stored number that means "no data" in images of integers (`BLANK`).
    pub fn blank(&self) -> Option<i64> {
        self.scaling.blank
    }

    /// Whether it is packed in tiles.
    pub fn is_compressed(&self) -> bool {
        matches!(self.from, From::Tiles(_))
    }

    /// Largest tile dimensions in FITS axis order, or None for a plain image.
    /// Even a small read can require decoding a full tile.
    pub fn tile_shape(&self) -> Option<&[usize]> {
        match &self.from {
            From::Plain { .. } => None,
            From::Tiles(t) => Some(&t.tile),
        }
    }

    /// Whether this encoding supports [byte-preserving reads](Self::stored_region_into).
    /// This describes the format only. Damaged data can still fail while reading.
    pub fn supports_stored_bytes(&self) -> bool {
        match &self.from {
            From::Plain { .. } => true,
            From::Tiles(t) => t.exact,
        }
    }

    /// Read a region as big-endian FITS samples before BSCALE, BZERO or null
    /// handling, preserving even NaN payloads. Supply exactly the region's
    /// pixel count times abs(BITPIX) / 8 bytes (use ZBITPIX for tile images).
    /// As for [region_into](Self::region_into), discard the result on error.
    ///
    /// Supports plain images, unquantized GZIP and NOCOMPRESS tiles, and
    /// matching-width integer Rice tiles up to 32 bits. Per-tile blank
    /// values and quantization parameters are excluded. Copy scaling and
    /// constant integer null metadata separately when writing an image.
    pub fn stored_region_into(&self, ranges: &[Range<usize>], out: &mut [u8]) -> Result<()> {
        if !self.supports_stored_bytes() {
            return crate::error::unsupported("cannot export exact sample bytes for this tile encoding");
        }
        let width = self.scaling.bytes();
        if self.pixels(ranges)?.checked_mul(width) != Some(out.len()) {
            return request("wrong byte count for the requested image region");
        }
        // Integer conversion at the original width is an identity, even for
        // floating-point bit patterns that would change on a numeric cast.
        let raw = Image {
            source: self.source,
            threads: self.threads,
            shape: self.shape.clone(),
            scaling: Scaling::new((8 * width) as i64, 1., 0., None).unwrap(),
            from: self.from.clone(),
        };
        macro_rules! copy_words {
            ($t:ty) => {
                for (bytes, word) in out.chunks_exact_mut(width).zip(raw.region::<$t>(ranges)?) {
                    bytes.copy_from_slice(&word.to_be_bytes());
                }
            };
        }
        match width {
            1 => return raw.region_into(ranges, out),
            2 => copy_words!(i16),
            4 => copy_words!(i32),
            8 => copy_words!(i64),
            _ => unreachable!(),
        }
        Ok(())
    }

    /// The whole image, with the scale applied (`BSCALE`, `BZERO`).
    ///
    /// Pixels without data are NaN in `f32` and `f64`. An integer type is refused if any pixel has no data,
    /// or does not fit exactly.
    pub fn read<T: Pixel>(&self) -> Result<Vec<T>> {
        self.region(&self.all())
    }

    /// The whole image, in a vector that is already there (see [`Image::region_into`]).
    pub fn read_into<T: Pixel>(&self, out: &mut [T]) -> Result<()> {
        self.region_into(&self.all(), out)
    }

    fn all(&self) -> Vec<Range<usize>> {
        self.shape.iter().map(|n| 0..*n).collect()
    }

    /// The whole image, in the type the file asks for. Integers keep their mark for "no data"
    /// (see [`Image::blank`]); if there is also a scale, those pixels are NaN.
    pub fn numbers(&self) -> Result<Numbers> {
        let mut scaling = self.scaling;
        if scaling.linear.is_none() {
            scaling.blank = None;
        }
        let (source, threads, shape, from) = (self.source, self.threads, self.shape.clone(), self.from.clone());
        let raw = Image { source, threads, shape, scaling, from };
        Ok(numbers!(self.kind(), T => raw.read::<T>()?))
    }

    /// A part of the image: a range for each axis. Only the bytes it needs are read.
    pub fn region<T: Pixel>(&self, ranges: &[Range<usize>]) -> Result<Vec<T>> {
        let n = self.pixels(ranges)?;
        if let (From::Tiles(t), true) = (&self.from, n > 0) {
            t.believable(n)?;
        }
        let mut out = reserve(n)?;
        self.region_into(ranges, &mut out)?;
        Ok(out)
    }

    /// The same, in a vector that is already there: much faster than a new one for each image of many.
    /// It has to be of the right size. If it fails, what is left in it means nothing.
    pub fn region_into<T: Pixel>(&self, ranges: &[Range<usize>], out: &mut [T]) -> Result<()> {
        let n = self.pixels(ranges)?;
        if n != out.len() {
            return request(format!("room for {} pixels, and there are {n}", out.len()));
        }
        if n == 0 {
            return Ok(());
        }
        let fits = match &self.from {
            From::Plain { start } => self.stretches(*start, ranges, out),
            From::Tiles(t) => t.region(self.source, self.threads, &self.shape, &self.scaling, ranges, out),
        }?;
        if fits {
            Ok(())
        } else {
            request("some pixels do not fit in the type asked for, or have no data; try f32 or f64")
        }
    }

    /// How many pixels a part has, if it is inside the image.
    fn pixels(&self, ranges: &[Range<usize>]) -> Result<usize> {
        let inside = ranges.len() == self.shape.len()
            && ranges.iter().zip(&self.shape).all(|(r, n)| r.start <= r.end && r.end <= *n);
        if !inside {
            return request(format!("{ranges:?} of an image of {:?}", self.shape));
        }
        count(&ranges.iter().map(|r| r.len()).collect::<Vec<_>>())
    }

    /// Reads an image that is not compressed.
    fn stretches<T: Pixel>(&self, start: u64, ranges: &[Range<usize>], out: &mut [T]) -> Result<bool> {
        let each = self.scaling.bytes();
        // Axes taken whole join the next one: what is together in the file is read together.
        let (mut line, mut from, mut stride, mut axis) = (1usize, 0usize, 1usize, 0);
        while axis < ranges.len() {
            let r = &ranges[axis];
            line *= r.len();
            from += r.start * stride;
            stride *= self.shape[axis];
            axis += 1;
            if r.len() != self.shape[axis - 1] {
                break;
            }
        }
        let outer: Vec<_> = (axis..ranges.len())
            .map(|i| {
                let step = stride;
                stride *= self.shape[i];
                (ranges[i].clone(), step)
            })
            .collect();
        let place = |line: usize| {
            let mut left = line;
            outer.iter().fold(from, |at, (r, step)| {
                let i = r.start + left % r.len();
                left /= r.len();
                at + i * step
            })
        };
        let threads = if out.len() * each < 4 << 20 { 1 } else { self.threads };
        let turn = self.scaling.converter::<T>();
        let read = |buffer: &mut Vec<u8>, at: usize, n: usize| {
            buffer.resize(n * each, 0);
            self.source.read_at(buffer, start + (at * each) as u64)
        };
        let fits = std::sync::atomic::AtomicBool::new(true);
        let note = |ok: bool| {
            if !ok {
                fits.store(false, std::sync::atomic::Ordering::Relaxed);
            }
        };
        let lines = out.len() / line;
        if lines == 1 {
            let from = place(0);
            let step = CHUNK / each;
            let share = (line / (threads * 4)).max(step).next_multiple_of(step);
            let jobs: Vec<_> = out.chunks_mut(share).enumerate().collect();
            parallel::run(threads, jobs, Vec::new, |buffer, (i, out)| {
                for (k, out) in out.chunks_mut(step).enumerate() {
                    read(buffer, from + i * share + k * step, out.len())?;
                    note(turn(buffer, out, &self.scaling));
                }
                Ok(())
            })?;
        } else {
            // Along the first outer axis which varies, neighbouring lines
            // always have the same stride. Compute their offsets directly,
            // keeping reads within the span even for planes of a cube.
            let (span, pitch) =
                outer.iter().find_map(|(r, p)| (r.len() > 1).then_some((r.len(), *p))).expect("more than one line");
            let first = place(0);
            let per_read = if pitch - line <= line.max(4096 / each) {
                1 + (ROW_CHUNK / each).saturating_sub(line) / pitch
            } else {
                1
            };
            let share = lines.div_ceil(threads * 4).max((CHUNK / each).div_ceil(line));
            let jobs: Vec<_> = out.chunks_mut(share * line).enumerate().collect();
            parallel::run(threads, jobs, Vec::new, |buffer, (i, out)| {
                let mut rest = out;
                let mut l = i * share;
                while !rest.is_empty() {
                    let at = if span == lines { first + l * pitch } else { place(l) };
                    let n = if per_read == 1 { 1 } else { per_read.min(span - l % span).min(rest.len() / line) };
                    let (now, later) = rest.split_at_mut(n * line);
                    read(buffer, at, (n - 1) * pitch + line)?;
                    for (row, o) in buffer.chunks(pitch * each).zip(now.chunks_mut(line)) {
                        note(turn(&row[..line * each], o, &self.scaling));
                    }
                    l += n;
                    rest = later;
                }
                Ok(())
            })?;
        }
        Ok(fits.into_inner())
    }
}

pub(crate) fn scaling(h: &Header, bitpix: i64, blank: Option<i64>) -> Result<Scaling> {
    let (scale, zero) = (h.float("BSCALE")?.unwrap_or(1.0), h.float("BZERO")?.unwrap_or(0.0));
    Scaling::new(bitpix, scale, zero, blank).ok_or_else(|| Error::Damaged(format!("impossible BITPIX: {bitpix}")))
}
