#![doc = include_str!("../README.md")]

mod bits;
mod checksum;
mod error;
mod gzip;
mod hcompress;
mod header;
mod image;
mod parallel;
mod pixel;
mod plio;
mod quantize;
mod rice;
mod sky;
mod source;
mod table;
mod tiles;

pub use checksum::Check;
pub use error::{Error, Result};
pub use header::{Card, Header};
pub use image::Image;
pub use pixel::{Kind, Numbers, Pixel};
pub use sky::Sky;
pub use source::ReadAt;
pub use table::{Column, Table};

use error::{damaged, request};
use std::io::Read;
use std::path::Path;

const BLOCK: usize = 2880;
/// Headers longer than this are not from a FITS file.
const MAX_HEADER: usize = 20_000 * BLOCK;

/// An open file. It can be shared among threads.
pub struct Fits<S> {
    source: S,
    threads: usize,
    parts: Vec<Part>,
}

/// One part (HDU) of the file: a header, and perhaps data.
#[derive(Debug, Clone)]
pub struct Part {
    /// Its keywords
    pub header: Header,
    /// First byte of the header
    begin: u64,
    /// First byte of the data
    start: u64,
    /// Bytes of data, without padding
    bytes: u64,
}

/// What a part holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Content {
    /// Only keywords
    Nothing,
    /// Pixels, packed or not
    Image,
    /// Rows and columns
    Table,
    /// Something this library does not read
    Other,
}

/// Opens a file, `.fits.gz` included (that one is unpacked in memory).
pub fn open(path: impl AsRef<Path>) -> Result<Fits<Box<dyn ReadAt + Send>>> {
    let mut file = std::fs::File::open(path)?;
    let mut magic = [0; 2];
    if file.size()? >= 2 {
        file.read_at(&mut magic, 0)?;
    }
    if magic == [0x1f, 0x8b] {
        // On Windows, reading at a place also moves the file there.
        std::io::Seek::rewind(&mut file)?;
        return Fits::new(Box::new(gzip::file(std::io::BufReader::with_capacity(128 << 10, file))?));
    }
    Fits::new(Box::new(file))
}

/// Reads a file that comes through a pipe or a socket, `.fits.gz` included.
/// The unpacked file stays in memory. A compressed stream is decoded as it arrives.
pub fn from_reader(mut reader: impl Read) -> Result<Fits<Vec<u8>>> {
    let mut all = vec![];
    reader.by_ref().take(2).read_to_end(&mut all)?;
    if all == [0x1f, 0x8b] {
        let packed = std::io::BufReader::with_capacity(128 << 10, all.as_slice().chain(reader));
        return Fits::new(gzip::file(packed)?);
    }
    reader.read_to_end(&mut all)?;
    Fits::new(all)
}

impl<S: ReadAt> Fits<S> {
    /// From anything that can serve ranges of bytes. Reads all the headers and no data.
    pub fn new(source: S) -> Result<Self> {
        let size = source.size()?;
        let mut parts: Vec<Part> = vec![];
        let mut at = 0;
        while at < size {
            let part = match part(&source, at, size, parts.is_empty()) {
                Ok(Some(p)) => p,
                // After the last part there may be anything.
                Ok(None) => break,
                Err(e) if parts.is_empty() => return Err(e),
                Err(e @ Error::Io(_)) => return Err(e),
                Err(e) => return damaged(format!("part {}: {e}", parts.len())),
            };
            at = part.end();
            parts.push(part);
        }
        if parts.is_empty() {
            return damaged("an empty file");
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        Ok(Self { source, threads, parts })
    }

    /// Threads to use for one read. By default, all there are; small reads always use one.
    pub fn threads(mut self, n: usize) -> Self {
        self.threads = n.max(1);
        self
    }

    /// All the parts, in order. The first one is number 0.
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    fn part(&self, i: usize) -> Result<&Part> {
        self.parts.get(i).ok_or_else(|| Error::Request(format!("there is no part {i}, only {}", self.parts.len())))
    }

    /// Number of the part with that `EXTNAME`; capital letters do not matter.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.parts.iter().position(|p| p.name().is_some_and(|n| n.eq_ignore_ascii_case(name)))
    }

