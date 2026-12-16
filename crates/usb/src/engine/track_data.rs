//! The track facts blob (`trackData`, packed): the sample rate, the length in samples, the
//! key code and three loudness values, all big-endian, 44 bytes unpacked.

use super::bytes::{In, Out, pack, unpack};
use crate::{Result, format_error};

/// What the blob holds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TrackData {
    pub sample_rate: f64,
    pub samples: i64,
    /// The key code ([`super::convert::key_code`]); 0 when unknown.
    pub key: i32,
    /// Low, mid and high loudness, 0 when not measured.
    pub loudness: [f64; 3],
}

const LEN: usize = 44;

pub fn encode(d: &TrackData) -> Vec<u8> {
    let mut o = Out::default();
    o.f64_be(d.sample_rate);
    o.i64_be(d.samples);
    o.i32_be(d.key);
    for v in d.loudness {
        o.f64_be(v);
    }
    pack(&o.0)
}

pub fn decode(blob: &[u8]) -> Result<TrackData> {
    let raw = unpack(blob)?;
    if raw.len() != LEN {
        return Err(format_error(format!(
            "track data is {} bytes, not {LEN}",
            raw.len()
        )));
    }
    let mut r = In::new(&raw);
    Ok(TrackData {
        sample_rate: r.f64_be()?,
        samples: r.i64_be()?,
        key: r.i32_be()?,
        loudness: [r.f64_be()?, r.f64_be()?, r.f64_be()?],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let d = TrackData {
            sample_rate: 48_000.0,
            samples: 9_600_000,
            key: 21,
            loudness: [0.25, 0.5, 0.125],
        };
        let blob = encode(&d);
        assert_eq!(&blob[..4], &[0, 0, 0, 44]);
        assert_eq!(decode(&blob).expect("decode"), d);
        assert!(decode(&pack(&[0; 28])).is_err());
    }
}
