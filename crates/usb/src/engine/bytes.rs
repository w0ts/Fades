//! The byte plumbing every blob shares: a writer and a reader for the big- and
//! little-endian fields, and the length-prefixed zlib wrapping most blobs come in.

use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

use crate::{Result, format_error};

/// The most a blob may unpack to (64 MiB): more is a damaged length, not a track.
const MOST_UNPACKED: usize = 64 << 20;

/// Builds a blob field by field.
#[derive(Debug, Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    pub fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    pub fn i32_be(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    pub fn i32_le(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn i64_be(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    pub fn i64_le(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn f64_be(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    pub fn f64_le(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    /// A one-byte length and the text's UTF-8 bytes, cut at a character so it fits.
    pub fn label(&mut self, text: &str) {
        let label = fit_label(text);
        self.u8(label.len() as u8);
        self.0.extend_from_slice(label.as_bytes());
    }
}

/// `text`, cut at a character boundary to at most 255 bytes.
pub fn fit_label(text: &str) -> &str {
    let mut end = text.len().min(255);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Reads a blob field by field; every read fails cleanly past the end.
#[derive(Debug)]
pub struct In<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> In<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let end = self.at + N;
        let bytes = self.data.get(self.at..end).ok_or_else(|| {
            format_error(format!("blob ends at {}, wanted {end}", self.data.len()))
        })?;
        self.at = end;
        let mut out = [0; N];
        out.copy_from_slice(bytes);
        Ok(out)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at + n;
        let bytes = self.data.get(self.at..end).ok_or_else(|| {
            format_error(format!("blob ends at {}, wanted {end}", self.data.len()))
        })?;
        self.at = end;
        Ok(bytes)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take::<1>()?[0])
    }
    pub fn i32_be(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.take()?))
    }
    pub fn i32_le(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take()?))
    }
    pub fn i64_be(&mut self) -> Result<i64> {
        Ok(i64::from_be_bytes(self.take()?))
    }
    pub fn i64_le(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.take()?))
    }
    pub fn f64_be(&mut self) -> Result<f64> {
        Ok(f64::from_be_bytes(self.take()?))
    }
    pub fn f64_le(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take()?))
    }
    pub fn label(&mut self) -> Result<String> {
        let n = usize::from(self.u8()?);
        Ok(String::from_utf8_lossy(self.bytes(n)?).into_owned())
    }

    /// A count read from the blob, refused when the rest could not hold that many items
    /// of at least `each` bytes.
    pub fn count(&mut self, raw: i64, each: usize) -> Result<usize> {
        let n = usize::try_from(raw).map_err(|_| format_error(format!("bad count {raw}")))?;
        if n.saturating_mul(each) > self.data.len() - self.at {
            return Err(format_error(format!("count {n} overruns the blob")));
        }
        Ok(n)
    }
}

/// `raw` as the packed blobs keep it: its length as four big-endian bytes, then zlib.
pub fn pack(raw: &[u8]) -> Vec<u8> {
    let len = u32::try_from(raw.len()).unwrap_or(u32::MAX);
    let mut z = ZlibEncoder::new(len.to_be_bytes().to_vec(), Compression::default());
    // Writing into a Vec cannot fail.
    let _ = z.write_all(raw);
    z.finish().unwrap_or_default()
}

/// The bytes a packed blob holds; empty for an empty blob or a zero length.
pub fn unpack(blob: &[u8]) -> Result<Vec<u8>> {
    if blob.is_empty() {
        return Ok(Vec::new());
    }
    let head: [u8; 4] = blob
        .get(..4)
        .and_then(|h| h.try_into().ok())
        .ok_or_else(|| format_error("packed blob shorter than its length"))?;
    let len = u32::from_be_bytes(head) as usize;
    if len == 0 {
        return Ok(Vec::new());
    }
    if len > MOST_UNPACKED {
        return Err(format_error(format!("packed blob claims {len} bytes")));
    }
    let mut out = Vec::with_capacity(len);
    ZlibDecoder::new(&blob[4..])
        .take(len as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| format_error(format!("packed blob: {e}")))?;
    if out.len() != len {
        return Err(format_error(format!(
            "packed blob holds {} bytes, says {len}",
            out.len()
        )));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packing_round_trips_and_says_its_length_first() {
        let raw: Vec<u8> = (0..1000u32).map(|i| (i % 7) as u8).collect();
        let packed = pack(&raw);
        assert_eq!(&packed[..4], &1000u32.to_be_bytes());
        assert_eq!(unpack(&packed).expect("unpack"), raw);
        assert_eq!(unpack(&[]).expect("empty"), Vec::<u8>::new());
        assert_eq!(unpack(&[0, 0, 0, 0]).expect("zero"), Vec::<u8>::new());
        assert!(unpack(&[0, 0, 0, 9, 1, 2]).is_err());
    }

    #[test]
    fn labels_are_cut_at_a_character() {
        let long = "é".repeat(200);
        assert_eq!(fit_label(&long).len(), 254);
        let mut out = Out::default();
        out.label("Drop");
        let mut r = In::new(&out.0);
        assert_eq!(r.label().expect("label"), "Drop");
        assert!(r.u8().is_err());
    }

    #[test]
    fn counts_that_overrun_are_refused() {
        let mut r = In::new(&[0; 10]);
        assert!(r.count(3, 4).is_err());
        assert_eq!(r.count(2, 4).expect("fits"), 2);
        assert!(r.count(-1, 1).is_err());
    }
}
