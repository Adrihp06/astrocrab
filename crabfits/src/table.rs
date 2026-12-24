use crate::error::{Error, Result, damaged, request, unsupported};
use crate::header::Header;
use crate::parallel;
use crate::pixel::{Kind, Numbers, Pixel, Scaling, numbers};
use crate::source::ReadAt;
use std::ops::Range;

/// Description of a column.
#[derive(Debug, Clone)]
pub struct Column {
    /// `TTYPEn`
    pub name: String,
    /// `TUNITn`
    pub unit: Option<String>,
    /// Letter of the type in the standard: `L X B I J K A E D C M`; for ASCII tables, `A I F E D`.
    pub letter: char,
    /// Numbers (or characters, or bits) in each cell; the longest one if they vary.
    pub repeat: usize,
    /// Whether each row has its own length.
    pub variable: bool,
    /// `TDIMn`, the shape of each cell, fastest axis first.
    pub shape: Vec<usize>,
    pub(crate) offset: usize,
    pub(crate) width: usize,
    scale: f64,
    zero: f64,
    null: Option<i64>,
    null_text: Option<String>,
}

/// A table, binary or ASCII. Nothing is read until a column is asked for.
pub struct Table<'a, S: ?Sized> {
    source: &'a S,
    threads: usize,
    start: u64,
    /// Where cells of variable length are, and how many bytes they take.
    heap: (u64, u64),
    row: usize,
    rows: usize,
    ascii: bool,
    columns: Vec<Column>,
}

const CHUNK: usize = 256 * 1024;

/// Parses the columns of a table. The second value is the length of a row.
pub(crate) fn columns(h: &Header, ascii: bool) -> Result<Vec<Column>> {
    let fields = h.need("TFIELDS")?;
    if fields > 999 {
        return damaged("more than 999 columns");
    }
    let row = h.need("NAXIS1")?;
    let mut all = vec![];
    let mut offset = 0usize;
    for i in 1..=fields {
        let key = |k: &str| format!("{k}{i}");
        let form = h.text(&key("TFORM")).ok_or_else(|| Error::Damaged(format!("TFORM{i} is missing")))?;
        let form = form.trim();
        let wrong = || Error::Damaged(format!("TFORM{i} makes no sense: {form}"));
        let mut variable = false;
        let (letter, repeat, width);
        if ascii {
            letter = form.chars().next().filter(|c| "AIFED".contains(*c)).ok_or_else(wrong)?;
            width = form[1..].split('.').next().and_then(|w| w.parse().ok()).ok_or_else(wrong)?;
            repeat = if letter == 'A' { width } else { 1 };
            offset = h.need(&key("TBCOL"))?.checked_sub(1).ok_or_else(wrong)?;
        } else {
            let digits = form.len() - form.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let count = if digits == 0 { 1 } else { form[..digits].parse::<usize>().map_err(|_| wrong())? };
            let mut rest = form[digits..].chars();
            let mut kind = rest.next().ok_or_else(wrong)?;
            if matches!(kind, 'P' | 'Q') {
                variable = true;
                let long = kind == 'Q';
                kind = rest.next().ok_or_else(wrong)?;
                let most = rest.as_str().trim_start_matches('(').split(')').next().and_then(|n| n.parse().ok());
                repeat = most.unwrap_or(0);
                width = if count == 0 {
                    0
                } else if long {
                    16
                } else {
                    8
                };
            } else {
                repeat = count;
                width = if kind == 'X' {
                    count.div_ceil(8)
                } else {
                    count.checked_mul(size(kind).ok_or_else(wrong)?).ok_or_else(wrong)?
                };
            }
            letter = kind;
            size(letter).ok_or_else(wrong)?;
        }
        if offset.checked_add(width).is_none_or(|end| end > row) {
            return damaged(format!("column {i} goes beyond the row"));
        }
        let shape = h.text(&key("TDIM")).and_then(|t| {
            let t = t.trim().strip_prefix('(')?.strip_suffix(')')?.to_string();
            t.split(',').map(|n| n.trim().parse().ok()).collect::<Option<Vec<usize>>>()
        });
        let null_text = h.text(&key("TNULL"));
        all.push(Column {
            name: h.text(&key("TTYPE")).unwrap_or_default(),
            unit: h.text(&key("TUNIT")).filter(|u| !u.is_empty()),
            letter,
            repeat,
            variable,
            shape: shape.unwrap_or_else(|| vec![repeat]),
            offset,
            width,
            scale: h.float(&key("TSCAL"))?.unwrap_or(1.0),
            zero: h.float(&key("TZERO"))?.unwrap_or(0.0),
            null: null_text.as_ref().and_then(|t| t.trim().parse().ok()),
            null_text,
        });
        if !ascii {
            offset += width;
        }
    }
    Ok(all)
}

