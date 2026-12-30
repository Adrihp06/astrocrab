//! Images packed in tiles inside a table (`fpack`, Astropy's `CompImageHDU`, most big archives).
use crate::error::{Error, Result, damaged, unsupported};
use crate::header::Header;
use crate::image::{From, Image, count, scaling};
use crate::pixel::{Kind, Pixel, Scaling, from_ints};
use crate::quantize::{Dither, Quantum, restore};
use crate::source::ReadAt;
use crate::table::{columns, descriptor};
use crate::{gzip, hcompress, parallel, plio, rice};
use sirocco::{Format, inflate::Decoder};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Codec {
    Rice { width: usize, block: usize },
    Gzip { shuffled: bool },
    Plio,
    Hcompress { smooth: bool },
    Nothing,
}

/// A number that is the same for all the tiles, or has a column of its own.
#[derive(Debug, Clone, Copy)]
enum Each {
    All(f64),
    Column { offset: usize, letter: char },
}

/// Where a packed column is within the row.
type Place = Option<(usize, usize)>;

#[derive(Debug, Clone)]
pub(crate) struct Tiles {
    pub(crate) exact: bool,
    codec: Codec,
    pub(crate) tile: Vec<usize>,
    start: u64,
    row: usize,
    heap: (u64, u64),
    packed: Place,
    gzipped: Place,
    plain: Place,
    scale: Option<(Each, Each)>,
    blank: Option<Each>,
    dither: Dither,
    seed: usize,
    bitpix: i64,
    linear: Option<(f64, f64)>,
}

/// Nothing packs more than this many pixels in a byte; a header that says so is damaged.
const DENSEST: u64 = 20_000;

/// What each thread keeps from one tile to the next.
struct Desk {
    rows: Vec<u8>,
    heap: Vec<u8>,
    bytes: Vec<u8>,
    woven: Vec<u8>,
    ints: Vec<i32>,
    inflate: Option<Box<Decoder>>,
}

/// Tiles that together fill one stretch of the output.
struct Slab<'o, T> {
    /// Number of the first tile of the slab
    first: usize,
    /// Position of the tile in the last axis of the slab, and pixels wanted of it
    along: (usize, Range<usize>),
    out: &'o mut [T],
}