    /// The image of a part.
    pub fn image(&self, i: usize) -> Result<Image<'_, S>> {
        let p = self.part(i)?;
        if p.content() != Content::Image {
            return request(format!("part {i} is not an image"));
        }
        if p.header.is_true("ZIMAGE") {
            tiles::open(&self.source, self.threads, &p.header, p.start, p.bytes)
        } else {
            Image::plain(&self.source, self.threads, &p.header, p.start, p.bytes)
        }
    }

    /// The first image that has pixels.
    pub fn first_image(&self) -> Result<Image<'_, S>> {
        match self.parts.iter().position(|p| p.content() == Content::Image) {
            Some(i) => self.image(i),
            None => request("the file has no images"),
        }
    }

    /// The table of a part.
    pub fn table(&self, i: usize) -> Result<Table<'_, S>> {
        let p = self.part(i)?;
        if p.content() != Content::Table {
            return request(format!("part {i} is not a table"));
        }
        let ascii = p.header.text("XTENSION").is_some_and(|x| x == "TABLE");
        Table::new(&self.source, self.threads, &p.header, p.start, p.bytes, ascii)
    }

    /// How the pixels of a part map to the sky. Extensions can inherit the
    /// primary WCS unless they specify `INHERIT = F`. See [Header::with_primary].
    pub fn sky(&self, i: usize) -> Result<Sky> {
        let p = self.part(i)?;
        if i == 0 { Sky::new(&p.header) } else { Sky::new(&p.header.with_primary(&self.parts[0].header)) }
    }

    /// Compares a part with the sums written in it (`DATASUM`, `CHECKSUM`).
    pub fn check(&self, i: usize) -> Result<Check> {
        let p = self.part(i)?;
        checksum::check(&self.source, self.threads, &p.header, p.begin..p.start, p.start..p.end())
    }
}

impl Part {
    /// Byte offset of the HDU data in the uncompressed FITS stream.
    /// For a tile-compressed image this points to the binary table, not a pixel.
    /// An empty HDU has zero bytes at this offset.
    pub fn data_offset(&self) -> u64 {
        self.start
    }

    fn end(&self) -> u64 {
        self.start + self.bytes.next_multiple_of(BLOCK as u64)
    }

    /// `EXTNAME`
    pub fn name(&self) -> Option<String> {
        self.header.text("EXTNAME")
    }

    /// What it holds.
    pub fn content(&self) -> Content {
        let h = &self.header;
        if h.is_true("ZIMAGE") {
            return Content::Image;
        }
        match h.text("XTENSION").as_deref().map(str::trim) {
            Some("BINTABLE" | "A3DTABLE" | "TABLE") => Content::Table,
            None if h.is_true("GROUPS") && h.int("NAXIS1").is_ok_and(|n| n == Some(0)) => Content::Other,
            None | Some("IMAGE") => {
                if self.bytes > 0 {
                    Content::Image
                } else {
                    Content::Nothing
                }
            }
            Some(_) => Content::Other,
        }
    }
}

/// Reads the header that starts at `begin`. `None` if there is no other part there.
fn part(source: &impl ReadAt, begin: u64, size: u64, first: bool) -> Result<Option<Part>> {
    let mut text: Vec<u8> = vec![];
    let mut step = 4 * BLOCK;
    let end = loop {
        let from = text.len();
        let n = (size - begin - from as u64).min(step as u64) as usize;
        text.resize(from + n, 0);
        source.read_at(&mut text[from..], begin + from as u64)?;
        if from == 0 {
            let mark: &[u8] = if first { b"SIMPLE  =" } else { b"XTENSION=" };
            if !text.starts_with(mark) {
                return if first { damaged("it is not a FITS file") } else { Ok(None) };
            }
        }
        let cards = text[from / 80 * 80..].as_chunks::<80>().0;
        if let Some(i) = cards.iter().position(|c| c.starts_with(b"END") && c[3..].iter().all(|b| *b == b' ')) {
            break from / 80 * 80 + i * 80;
        }
        if n < step || text.len() > MAX_HEADER {
            return damaged("a header that never ends");
        }
        step *= 2;
    };
    let header = Header::new(&text[..end]);
    let start = begin + (end + 80).next_multiple_of(BLOCK) as u64;
    let bytes = data_bytes(&header)?;
    if start.checked_add(bytes).is_none_or(|e| e > isize::MAX as u64) {
        return damaged("data of impossible size");
    }
    Ok(Some(Part { header, begin, start, bytes }))
}

fn data_bytes(h: &Header) -> Result<u64> {
    let axes = h.size("NAXIS")?.unwrap_or(0);
    if axes == 0 {
        return Ok(0);
    }
    if axes > 999 {
        return damaged("more than 999 axes");
    }
    let mut sizes = (1..=axes).map(|i| h.need(&format!("NAXIS{i}"))).collect::<Result<Vec<_>>>()?;
    if h.is_true("GROUPS") && sizes[0] == 0 {
        sizes[0] = 1;
    }
    let pixels = sizes.iter().try_fold(1u64, |n, x| n.checked_mul(*x as u64));
    let each = h.int("BITPIX")?.ok_or_else(|| Error::Damaged("BITPIX is missing".into()))?.unsigned_abs() / 8;
    let (more, groups) = (h.size("PCOUNT")?.unwrap_or(0) as u64, h.size("GCOUNT")?.unwrap_or(1) as u64);
    let all = pixels.and_then(|n| n.checked_add(more)?.checked_mul(groups)?.checked_mul(each));
    all.ok_or_else(|| Error::Damaged("data of impossible size".into()))
}