/// Bytes of one element.
fn size(letter: char) -> Option<usize> {
    Some(match letter {
        'L' | 'B' | 'A' | 'X' => 1,
        'I' => 2,
        'J' | 'E' => 4,
        'K' | 'D' | 'C' => 8,
        'M' => 16,
        _ => return None,
    })
}

/// Number of elements and place in the heap of a cell of variable length.
pub(crate) fn descriptor(cell: &[u8]) -> Result<(usize, u64)> {
    let (n, at) = match cell.len() {
        8 => {
            let n = |i: usize| u32::from_be_bytes([cell[i], cell[i + 1], cell[i + 2], cell[i + 3]]) as u64;
            (n(0), n(4))
        }
        16 => {
            let n = |b: &[u8]| b.iter().fold(0u64, |v, b| v << 8 | *b as u64);
            (n(&cell[..8]), n(&cell[8..]))
        }
        _ => return Ok((0, 0)),
    };
    usize::try_from(n).map(|n| (n, at)).map_err(|_| Error::Damaged("an impossible cell length".into()))
}

impl Column {
    /// How its numbers are stored, if they are numbers, and how many there are for each one of `repeat`.
    fn numbers(&self) -> Option<(Scaling, usize)> {
        let (bitpix, each) = match self.letter {
            'B' => (8, 1),
            'I' => (16, 1),
            'J' => (32, 1),
            'K' => (64, 1),
            'E' => (-32, 1),
            'D' => (-64, 1),
            'C' => (-32, 2),
            'M' => (-64, 2),
            _ => return None,
        };
        Some((Scaling::new(bitpix, self.scale, self.zero, self.null)?, each))
    }
}

/// Bytes reserved with care: a damaged header must not ask for all the memory.
pub(crate) fn reserve<T: Default + Clone>(n: usize) -> Result<Vec<T>> {
    let mut v: Vec<T> = vec![];
    if v.try_reserve_exact(n).is_err() {
        return request(format!("there is no memory for {n} numbers"));
    }
    drop(v);
    // Asked for again already full of zeros, which costs nothing until they are written.
    Ok(vec![T::default(); n])
}

impl<'a, S: ReadAt + ?Sized> Table<'a, S> {
    pub(crate) fn new(source: &'a S, threads: usize, h: &Header, start: u64, bytes: u64, ascii: bool) -> Result<Self> {
        if h.is_true("ZTABLE") {
            return unsupported("tables compressed with fpack; run `funpack` on it first");
        }
        let (row, rows) = (h.need("NAXIS1")?, h.need("NAXIS2")?);
        let main = (row as u64).checked_mul(rows as u64).filter(|n| *n <= bytes);
        let main = main.ok_or_else(|| Error::Damaged("the table does not fit in the file".into()))?;
        let theap = h.size("THEAP")?.map_or(main, |t| t as u64);
        let heap = (start + theap.min(bytes), bytes.saturating_sub(theap));
        Ok(Self { source, threads, start, heap, row, rows, ascii, columns: columns(h, ascii)? })
    }

    /// Number of rows.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// All the columns, in order.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// A column by its name; capital letters do not matter.
    pub fn column(&self, name: &str) -> Result<&Column> {
        let exact = self.columns.iter().find(|c| c.name == name);
        let found = exact.or_else(|| self.columns.iter().find(|c| c.name.eq_ignore_ascii_case(name)));
        found.ok_or_else(|| Error::Request(format!("there is no column {name:?}")))
    }