pub(crate) fn open<'a, S: ReadAt + ?Sized>(
    source: &'a S,
    threads: usize,
    h: &Header,
    start: u64,
    bytes: u64,
) -> Result<Image<'a, S>> {
    let axes = h.need("ZNAXIS")?;
    if !(1..=999).contains(&axes) {
        return damaged("a compressed image without axes");
    }
    let shape = (1..=axes).map(|i| h.need(&format!("ZNAXIS{i}"))).collect::<Result<Vec<_>>>()?;
    let tile = (1..=axes)
        .map(|i| match h.size(&format!("ZTILE{i}"))? {
            Some(0) => damaged("tiles of zero pixels"),
            Some(n) => Ok(n.min(shape[i - 1].max(1))),
            None => Ok(if i == 1 { shape[0].max(1) } else { 1 }),
        })
        .collect::<Result<Vec<_>>>()?;
    count(&shape)?;
    let all = columns(h, false)?;
    let find = |name: &str| all.iter().find(|c| c.name.trim().eq_ignore_ascii_case(name));
    let place = |name: &str| find(name).filter(|c| c.variable).map(|c| (c.offset, c.width));
    let each = |name: &str| -> Result<Option<Each>> {
        Ok(match find(name) {
            Some(c) if c.width > 0 => Some(Each::Column { offset: c.offset, letter: c.letter }),
            _ => h.float(name)?.map(Each::All),
        })
    };
    // Parameters of the codec: ZNAMEi says which one, ZVALi its value.
    let parameter = |name: &str| -> Result<Option<i64>> {
        for i in 1..=99 {
            let Some(n) = h.text(&format!("ZNAME{i}")) else { break };
            if n.trim() == name {
                let key = format!("ZVAL{i}");
                // Astropy writes yes or no where the standard has a number.
                if matches!(h.text(&key).as_deref(), Some("T" | "F")) {
                    return Ok(Some(h.is_true(&key) as i64));
                }
                return Ok(h.float(&key)?.map(|v| v as i64));
            }
        }
        Ok(None)
    };
    let named = |name: &str, usual: i64| -> Result<usize> {
        usize::try_from(parameter(name)?.unwrap_or(usual)).map_err(|_| Error::Damaged(format!("a wrong {name}")))
    };
    let kind = h.text("ZCMPTYPE").unwrap_or_default();
    let codec = match kind.trim() {
        "RICE_1" | "RICE_ONE" => {
            let (block, width) = (named("BLOCKSIZE", 32)?, named("BYTEPIX", 4)?);
            // Some old files have them the other way round.
            let turned = block < 16 && width > 8;
            Codec::Rice { width: if turned { block } else { width }, block: if turned { width } else { block } }
        }
        "GZIP_1" => Codec::Gzip { shuffled: false },
        "GZIP_2" => Codec::Gzip { shuffled: true },
        "PLIO_1" => Codec::Plio,
        "HCOMPRESS_1" => Codec::Hcompress { smooth: named("SMOOTH", 0)? != 0 },
        "NOCOMPRESS" => Codec::Nothing,
        other => return unsupported(format!("compression {other:?}")),
    };
    let bitpix = h.int("ZBITPIX")?.ok_or_else(|| Error::Damaged("ZBITPIX is missing".into()))?;
    let blank = each("ZBLANK")?.or(h.float("BLANK")?.map(Each::All));
    let constant = match blank {
        // Preserve integer sentinels outside the exact range of f64.
        Some(Each::All(_)) if bitpix > 0 => h.int("ZBLANK")?.or(h.int("BLANK")?),
        Some(Each::All(b)) => Some(b as i64),
        _ => None,
    };
    let scaling = scaling(h, bitpix, constant)?;
    let (scale, zero) = (each("ZSCALE")?, each("ZZERO")?);
    let method = h.text("ZQUANTIZ").unwrap_or_default();
    let (rounded, dither) = match method.trim() {
        "NONE" => (false, Dither::None),
        "" | "NO_DITHER" => (true, Dither::None),
        "SUBTRACTIVE_DITHER_1" => (true, Dither::One),
        "SUBTRACTIVE_DITHER_2" => (true, Dither::Two),
        other => return unsupported(format!("quantization {other:?}")),
    };
    // Restrict byte-preserving export to codecs with a proved inverse,
    // a single null convention, and no ambiguous quantization parameters.
    let exact = matches!(method.trim(), "" | "NONE")
        && scale.is_none()
        && zero.is_none()
        && !matches!(blank, Some(Each::Column { .. }))
        && match codec {
            Codec::Rice { width, .. } => matches!(bitpix, 8 | 16 | 32) && width == bitpix as usize / 8,
            Codec::Gzip { .. } | Codec::Nothing => true,
            _ => false,
        };
    let scale = scale.zip(zero).filter(|_| rounded && bitpix < 0);
    let (row, rows) = (h.need("NAXIS1")?, h.need("NAXIS2")?);
    let tiles = count(&shape.iter().zip(&tile).map(|(n, t)| n.div_ceil(*t)).collect::<Vec<_>>())?;
    if tiles > rows {
        return damaged(format!("{tiles} tiles are needed and there are {rows}"));
    }
    let main = (row as u64).checked_mul(rows as u64).filter(|n| *n <= bytes);
    let main = main.ok_or_else(|| Error::Damaged("the table of tiles does not fit in the file".into()))?;
    let theap = h.size("THEAP")?.map_or(main, |t| t as u64).min(bytes);
    let seed = h.int("ZDITHER0")?.unwrap_or(1);
    let seed = seed.checked_sub(1).and_then(|s| usize::try_from(s).ok()).filter(|s| *s < 10_000);
    let t = Tiles {
        exact,
        codec,
        tile,
        start,
        row,
        heap: (start + theap, bytes - theap),
        packed: place("COMPRESSED_DATA"),
        gzipped: place("GZIP_COMPRESSED_DATA"),
        plain: place("UNCOMPRESSED_DATA"),
        scale,
        blank,
        dither,
        seed: match (seed, dither) {
            (Some(s), _) => s,
            (None, Dither::None) => 0,
            _ => return damaged("ZDITHER0 is out of its range"),
        },
        bitpix,
        linear: scaling.linear,
    };
    if t.packed.is_none() && t.plain.is_none() {
        return damaged("the column COMPRESSED_DATA is missing");
    }
    if find("NULL_PIXEL_MASK").is_some() {
        return unsupported("compressed images with a mask apart (NULL_PIXEL_MASK)");
    }
    Ok(Image { source, threads, shape, scaling, from: From::Tiles(Box::new(t)) })
}

