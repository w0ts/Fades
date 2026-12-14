//! A set's own binary encoding of its moves (pure): small values, written
//! the same on every platform. Each kind of value has a fixed number on
//! disk (never its place in the code), so reordering the code never changes
//! a file. Reading is tolerant:
//!
//! - a value cut short reads its missing tail as zeros (a field added at a
//!   payload's end reads as zero from an older file);
//! - a kind this version does not know makes the whole move unreadable
//!   (`None`): the caller skips it by its length and counts it.

/// Writes and reads one kind of value.
pub trait Wire: Sized {
    fn put(&self, w: &mut Vec<u8>);
    /// `None`: a kind this version does not know.
    fn get(r: &mut Reader<'_>) -> Option<Self>;
}

/// Reads values off a byte slice; past its end, every byte reads as zero.
#[derive(Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    pub fn byte(&mut self) -> u8 {
        let b = self.bytes.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        b
    }

    fn array<const N: usize>(&mut self) -> [u8; N] {
        std::array::from_fn(|_| self.byte())
    }

    /// An unsigned LEB128 number (at most ten bytes).
    pub fn varint(&mut self) -> u64 {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte();
            value |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                break;
            }
        }
        value
    }

    /// The bytes not read yet (none once past the end).
    pub fn rest(&self) -> &'a [u8] {
        self.bytes.get(self.at..).unwrap_or(&[])
    }

    /// Takes the next `len` bytes, as many as there are.
    pub fn take(&mut self, len: usize) -> &'a [u8] {
        let start = self.at.min(self.bytes.len());
        let end = start.saturating_add(len).min(self.bytes.len());
        self.at = start.saturating_add(len);
        &self.bytes[start..end]
    }

    /// Whether every byte has been read.
    pub fn done(&self) -> bool {
        self.at >= self.bytes.len()
    }
}

pub fn put_varint(w: &mut Vec<u8>, mut value: u64) {
    loop {
        let b = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            w.push(b);
            return;
        }
        w.push(b | 0x80);
    }
}

impl Wire for bool {
    fn put(&self, w: &mut Vec<u8>) {
        w.push(u8::from(*self));
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(r.byte() != 0)
    }
}

impl Wire for u8 {
    fn put(&self, w: &mut Vec<u8>) {
        w.push(*self);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(r.byte())
    }
}

macro_rules! wire_unsigned {
    ($($t:ty),*) => {$(
        impl Wire for $t {
            fn put(&self, w: &mut Vec<u8>) {
                put_varint(w, u64::from(*self));
            }
            fn get(r: &mut Reader<'_>) -> Option<Self> {
                <$t>::try_from(r.varint()).ok()
            }
        }
    )*};
}
wire_unsigned!(u16, u32);

impl Wire for u64 {
    fn put(&self, w: &mut Vec<u8>) {
        put_varint(w, *self);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(r.varint())
    }
}

