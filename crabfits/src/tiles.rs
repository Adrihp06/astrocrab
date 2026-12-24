//! Images packed in tiles inside a table (`fpack`, Astropy's `CompImageHDU`, most big archives).
use crate::error::{Error, Result, damaged, unsupported};
use crate::header::Header;
use crate::image::{From, Image, count, scaling};
use crate::pixel::{Kind, Pixel, Scaling, from_ints};
use crate::quantize::{Dither, Quantum, restore};
use crate::source::ReadAt;
use crate::table::{columns, descriptor};
use crate::{gzip, hcompress, parallel, plio, rice};
use flate2::Decompress;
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
    codec: Codec,
    tile: Vec<usize>,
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
struct Desk<T> {
    rows: Vec<u8>,
    heap: Vec<u8>,
    bytes: Vec<u8>,
    woven: Vec<u8>,
    ints: Vec<i32>,
    pixels: Vec<T>,
    inflate: Decompress,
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
    let seed = usize::try_from(seed - 1).ok().filter(|s| *s < 10_000);
    let t = Tiles {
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
        let desk = || Desk {
            rows: vec![],
            heap: vec![],
            bytes: vec![],
            woven: vec![],
            ints: vec![],
            pixels: vec![],
            inflate: Decompress::new(false),
        };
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
        desk: &mut Desk<T>,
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
        // Descriptors first, all of them at once.
        let ends = slabs.first().zip(slabs.last()).map(|(a, z)| (number(a, 0), number(z, many - 1)));
        let Some((low, high)) = ends else { return Ok(true) };
        let mut table = std::mem::take(&mut desk.rows);
        table.resize((high - low + 1) * self.row, 0);
        source.read_at(&mut table, self.start + (low * self.row) as u64)?;
        let row = |tile: usize| &table[(tile - low) * self.row..][..self.row];

        // Then the packed bytes, together if they are together in the file.
        let (mut from, mut to, mut sum) = (u64::MAX, 0, 0);
        for s in &slabs {
            for n in 0..many {
                let (_, at) = self.locate(row(number(s, n)))?;
                (from, to, sum) = (from.min(at.start), to.max(at.end), sum + at.end - at.start);
            }
        }
        let together = to.saturating_sub(from) <= sum * 2 + 65_536;
        let mut heap = std::mem::take(&mut desk.heap);
        if together && from < to {
            heap.resize((to - from) as usize, 0);
            source.read_at(&mut heap, self.heap.0 + from)?;
        }
        let mut fits = true;
        for slab in slabs {
            for n in 0..many {
                let tile = number(&slab, n);
                let (way, at) = self.locate(row(tile))?;
                let packed = if together {
                    &heap[(at.start.max(from) - from) as usize..][..(at.end - at.start) as usize]
                } else {
                    heap.resize((at.end - at.start) as usize, 0);
                    source.read_at(&mut heap, self.heap.0 + at.start)?;
                    &heap[..]
                };
                // Place of the tile in the image, and what is wanted of it.
                let mut left = n;
                let mut corner = Vec::with_capacity(k + 1);
                for s in &spans {
                    corner.push(s.start + left % s.len());
                    left /= s.len();
                }
                corner.push(slab.along.0);
                let size: Vec<usize> = (0..=k).map(|i| self.tile[i].min(shape[i] - corner[i] * self.tile[i])).collect();
                let pixels: usize = size.iter().product();
                if slab.out.len() == pixels && many == 1 {
                    fits &= self.unpack(way, packed, row(tile), tile, scaling, &mut slab.out[..], desk)?;
                    continue;
                }
                let mut whole = std::mem::take(&mut desk.pixels);
                // These codecs go in order, so they can stop at the last pixel that is wanted.
                let stops = way == Way::Codec && matches!(self.codec, Codec::Rice { .. } | Codec::Plio);
                let last = |i: usize| {
                    let end = if i == k { slab.along.1.end } else { ranges[i].end };
                    (end - corner[i] * self.tile[i]).min(size[i]) - 1
                };
                let useful = (0..=k).rev().fold(0, |n, i| n * size[i] + last(i)) + 1;
                whole.resize(if stops { useful } else { pixels }, T::default());
                fits &= self.unpack(way, packed, row(tile), tile, scaling, &mut whole, desk)?;
                paste(&whole, &size, &corner, &self.tile, &ranges[..k], &slab.along.1, slab.out);
                desk.pixels = whole;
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
    fn unpack<T: Pixel>(
        &self,
        way: Way,
        packed: &[u8],
        row: &[u8],
        tile: usize,
        scaling: &Scaling,
        out: &mut [T],
        desk: &mut Desk<T>,
    ) -> Result<bool> {
        // Real numbers that were rounded; the tiles that could not be are kept as they were.
        let quantum = match &self.scale {
            Some((scale, zero)) if way == Way::Codec => {
                let (mut scale, mut zero) = (scale.of(row), zero.of(row));
                if let Some((k, z)) = self.linear {
                    (scale, zero) = (scale * k, zero * k + z);
                }
                let blank = self.blank.map(|b| b.of(row) as i32);
                Some(Quantum { scale, zero, blank, dither: self.dither, seed: tile + self.seed })
            }
            _ => None,
        };
        let ints = &mut desk.ints;
        let bytes: &[u8] = match (way, self.codec) {
            (Way::Codec, codec @ (Codec::Rice { .. } | Codec::Plio | Codec::Hcompress { .. })) => {
                // Not cleared: every codec writes all of it, or fails.
                ints.resize(out.len(), 0);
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
                    Some(q) => restore(ints, out, &q),
                    None if self.bitpix < 0 => {
                        let all = Scaling { kind: Kind::I32, ..*scaling };
                        from_ints(ints, out, &all)
                    }
                    None => from_ints(ints, out, scaling),
                });
            }
            (Way::Plain, _) | (Way::Codec, Codec::Nothing) => packed,
            (Way::Gzip, _) | (Way::Codec, Codec::Gzip { .. }) => {
                desk.bytes.resize(out.len() * 8, 0);
                let n = gzip::tile(&mut desk.inflate, packed, &mut desk.bytes)?;
                if way == Way::Codec && self.codec == (Codec::Gzip { shuffled: true }) {
                    desk.woven.resize(n, 0);
                    gzip::unshuffle(&desk.bytes[..n], n / out.len(), &mut desk.woven);
                    &desk.woven
                } else {
                    &desk.bytes[..n]
                }
            }
        };
        // The size tells how wide the integers were written.
        let width = bytes.len() / out.len();
        if width * out.len() != bytes.len() || !matches!(width, 1 | 2 | 4 | 8) {
            return damaged("a tile of another size");
        }
        if let Some(q) = quantum {
            let wide = Scaling {
                kind: [Kind::U8, Kind::I16, Kind::I32, Kind::I64][width.ilog2() as usize],
                linear: None,
                blank: None,
            };
            ints.resize(out.len(), 0);
            if !wide.converter::<i32>()(bytes, ints, &wide) {
                return damaged("a quantized tile with numbers of more than 32 bits");
            }
            return Ok(restore(ints, out, &q));
        }
        if width == scaling.bytes() {
            return Ok(scaling.converter::<T>()(bytes, out, scaling));
        }
        if self.bitpix < 0 || width > 4 {
            return damaged("a tile with numbers of another width");
        }
        let kind = [Kind::U8, Kind::I16, Kind::I32][width.ilog2() as usize];
        let raw = Scaling { kind, linear: None, blank: None };
        ints.resize(out.len(), 0);
        raw.converter::<i32>()(bytes, ints, &raw);
        Ok(from_ints(ints, out, scaling))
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

/// Copies to the output the part of a tile that was asked for.
fn paste<T: Copy>(
    tile: &[T],
    size: &[usize],
    corner: &[usize],
    step: &[usize],
    ranges: &[Range<usize>],
    along: &Range<usize>,
    out: &mut [T],
) {
    let last = size.len() - 1;
    // For each axis: first pixel within the tile, first within the output, how many, and size of the output.
    let cut: Vec<_> = (0..=last)
        .map(|i| {
            let want = if i == last { along } else { &ranges[i] };
            let start = corner[i] * step[i];
            let (a, z) = (want.start.max(start), want.end.min(start + size[i]));
            (a - start, a - want.start, z - a, want.len())
        })
        .collect();
    let lines: usize = cut[1..].iter().map(|c| c.2).product();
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
        out[to..to + cut[0].2].copy_from_slice(&tile[from..from + cut[0].2]);
    }
}