impl Tiles {
    /// Whether the pixels announced can come out of the bytes there are.
    pub fn believable(&self, wanted: usize) -> Result<()> {
        let most = self.heap.1.saturating_mul(DENSEST);
        if wanted as u64 > most { damaged("more pixels than its bytes can hold") } else { Ok(()) }
    }

    pub fn region<S: ReadAt + ?Sized, T: Pixel>(
        &self,
        source: &S,
        threads: usize,
        shape: &[usize],
        scaling: &Scaling,
        ranges: &[Range<usize>],
        out: &mut [T],
    ) -> Result<bool> {
        // Beyond axis `k` tiles have a single layer, so each slab is a stretch of the output.
        let k = (0..shape.len()).rev().find(|i| self.tile[*i] > 1 && shape[*i] > 1).unwrap_or(0);
        let strides: Vec<usize> = (0..shape.len())
            .scan(1, |s, i| {
                let now = *s;
                *s *= shape[i].div_ceil(self.tile[i]);
                Some(now)
            })
            .collect();
        let base: usize = ranges[..k].iter().map(|r| r.len()).product();
        let layers: usize = ranges[k + 1..].iter().map(|r| r.len()).product();
        let (lead, t) = (&ranges[k], self.tile[k]);
        let mut slabs = vec![];
        let mut rest = out;
        for layer in 0..layers {
            let mut left = layer;
            let above: usize = (k + 1..shape.len())
                .map(|i| {
                    let at = ranges[i].start + left % ranges[i].len();
                    left /= ranges[i].len();
                    at / self.tile[i] * strides[i]
                })
                .sum();
            for i in lead.start / t..lead.end.div_ceil(t) {
                let wanted = lead.start.max(i * t)..lead.end.min((i + 1) * t);
                let (now, later) = rest.split_at_mut(base * wanted.len());
                rest = later;
                slabs.push(Slab { first: above + i * strides[k], along: (i, wanted), out: now });
            }
        }
        // Enough work in each job to be worth it, and enough jobs to share them well.
        let across = |i: usize| (ranges[i].end.div_ceil(self.tile[i]) - ranges[i].start / self.tile[i]) * self.tile[i];
        let weight = (0..k).map(across).product::<usize>().saturating_mul(t).max(1);
        let size = (slabs.len().saturating_mul(weight) / (threads * 8)).clamp(1 << 14, 1 << 20);
        let mut jobs: Vec<Vec<Slab<T>>> = vec![];
        let mut full = size;
        for s in slabs {
            if full >= size {
                jobs.push(vec![]);
                full = 0;
            }
            full += weight;
            if let Some(j) = jobs.last_mut() {
                j.push(s);
            }
        }
        let fits = AtomicBool::new(true);
        let desk = || Desk { rows: vec![], heap: vec![], bytes: vec![], woven: vec![], ints: vec![], inflate: None };
        parallel::run(threads, jobs, desk, |desk, job| {
            if !self.job(source, shape, scaling, (ranges, k, &strides), job, desk)? {
                fits.store(false, Ordering::Relaxed);
            }
            Ok(())
        })?;
        Ok(fits.into_inner())
    }