    /// Goes through the cells of a column, many rows at a time, each batch with its part of `out`.
    fn sweep<T: Send>(
        &self,
        c: &Column,
        rows: Range<usize>,
        each: usize,
        out: &mut [T],
        work: impl Fn(&[u8], &mut [T]) -> Result<()> + Sync,
    ) -> Result<()> {
        if each == 0 || rows.is_empty() || c.width == 0 {
            return Ok(());
        }
        // If the rest of the row is long, only the column is read.
        let sparse = self.row > 16 * 1024 && c.width * 4 < self.row;
        let step = (CHUNK / self.row.max(1)).max(1);
        let share = (rows.len() / (self.threads * 4)).max(step).next_multiple_of(step);
        let jobs: Vec<_> = out.chunks_mut(share * each).enumerate().collect();
        let few = rows.len() * self.row < 1 << 20;
        parallel::run(if few { 1 } else { self.threads }, jobs, Vec::new, |buffer, (i, out)| {
            for (k, out) in out.chunks_mut(step * each).enumerate() {
                let first = rows.start + i * share + k * step;
                let place = |row: usize| self.start + (row * self.row + c.offset) as u64;
                let n = out.len() / each;
                if sparse {
                    buffer.resize(c.width, 0);
                    for (r, o) in out.chunks_mut(each).enumerate() {
                        self.source.read_at(buffer, place(first + r))?;
                        work(buffer, o)?;
                    }
                } else {
                    // From the first cell to the end of the last one.
                    buffer.resize((n - 1) * self.row + c.width, 0);
                    self.source.read_at(buffer, place(first))?;
                    for (cell, o) in buffer.chunks(self.row).zip(out.chunks_mut(each)) {
                        work(&cell[..c.width], o)?;
                    }
                }
            }
            Ok(())
        })
    }

    fn fixed(&self, name: &str, rows: &Range<usize>) -> Result<&Column> {
        let c = self.column(name)?;
        if rows.start > rows.end || rows.end > self.rows {
            return request(format!("rows {rows:?} of a table with {}", self.rows));
        }
        if c.variable {
            return request(format!("the cells of {name:?} have different lengths: ask for them with `cell`"));
        }
        Ok(c)
    }

    /// All the numbers of a column, one row after another. Cells with several numbers give all of them;
    /// complex ones, the real and the imaginary part. Empty cells (`TNULLn`) are NaN.
    pub fn read<T: Pixel>(&self, name: &str) -> Result<Vec<T>> {
        self.read_rows(name, 0..self.rows)
    }

    /// The same, for some of the rows.
    pub fn read_rows<T: Pixel>(&self, name: &str, rows: Range<usize>) -> Result<Vec<T>> {
        let c = self.fixed(name, &rows)?;
        if self.ascii {
            let mut out = reserve(rows.len())?;
            self.sweep(c, rows, 1, &mut out, |cell, o| {
                o[0] = ascii_number(c, cell)?;
                Ok(())
            })?;
            return Ok(out);
        }
        let Some((s, each)) = c.numbers() else {
            return request(format!("{name:?} holds no numbers (type {})", c.letter));
        };
        let each = each * c.repeat;
        let total = rows.len().checked_mul(each).ok_or_else(|| Error::Damaged("an impossible table".into()))?;
        let mut out = reserve(total)?;
        let turn = s.converter::<T>();
        self.sweep(c, rows, each, &mut out, |cell, o| if turn(cell, o, &s) { Ok(()) } else { unfit(name) })?;
        Ok(out)
    }

    /// All the numbers of a column, in the type the file asks for.
    pub fn numbers(&self, name: &str) -> Result<Numbers> {
        let c = self.column(name)?;
        let kind = match (self.ascii, c.numbers()) {
            (true, _) if c.letter == 'I' && c.scale == 1.0 && c.zero == 0.0 && c.null_text.is_none() => Kind::I64,
            (true, _) => Kind::F64,
            (_, Some((s, _))) => s.natural(),
            _ => return request(format!("{name:?} holds no numbers (type {})", c.letter)),
        };
        Ok(numbers!(kind, T => self.read::<T>(name)?))
    }

