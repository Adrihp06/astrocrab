//! From the bytes of the file to numbers.

/// A type that pixels and table cells can be read into: every integer from 8 to 64 bits, `f32`, `f64`.
pub trait Pixel: Copy + Default + Send + Sync + sealed::Number + 'static {}

pub(crate) mod sealed {
    /// Each conversion says too whether the number survived it.
    pub trait Number: Sized {
        fn of_i32(v: i32) -> (Self, bool);
        fn of_i64(v: i64) -> (Self, bool);
        fn of_u64(v: u64) -> (Self, bool);
        fn of_f64(v: f64) -> (Self, bool);
        /// What stands for "no data".
        fn blank() -> (Self, bool);
    }
}
use sealed::Number;

macro_rules! whole {
    ($($t:ty),*) => {$(
        impl Pixel for $t {}
        impl Number for $t {
            #[inline(always)]
            fn of_i32(v: i32) -> (Self, bool) { let x = v as $t; (x, x as i32 == v && (x < (0 as $t)) == (v < 0)) }
            #[inline(always)]
            fn of_i64(v: i64) -> (Self, bool) { let x = v as $t; (x, x as i64 == v && (x < (0 as $t)) == (v < 0)) }
            #[inline(always)]
            fn of_u64(v: u64) -> (Self, bool) { let x = v as $t; (x, x as u64 == v && x >= (0 as $t)) }
            #[inline(always)]
            fn of_f64(v: f64) -> (Self, bool) { let x = v as $t; (x, x as f64 == v) }
            #[inline(always)]
            fn blank() -> (Self, bool) { (0, false) }
        }
    )*};
}
#[allow(unused_comparisons)]
mod whole {
    use super::*;
    whole!(u8, i8, u16, i16, u32, i32, u64, i64);
}

macro_rules! real {
    ($($t:ty),*) => {$(
        impl Pixel for $t {}
        impl Number for $t {
            #[inline(always)]
            fn of_i32(v: i32) -> (Self, bool) { (v as $t, true) }
            #[inline(always)]
            fn of_i64(v: i64) -> (Self, bool) { (v as $t, true) }
            #[inline(always)]
            fn of_u64(v: u64) -> (Self, bool) { (v as $t, true) }
            #[inline(always)]
            fn of_f64(v: f64) -> (Self, bool) { (v as $t, true) }
            #[inline(always)]
            fn blank() -> (Self, bool) { (<$t>::NAN, true) }
        }
    )*};
}
real!(f32, f64);

/// What the numbers of a file really are, once the FITS trick for unsigned integers is undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Kind {
    U8,
    I8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
}

/// How to go from stored numbers to real ones.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scaling {
    pub kind: Kind,
    /// (scale, zero), when the numbers have to be multiplied
    pub linear: Option<(f64, f64)>,
    /// Stored number that means "no data"
    pub blank: Option<i64>,
}

impl Scaling {
    pub fn new(bitpix: i64, scale: f64, zero: f64, blank: Option<i64>) -> Option<Self> {
        let plain = match bitpix {
            8 => Kind::U8,
            16 => Kind::I16,
            32 => Kind::I32,
            64 => Kind::I64,
            -32 => Kind::F32,
            -64 => Kind::F64,
            _ => return None,
        };
        let shifted = match (bitpix, zero) {
            (8, -128.0) => Some(Kind::I8),
            (16, 32_768.0) => Some(Kind::U16),
            (32, 2_147_483_648.0) => Some(Kind::U32),
            (64, 9_223_372_036_854_775_808.0) => Some(Kind::U64),
            _ => None,
        };
        let blank = blank.filter(|_| bitpix > 0);
        Some(match shifted.filter(|_| scale == 1.0) {
            Some(kind) => Self { kind, linear: None, blank },
            None => Self { kind: plain, linear: (scale != 1.0 || zero != 0.0).then_some((scale, zero)), blank },
        })
    }

    pub fn bytes(&self) -> usize {
        self.kind.bytes()
    }