    fn job<S: ReadAt + ?Sized, T: Pixel>(
        &self,
        source: &S,
        shape: &[usize],
        scaling: &Scaling,
        (ranges, k, strides): (&[Range<usize>], usize, &[usize]),
        slabs: Vec<Slab<T>>,
        desk: &mut Desk,
    ) -> Result<bool> {
        // Tiles of a slab along the axes before `k`.
        let spans: Vec<Range<usize>> =
            (0..k).map(|i| ranges[i].start / self.tile[i]..ranges[i].end.div_ceil(self.tile[i])).collect();
        let many: usize = spans.iter().map(|s| s.len()).product();
        let number = |slab: &Slab<T>, n: usize| {
            let mut left = n;
            spans.iter().zip(strides).fold(slab.first, |at, (s, stride)| {
                let i = s.start + left % s.len();
                left /= s.len();
                at + i * stride
            })
        };
        // A region one pixel high can span thousands of storage tiles.
        // Bound both kinds of coalesced read independently of the requested
        // area. Sparse descriptor rows may also have large gaps between them.
        const TABLE_BATCH: usize = 1 << 20;
        const HEAP_BATCH: u64 = 8 << 20;
        let ends = slabs.first().zip(slabs.last()).map(|(a, z)| (number(a, 0), number(z, many - 1)));
        let Some((low, high)) = ends else { return Ok(true) };
        let mut table = std::mem::take(&mut desk.rows);
        let mut heap = std::mem::take(&mut desk.heap);
        let batch = (high - low + 1).saturating_mul(self.row) <= TABLE_BATCH;
        let mut packed_from = None;
        if batch {
            table.resize((high - low + 1) * self.row, 0);
            source.read_at(&mut table, self.start + (low * self.row) as u64)?;
            let (mut from, mut to, mut sum) = (u64::MAX, 0, 0u64);
            for s in &slabs {
                for n in 0..many {
                    let i = (number(s, n) - low) * self.row;
                    let (_, at) = self.locate(&table[i..i + self.row])?;
                    from = from.min(at.start);
                    to = to.max(at.end);
                    sum = sum.saturating_add(at.end - at.start);
                }
            }
            let span = to.saturating_sub(from);
            if span > 0 && span <= HEAP_BATCH && span <= sum.saturating_mul(2).saturating_add(65_536) {
                heap.resize(span as usize, 0);
                source.read_at(&mut heap, self.heap.0 + from)?;
                packed_from = Some(from);
            }
        } else {
            table.resize(self.row, 0);
        }
        let mut fits = true;
        let mut corner = vec![0; k + 1];
        let mut size = vec![0; k + 1];
        let mut cut = vec![(0, 0, 0, 0); k + 1];
        for slab in slabs {
            for n in 0..many {
                let tile = number(&slab, n);
                let row = if batch {
                    let i = (tile - low) * self.row;
                    &table[i..i + self.row]
                } else {
                    source.read_at(&mut table, self.start + (tile * self.row) as u64)?;
                    &table[..]
                };
                let (way, at) = self.locate(row)?;
                let packed = if let Some(from) = packed_from {
                    &heap[(at.start.max(from) - from) as usize..][..(at.end - at.start) as usize]
                } else {
                    heap.resize((at.end - at.start) as usize, 0);
                    source.read_at(&mut heap, self.heap.0 + at.start)?;
                    &heap[..]
                };
                // Place of the tile in the image, and what is wanted of it.
                let mut left = n;
                for (i, s) in spans.iter().enumerate() {
                    corner[i] = s.start + left % s.len();
                    left /= s.len();
                }
                corner[k] = slab.along.0;
                for i in 0..=k {
                    size[i] = self.tile[i].min(shape[i] - corner[i] * self.tile[i]);
                }
                let pixels: usize = size.iter().product();
                let whole = slab.out.len() == pixels && many == 1;
                // Rice and PLIO decode in order and can stop at the last
                // requested pixel. Other codecs need the entire tile.
                let count = if !whole && way == Way::Codec && matches!(self.codec, Codec::Rice { .. } | Codec::Plio) {
                    let last = |i: usize| {
                        let end = if i == k { slab.along.1.end } else { ranges[i].end };
                        (end - corner[i] * self.tile[i]).min(size[i]) - 1
                    };
                    (0..=k).rev().fold(0, |n, i| n * size[i] + last(i)) + 1
                } else {
                    pixels
                };
                let mut data = self.unpack(way, packed, row, tile, scaling, count, desk)?;
                if whole {
                    fits &= data.write(0, slab.out);
                } else if k == 0 {
                    fits &= data.write(slab.along.1.start - corner[0] * self.tile[0], slab.out);
                } else {
                    for (i, dst) in cut.iter_mut().enumerate() {
                        let want = if i == k { &slab.along.1 } else { &ranges[i] };
                        let start = corner[i] * self.tile[i];
                        let (a, z) = (want.start.max(start), want.end.min(start + size[i]));
                        *dst = (a - start, a - want.start, z - a, want.len());
                    }
                    fits &= data.write_lines(&size, &cut, slab.out);
                }
            }
        }
        (desk.rows, desk.heap) = (table, heap);
        Ok(fits)
    }