impl Wire for usize {
    fn put(&self, w: &mut Vec<u8>) {
        put_varint(w, *self as u64);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Self::try_from(r.varint()).ok()
    }
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzigzag(u: u64) -> i64 {
    ((u >> 1) as i64) ^ -((u & 1) as i64)
}

impl Wire for i32 {
    fn put(&self, w: &mut Vec<u8>) {
        put_varint(w, zigzag(i64::from(*self)));
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Self::try_from(unzigzag(r.varint())).ok()
    }
}

impl Wire for i64 {
    fn put(&self, w: &mut Vec<u8>) {
        put_varint(w, zigzag(*self));
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(unzigzag(r.varint()))
    }
}

impl Wire for f32 {
    fn put(&self, w: &mut Vec<u8>) {
        w.extend_from_slice(&self.to_bits().to_le_bytes());
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(Self::from_bits(u32::from_le_bytes(r.array())))
    }
}

impl Wire for f64 {
    fn put(&self, w: &mut Vec<u8>) {
        w.extend_from_slice(&self.to_bits().to_le_bytes());
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(Self::from_bits(u64::from_le_bytes(r.array())))
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, w: &mut Vec<u8>) {
        match self {
            None => w.push(0),
            Some(v) => {
                w.push(1);
                v.put(w);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        match r.byte() {
            0 => Some(None),
            1 => T::get(r).map(Some),
            _ => None,
        }
    }
}

impl<T: Wire, const N: usize> Wire for [T; N] {
    fn put(&self, w: &mut Vec<u8>) {
        for v in self {
            v.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let mut out = Vec::with_capacity(N);
        for _ in 0..N {
            out.push(T::get(r)?);
        }
        out.try_into().ok()
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn put(&self, w: &mut Vec<u8>) {
        self.len().put(w);
        for v in self {
            v.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let len = usize::get(r)?;
        // Never trust a length past what the bytes can hold.
        if len > r.rest().len() {
            return None;
        }
        (0..len).map(|_| T::get(r)).collect()
    }
}

impl<A: Wire, B: Wire> Wire for (A, B) {
    fn put(&self, w: &mut Vec<u8>) {
        self.0.put(w);
        self.1.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some((A::get(r)?, B::get(r)?))
    }
}

/// An enum's `Wire`, each variant under a fixed number. Variants are
/// written `n => Name`, `n => Name(a: T, b: U)` or `n => Name { f: T }`;
/// `skip [patterns]` lists those never written (the encoder is told by a
/// `false`).
macro_rules! wire_enum {
    ($ty:ty { $( $tag:literal => $v:ident $( ( $($a:ident : $at:ty),* ) )? $( { $($f:ident : $ft:ty),* } )? ),* $(,)? } $( skip [ $($skip:pat),* ] )?) => {
        impl $crate::journal::wire::WireEnum for $ty {
            fn put_enum(&self, w: &mut Vec<u8>) -> bool {
                match self {
                    $( Self::$v $( ( $($a),* ) )? $( { $($f),* } )? => {
                        $crate::journal::wire::put_varint(w, $tag);
                        $( $( $crate::journal::wire::Wire::put($a, w); )* )?
                        $( $( $crate::journal::wire::Wire::put($f, w); )* )?
                        true
                    } )*
                    $( $( $skip => false, )* )?
                }
            }
            fn get_enum(r: &mut $crate::journal::wire::Reader<'_>) -> Option<Self> {
                Some(match r.varint() {
                    $( $tag => Self::$v $( ( $( <$at as $crate::journal::wire::Wire>::get(r)? ),* ) )? $( { $( $f: <$ft as $crate::journal::wire::Wire>::get(r)? ),* } )?, )*
                    _ => return None,
                })
            }
        }
        impl $crate::journal::wire::Wire for $ty {
            fn put(&self, w: &mut Vec<u8>) {
                if !$crate::journal::wire::WireEnum::put_enum(self, w) {
                    // Never written in a set: a zero no variant has.
                    $crate::journal::wire::put_varint(w, 0);
                }
            }
            fn get(r: &mut $crate::journal::wire::Reader<'_>) -> Option<Self> {
                <Self as $crate::journal::wire::WireEnum>::get_enum(r)
            }
        }
    };
}

/// A struct's `Wire`: its fields in the order given (new ones at the end).
macro_rules! wire_struct {
    ($ty:ident { $($f:ident : $ft:ty),* $(,)? }) => {
        impl $crate::journal::wire::Wire for $ty {
            fn put(&self, w: &mut Vec<u8>) {
                $( $crate::journal::wire::Wire::put(&self.$f, w); )*
            }
            fn get(r: &mut $crate::journal::wire::Reader<'_>) -> Option<Self> {
                Some(Self { $( $f: <$ft as $crate::journal::wire::Wire>::get(r)? ),* })
            }
        }
    };
}

pub(crate) use {wire_enum, wire_struct};

/// An enum written under fixed numbers (`wire_enum!`).
pub trait WireEnum: Sized {
    /// Writes the value; `false` for a variant never written in a set.
    fn put_enum(&self, w: &mut Vec<u8>) -> bool;
    fn get_enum(r: &mut Reader<'_>) -> Option<Self>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round<T: Wire + PartialEq + std::fmt::Debug>(v: T) {
        let mut w = Vec::new();
        v.put(&mut w);
        let mut r = Reader::new(&w);
        assert_eq!(T::get(&mut r), Some(v));
        assert!(r.done());
    }

    #[test]
    fn numbers_floats_and_options_come_back_as_they_went() {
        round(0u64);
        round(u64::MAX);
        round(300usize);
        round(-5i32);
        round(i64::MIN);
        round(0.1f32);
        let mut w = Vec::new();
        f64::from_bits(0x7ff8_0000_0000_0001).put(&mut w);
        let nan = f64::get(&mut Reader::new(&w)).map(f64::to_bits);
        assert_eq!(nan, Some(0x7ff8_0000_0000_0001), "a NaN keeps its bits");
        round(Some(-0.0f64));
        round(None::<f32>);
        round(vec![1u32, 2, 3]);
        round([Some(1.5f64), None]);
        round((true, 7u16));
    }

    #[test]
    fn a_value_cut_short_reads_its_tail_as_zeros() {
        let mut w = Vec::new();
        1.5f64.put(&mut w);
        let mut r = Reader::new(&w);
        assert_eq!(f64::get(&mut r), Some(1.5));
        assert_eq!(f32::get(&mut r), Some(0.0));
        assert_eq!(bool::get(&mut r), Some(false));
    }

    #[test]
    fn a_length_past_the_bytes_is_refused() {
        let mut w = Vec::new();
        put_varint(&mut w, 1_000_000);
        assert_eq!(Vec::<u8>::get(&mut Reader::new(&w)), None);
    }
}