    /// A column of text, without the spaces at the end of each cell.
    pub fn text(&self, name: &str) -> Result<Vec<String>> {
        let rows = 0..self.rows;
        let c = self.fixed(name, &rows)?;
        if c.letter != 'A' {
            return request(format!("{name:?} is not text (type {})", c.letter));
        }
        let mut out = reserve(rows.len())?;
        self.sweep(c, rows, 1, &mut out, |cell, o| {
            // A zero ends the text before its time.
            let end = cell.iter().position(|b| *b == 0).unwrap_or(cell.len());
            o[0] = String::from_utf8_lossy(&cell[..end]).trim_end().to_string();
            Ok(())
        })?;
        Ok(out)
    }

    /// A column of yes or no: logical ones (`L`, with `None` when it is not known) or bits (`X`).
    pub fn flags(&self, name: &str) -> Result<Vec<Option<bool>>> {
        let rows = 0..self.rows;
        let c = self.fixed(name, &rows)?;
        let total = rows.len().checked_mul(c.repeat);
        let mut out = reserve(total.ok_or_else(|| Error::Damaged("an impossible table".into()))?)?;
        let bits = match c.letter {
            'L' if !self.ascii => false,
            'X' => true,
            l => return request(format!("{name:?} is not of yes or no (type {l})")),
        };
        self.sweep(c, rows, c.repeat, &mut out, |cell, o| {
            for (i, o) in o.iter_mut().enumerate() {
                *o = if bits {
                    Some(cell[i / 8] >> (7 - i % 8) & 1 == 1)
                } else {
                    match cell[i] {
                        b'T' => Some(true),
                        b'F' => Some(false),
                        _ => None,
                    }
                };
            }
            Ok(())
        })?;
        Ok(out)
    }

    /// The numbers of one cell, which may have a length of its own.
    pub fn cell<T: Pixel>(&self, name: &str, row: usize) -> Result<Vec<T>> {
        let c = self.column(name)?;
        if !c.variable {
            return self.read_rows(name, row..row.saturating_add(1));
        }
        let Some((s, each)) = c.numbers() else {
            return request(format!("{name:?} holds no numbers (type {})", c.letter));
        };
        if row >= self.rows {
            return request(format!("row {row} of a table with {}", self.rows));
        }
        let mut cell = vec![0; c.width];
        self.source.read_at(&mut cell, self.start + (row * self.row + c.offset) as u64)?;
        let (n, at) = descriptor(&cell)?;
        let bytes = n.checked_mul(each * s.bytes()).filter(|b| at.saturating_add(*b as u64) <= self.heap.1);
        let bytes = bytes.ok_or_else(|| Error::Damaged("a cell outside the file".into()))?;
        let mut packed = reserve(bytes)?;
        self.source.read_at(&mut packed, self.heap.0 + at)?;
        let mut out = reserve(n * each)?;
        if s.converter::<T>()(&packed, &mut out, &s) { Ok(out) } else { unfit(name) }
    }
}

fn unfit<T>(name: &str) -> Result<T> {
    request(format!("some numbers of {name:?} do not fit in the type asked for, or are empty; try f64"))
}

fn ascii_number<T: Pixel>(c: &Column, cell: &[u8]) -> Result<T> {
    let text = std::str::from_utf8(cell).unwrap_or("?").trim();
    let empty = c.null_text.as_ref().is_some_and(|n| n.trim() == text);
    let (v, ok) = if empty {
        T::blank()
    } else if c.letter == 'I' && c.scale == 1.0 && c.zero == 0.0 && !text.is_empty() {
        T::of_i64(text.parse().map_err(|_| Error::Damaged(format!("not a whole number: {text:?}")))?)
    } else {
        // Blanks are zero, and the point may be implicit.
        let plain = text.replace(['D', 'd'], "E");
        let x: f64 = if text.is_empty() {
            0.0
        } else {
            plain.parse().map_err(|_| Error::Damaged(format!("not a number: {text:?}")))?
        };
        T::of_f64(x * c.scale + c.zero)
    };
    if ok { Ok(v) } else { unfit(&c.name) }
}