    /// Which column has the tile, and where in the heap.
    fn locate(&self, row: &[u8]) -> Result<(Way, Range<u64>)> {
        for (place, way) in [(self.packed, Way::Codec), (self.gzipped, Way::Gzip), (self.plain, Way::Plain)] {
            let Some((offset, width)) = place else { continue };
            let (n, at) = descriptor(&row[offset..offset + width])?;
            if n == 0 {
                continue;
            }
            let each = match way {
                Way::Codec if self.codec == Codec::Plio => 2,
                Way::Plain => self.bitpix.unsigned_abs() / 8,
                _ => 1,
            };
            let end = (n as u64).checked_mul(each).and_then(|b| at.checked_add(b)).filter(|e| *e <= self.heap.1);
            return Ok((way, at..end.ok_or_else(|| Error::Damaged("a tile outside the file".into()))?));
        }
        damaged("a tile is missing")
    }

    #[allow(clippy::too_many_arguments)]
    fn unpack<'a>(
        &self,
        way: Way,
        packed: &'a [u8],
        row: &[u8],
        tile: usize,
        scaling: &Scaling,
        count: usize,
        desk: &'a mut Desk,
    ) -> Result<Decoded<'a>> {
        // Real numbers that were rounded; the tiles that could not be are kept as they were.
        let quantum = match &self.scale {
            Some((scale, zero)) if way == Way::Codec => {
                let (mut scale, mut zero) = (scale.of(row), zero.of(row));
                if let Some((k, z)) = self.linear {
                    (scale, zero) = (scale * k, zero * k + z);
                }
                let blank = self.blank.map(|b| b.of(row) as i32);
                Some(Quantum { scale, zero, blank, dither: self.dither, seed: tile + self.seed, first: 0 })
            }
            _ => None,
        };
        let ints = &mut desk.ints;
        let bytes: &[u8] = match (way, self.codec) {
            (Way::Codec, codec @ (Codec::Rice { .. } | Codec::Plio | Codec::Hcompress { .. })) => {
                // Not cleared: every codec writes all of it, or fails.
                ints.resize(count, 0);
                match codec {
                    Codec::Rice { width, block } => rice::decode(packed, width, block, ints)?,
                    Codec::Hcompress { smooth } if matches!(self.bitpix, 8 | 16) => {
                        hcompress::short::decode(packed, smooth, ints)?;
                        // Packing with losses may leave a pixel just out of what the type holds.
                        if quantum.is_none() {
                            let (least, most) = if self.bitpix == 8 { (0, 255) } else { (-32_768, 32_767) };
                            ints.iter_mut().for_each(|v| *v = (*v).clamp(least, most));
                        }
                    }
                    Codec::Hcompress { smooth } => hcompress::long::decode(packed, smooth, ints)?,
                    _ => plio::decode(packed, ints)?,
                }
                return Ok(match quantum {
                    Some(q) => Decoded::Quantized(ints, q),
                    None if self.bitpix < 0 => {
                        let all = Scaling { kind: Kind::I32, ..*scaling };
                        Decoded::Integers(ints, all)
                    }
                    None => Decoded::Integers(ints, *scaling),
                });
            }
            (Way::Plain, _) | (Way::Codec, Codec::Nothing) => packed,
            (Way::Gzip, _) | (Way::Codec, Codec::Gzip { .. }) => {
                desk.bytes.resize(count * 8, 0);
                let decoder = desk.inflate.get_or_insert_with(|| Box::new(Decoder::new(Format::Gzip)));
                let n = gzip::tile(decoder, packed, &mut desk.bytes)?;
                if way == Way::Codec && self.codec == (Codec::Gzip { shuffled: true }) {
                    if quantum.is_none() && scaling.kind == Kind::F32 && scaling.linear.is_none() && n == 4 * count {
                        return Ok(Decoded::FloatPlanes(&desk.bytes[..n]));
                    }
                    desk.woven.resize(n, 0);
                    gzip::unshuffle(&desk.bytes[..n], n / count, &mut desk.woven);
                    &desk.woven
                } else {
                    &desk.bytes[..n]
                }
            }
        };
        // The size tells how wide the integers were written.
        let width = bytes.len() / count;
        if width * count != bytes.len() || !matches!(width, 1 | 2 | 4 | 8) {
            return damaged("a tile of another size");
        }
        if let Some(q) = quantum {
            let wide = Scaling {
                kind: [Kind::U8, Kind::I16, Kind::I32, Kind::I64][width.ilog2() as usize],
                linear: None,
                blank: None,
            };
            ints.resize(count, 0);
            if !wide.converter::<i32>()(bytes, ints, &wide) {
                return damaged("a quantized tile with numbers of more than 32 bits");
            }
            return Ok(Decoded::Quantized(ints, q));
        }
        if width == scaling.bytes() {
            return Ok(Decoded::Bytes(bytes, *scaling));
        }
        if self.bitpix < 0 || width > 4 {
            return damaged("a tile with numbers of another width");
        }
        let kind = [Kind::U8, Kind::I16, Kind::I32][width.ilog2() as usize];
        let raw = Scaling { kind, linear: None, blank: None };
        ints.resize(count, 0);
        raw.converter::<i32>()(bytes, ints, &raw);
        Ok(Decoded::Integers(ints, *scaling))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Codec,
    Gzip,
    Plain,
}