    /// The type that holds the numbers without losing anything that matters.
    pub fn natural(&self) -> Kind {
        match (self.linear, self.kind) {
            (None, k) => k,
            (Some(_), Kind::U8 | Kind::I16 | Kind::F32) => Kind::F32,
            (Some(_), _) => Kind::F64,
        }
    }

    /// Function that turns stored bytes into numbers. It says whether all of them fitted.
    pub fn converter<T: Pixel>(&self) -> fn(&[u8], &mut [T], &Scaling) -> bool {
        match self.kind {
            Kind::U8 => from_u8,
            Kind::I8 => from_i8,
            #[cfg(all(target_arch = "x86_64", feature = "runtime-dispatch"))]
            Kind::I16 if self.linear.is_some() => scaled_i16,
            Kind::I16 => from_i16,
            Kind::U16 => from_u16,
            Kind::I32 => from_i32,
            Kind::U32 => from_u32,
            Kind::I64 => from_i64,
            Kind::U64 => from_u64,
            Kind::F32 => from_f32,
            Kind::F64 => from_f64,
        }
    }
}

impl Kind {
    pub(crate) fn bytes(self) -> usize {
        match self {
            Self::U8 | Self::I8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::I64 | Self::U64 | Self::F64 => 8,
        }
    }
}