impl Each {
    fn of(self, row: &[u8]) -> f64 {
        let Self::Column { offset, letter } = self else {
            return if let Self::All(v) = self { v } else { 0.0 };
        };
        let b = &row[offset..];
        let four = b.first_chunk::<4>().copied().unwrap_or_default();
        match letter {
            'D' => f64::from_be_bytes(b.first_chunk().copied().unwrap_or_default()),
            'E' => f32::from_be_bytes(four) as f64,
            'J' => i32::from_be_bytes(four) as f64,
            'I' => i16::from_be_bytes([four[0], four[1]]) as f64,
            'B' => four[0] as f64,
            _ => f64::NAN,
        }
    }
}

/// Keep lossless samples in their original representation until the requested
/// range is known. A blank or a large value outside it must not invalidate an
/// integer cutout. Row conversion also avoids a full temporary tile of T.
enum Decoded<'a> {
    Integers(&'a [i32], Scaling),
    Quantized(&'a [i32], Quantum),
    /// Unscaled GZIP_2 floats in four big-endian byte planes.
    FloatPlanes(&'a [u8]),
    Bytes(&'a [u8], Scaling),
}

impl Decoded<'_> {
    #[inline]
    fn write<T: Pixel>(&mut self, start: usize, out: &mut [T]) -> bool {
        let end = start + out.len();
        match self {
            Self::Integers(values, scale) => from_ints(&values[start..end], out, scale),
            Self::Quantized(values, q) => restore(&values[start..end], out, q, start),
            Self::FloatPlanes(data) => {
                let n = data.len() / 4;
                let [a, b, c, d]: [&[u8]; 4] = std::array::from_fn(|i| &data[i * n + start..i * n + end]);
                let mut fits = true;
                for (i, dst) in out.iter_mut().enumerate() {
                    let v = f32::from_be_bytes([a[i], b[i], c[i], d[i]]);
                    let (result, ok) = T::of_f64(v as f64);
                    *dst = result;
                    fits &= ok;
                }
                fits
            }
            Self::Bytes(data, scale) => {
                let w = scale.bytes();
                scale.converter::<T>()(&data[start * w..end * w], out, scale)
            }
        }
    }

    /// Each axis gives the first pixel in the tile and output, their overlap
    /// and the output length. Visit the rows in order to preserve dithering.
    fn write_lines<T: Pixel>(&mut self, size: &[usize], cut: &[(usize, usize, usize, usize)], out: &mut [T]) -> bool {
        let lines: usize = cut[1..].iter().map(|c| c.2).product();
        let mut fits = true;
        for line in 0..lines {
            let (mut left, mut from, mut to) = (line, cut[0].0, cut[0].1);
            let (mut a, mut b) = (size[0], cut[0].3);
            for (i, c) in cut.iter().enumerate().skip(1) {
                let n = left % c.2;
                left /= c.2;
                from += (c.0 + n) * a;
                to += (c.1 + n) * b;
                a *= size[i];
                b *= c.3;
            }
            fits &= self.write(from, &mut out[to..to + cut[0].2]);
        }
        fits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shuffled_float_planes_preserve_sign_specials_and_partial_row_offsets() {
        let v = [
            f32::from_bits(0x7fc00042),
            -0.0,
            0.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::from_bits(1),
            f32::MAX,
            -1.5,
            256.0,
            127.0,
            255.0,
        ];
        let bytes: Vec<_> = (0..4).flat_map(|i| v.iter().map(move |x| x.to_be_bytes()[i])).collect();
        let mut tile = Decoded::FloatPlanes(&bytes);
        let mut all = [0.0f32; 11];
        assert!(tile.write(0, &mut all));
        assert_eq!(all.map(f32::to_bits), v.map(f32::to_bits));
        let mut middle = [0.0f64; 7];
        assert!(tile.write(1, &mut middle));
        for (x, y) in middle.iter().zip(&v[1..]) {
            assert_eq!(x.to_bits(), f64::from(*y).to_bits());
        }
        let mut tail = [0u8; 2];
        assert!(!tile.write(8, &mut tail));
        assert!(tile.write(9, &mut tail));
        assert_eq!(tail, [127, 255]);
    }
    #[test]
    fn one_row_across_a_virtual_gibibyte_never_batches_the_whole_heap() {
        const SIDE: usize = 1024;
        const WIDTH: usize = 256 * SIDE;
        const BYTES: usize = SIDE * SIDE * 4;
        const TABLE: usize = 256 * 8;
        struct Virtual;
        impl ReadAt for Virtual {
            fn size(&self) -> std::io::Result<u64> {
                Ok((TABLE + 256 * BYTES) as u64)
            }
            fn read_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
                assert!(buf.len() <= 8 << 20);
                if offset == 0 {
                    for (i, p) in buf.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                        p[..4].copy_from_slice(&(BYTES as u32).to_be_bytes());
                        p[4..].copy_from_slice(&((i * BYTES) as u32).to_be_bytes());
                    }
                } else {
                    let first = (offset as usize - TABLE) / BYTES;
                    // Only the requested first line of each tile is populated.
                    for (i, block) in buf.chunks_mut(BYTES).enumerate() {
                        for (x, p) in block[..SIDE * 4].as_chunks_mut::<4>().0.iter_mut().enumerate() {
                            *p = (((first + i) * SIDE + x) as i32).to_be_bytes();
                        }
                    }
                }
                Ok(())
            }
        }
        let tiles = Tiles {
            exact: true,
            codec: Codec::Nothing,
            tile: vec![SIDE, SIDE],
            start: 0,
            row: 8,
            heap: (TABLE as u64, (256 * BYTES) as u64),
            packed: Some((0, 8)),
            gzipped: None,
            plain: None,
            scale: None,
            blank: None,
            dither: Dither::None,
            seed: 0,
            bitpix: 32,
            linear: None,
        };
        let mut line = vec![0i32; WIDTH];
        let scaling = Scaling::new(32, 1., 0., None).unwrap();
        assert!(tiles.region(&Virtual, 1, &[WIDTH, SIDE], &scaling, &[0..WIDTH, 0..1], &mut line).unwrap());
        assert!(line.iter().enumerate().all(|(i, &v)| v == i as i32));
    }
}