macro_rules! stored {
    ($(#[$attr:meta])* $name:ident, $raw:ty, $n:literal, $flip:literal, $v:ty, $of:ident, $wide:ty) => {
        $(#[$attr])*
        fn $name<T: Pixel>(bytes: &[u8], out: &mut [T], s: &Scaling) -> bool {
            let cells = bytes.as_chunks::<$n>().0.iter().map(|b| <$raw>::from_be_bytes(*b));
            let mut fits = true;
            let mut put = |o: &mut T, (v, ok): (T, bool)| {
                *o = v;
                fits &= ok;
            };
            // A mark that the type cannot even hold marks nothing.
            let blank = s.blank.and_then(|b| <$raw>::try_from(b).ok());
            match (s.linear, blank) {
                (None, None) => {
                    out.iter_mut().zip(cells).for_each(|(o, x)| put(o, T::$of((x ^ $flip) as $v as $wide)));
                }
                (None, Some(b)) => out.iter_mut().zip(cells).for_each(|(o, x)| {
                    put(o, if x == b { T::blank() } else { T::$of((x ^ $flip) as $v as $wide) });
                }),
                (Some((k, z)), None) => {
                    out.iter_mut().zip(cells).for_each(|(o, x)| put(o, T::of_f64((x ^ $flip) as $v as f64 * k + z)));
                }
                (Some((k, z)), Some(b)) => out.iter_mut().zip(cells).for_each(|(o, x)| {
                    put(o, if x == b { T::blank() } else { T::of_f64((x ^ $flip) as $v as f64 * k + z) });
                }),
            }
            fits
        }
    };
}
stored!(from_u8, u8, 1, 0, u8, of_i64, i64);
stored!(from_i8, u8, 1, 0x80, i8, of_i64, i64);
stored!(
    #[inline(always)]
    from_i16,
    i16,
    2,
    0,
    i16,
    of_i64,
    i64
);

// Only the linear transform benefits from wider vectors here. Keep direct
// conversion and unsigned offsets on the existing portable path.
#[cfg(all(target_arch = "x86_64", feature = "runtime-dispatch"))]
#[multiversion::multiversion(targets("x86_64+avx2"))]
fn scaled_i16<T: Pixel>(bytes: &[u8], out: &mut [T], s: &Scaling) -> bool {
    from_i16(bytes, out, s)
}

stored!(from_u16, i16, 2, -0x8000, u16, of_i64, i64);
stored!(from_i32, i32, 4, 0, i32, of_i64, i64);
stored!(from_u32, i32, 4, -0x8000_0000, u32, of_i64, i64);
stored!(from_i64, i64, 8, 0, i64, of_i64, i64);
stored!(from_u64, i64, 8, -0x8000_0000_0000_0000, u64, of_u64, u64);

macro_rules! stored_real {
    ($name:ident, $raw:ty, $n:literal) => {
        fn $name<T: Pixel>(bytes: &[u8], out: &mut [T], s: &Scaling) -> bool {
            let cells = bytes.as_chunks::<$n>().0.iter().map(|b| <$raw>::from_be_bytes(*b) as f64);
            let mut fits = true;
            let mut put = |o: &mut T, (v, ok): (T, bool)| {
                *o = v;
                fits &= ok;
            };
            match s.linear {
                None => out.iter_mut().zip(cells).for_each(|(o, x)| put(o, T::of_f64(x))),
                Some((k, z)) => out.iter_mut().zip(cells).for_each(|(o, x)| put(o, T::of_f64(x * k + z))),
            }
            fits
        }
    };
}
stored_real!(from_f32, f32, 4);
stored_real!(from_f64, f64, 8);

/// The same from integers already unpacked by a tile codec.
pub(crate) fn from_ints<T: Pixel>(ints: &[i32], out: &mut [T], s: &Scaling) -> bool {
    let shift: i64 = match s.kind {
        Kind::I8 => -0x80,
        Kind::U16 => 0x8000,
        Kind::U32 => 0x8000_0000,
        _ => 0,
    };
    let mut fits = true;
    let mut put = |o: &mut T, (v, ok): (T, bool)| {
        *o = v;
        fits &= ok;
    };
    let blank = s.blank.and_then(|b| i32::try_from(b).ok());
    let cells = out.iter_mut().zip(ints);
    match (s.linear, blank) {
        // The usual case, in 32 bits: twice as many at a time.
        (None, None) if s.kind != Kind::U32 => {
            let shift = shift as i32;
            cells.for_each(|(o, x)| put(o, T::of_i32(x.wrapping_add(shift))));
        }
        (None, None) => cells.for_each(|(o, x)| put(o, T::of_i64(*x as i64 + shift))),
        (None, Some(b)) => {
            cells.for_each(|(o, x)| put(o, if *x == b { T::blank() } else { T::of_i64(*x as i64 + shift) }));
        }
        (Some((k, z)), None) => cells.for_each(|(o, x)| put(o, T::of_f64(*x as f64 * k + z))),
        (Some((k, z)), Some(b)) => {
            cells.for_each(|(o, x)| put(o, if *x == b { T::blank() } else { T::of_f64(*x as f64 * k + z) }));
        }
    }
    fits
}

/// Numbers in the type that the file itself asks for.
#[derive(Debug, Clone, PartialEq)]
#[allow(missing_docs)]
pub enum Numbers {
    U8(Vec<u8>),
    I8(Vec<i8>),
    I16(Vec<i16>),
    U16(Vec<u16>),
    I32(Vec<i32>),
    U32(Vec<u32>),
    I64(Vec<i64>),
    U64(Vec<u64>),
    F32(Vec<f32>),
    F64(Vec<f64>),
}

/// Runs an expression with `$t` bound to the type of `$kind` and wraps the vector it gives.
macro_rules! numbers {
    ($kind:expr, $t:ident => $e:expr) => {
        match $kind {
            Kind::U8 => {
                type $t = u8;
                Numbers::U8($e)
            }
            Kind::I8 => {
                type $t = i8;
                Numbers::I8($e)
            }
            Kind::I16 => {
                type $t = i16;
                Numbers::I16($e)
            }
            Kind::U16 => {
                type $t = u16;
                Numbers::U16($e)
            }
            Kind::I32 => {
                type $t = i32;
                Numbers::I32($e)
            }
            Kind::U32 => {
                type $t = u32;
                Numbers::U32($e)
            }
            Kind::I64 => {
                type $t = i64;
                Numbers::I64($e)
            }
            Kind::U64 => {
                type $t = u64;
                Numbers::U64($e)
            }
            Kind::F32 => {
                type $t = f32;
                Numbers::F32($e)
            }
            Kind::F64 => {
                type $t = f64;
                Numbers::F64($e)
            }
        }
    };
}
pub(crate) use numbers;
