//! The overview waveform blob (`overviewWaveFormData`, packed, big-endian): the number of
//! points, written twice; the samples each point covers (a double); then a low, mid and
//! high byte per point, and one more such triple holding the loudest of each band.

use super::bytes::{In, Out, pack, unpack};
use crate::waveform::Waveform;
use crate::{Result, format_error};

/// Points the overview is drawn from.
pub const POINTS: usize = 1024;

/// What the blob holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Overview {
    pub samples_per_point: f64,
    /// Low, mid, high per point.
    pub points: Vec<[u8; 3]>,
    pub loudest: [u8; 3],
}

pub fn encode(d: &Overview) -> Vec<u8> {
    let mut o = Out::default();
    o.i64_be(d.points.len() as i64);
    o.i64_be(d.points.len() as i64);
    o.f64_be(d.samples_per_point);
    for p in d.points.iter().chain(std::iter::once(&d.loudest)) {
        o.0.extend_from_slice(p);
    }
    pack(&o.0)
}

pub fn decode(blob: &[u8]) -> Result<Overview> {
    let raw = unpack(blob)?;
    let mut r = In::new(&raw);
    let n = r.i64_be()?;
    if r.i64_be()? != n {
        return Err(format_error("overview point counts differ"));
    }
    let samples_per_point = r.f64_be()?;
    let n = r.count(n, 3)?;
    let points = (0..=n).map(|_| r.take::<3>()).collect::<Result<Vec<_>>>()?;
    let (loudest, points) = points
        .split_last()
        .ok_or_else(|| format_error("overview without its loudest point"))?;
    Ok(Overview {
        samples_per_point,
        points: points.to_vec(),
        loudest: *loudest,
    })
}

/// A band's byte from a height (0–31) and the band's share (0–7).
fn band(height: i32, share: i32) -> u8 {
    let v = f64::from(height.clamp(0, 31)) / 31.0 * f64::from(share.clamp(0, 7)) / 7.0;
    (v * 255.0).round() as u8
}

/// The columns of `n` that point `i` of [`POINTS`] covers; never empty.
fn span(i: usize, n: usize) -> std::ops::Range<usize> {
    let start = (i * n / POINTS).min(n - 1);
    let end = ((i + 1) * n / POINTS).clamp(start + 1, n);
    start..end
}

/// The overview of a track `samples` long from our waveform: the detail columns with their
/// colours when there are some, else the 400-column outline drawn in all three bands.
/// `None` when there is no waveform at all.
pub fn from_waveform(w: &Waveform, samples: f64) -> Option<Overview> {
    let columns: Vec<[u8; 3]> = if !w.detail.is_empty() && w.colour.len() >= w.detail.len() {
        w.detail
            .iter()
            .zip(&w.colour)
            .map(|(&h, &(r, g, b))| [band(h, r), band(h, g), band(h, b)])
            .collect()
    } else if !w.preview.is_empty() {
        w.preview
            .iter()
            .map(|&h| {
                let v = band(h, 7);
                [v, v, v]
            })
            .collect()
    } else {
        return None;
    };
    let points: Vec<[u8; 3]> = (0..POINTS)
        .map(|i| {
            columns[span(i, columns.len())]
                .iter()
                .fold([0; 3], |acc, c| std::array::from_fn(|k| acc[k].max(c[k])))
        })
        .collect();
    let loudest = points
        .iter()
        .fold([0; 3], |acc, c| std::array::from_fn(|k| acc[k].max(c[k])));
    Some(Overview {
        samples_per_point: samples.max(0.0) / POINTS as f64,
        points,
        loudest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let d = Overview {
            samples_per_point: 2_583.984_375,
            points: (0..POINTS)
                .map(|i| [(i % 256) as u8, 7, (255 - i % 256) as u8])
                .collect(),
            loudest: [255, 7, 255],
        };
        let blob = encode(&d);
        assert_eq!(decode(&blob).expect("decode"), d);
        assert_eq!(&blob[..4], &((24 + 3 * 1025) as u32).to_be_bytes());
    }

    #[test]
    fn our_waveform_becomes_1024_points_with_the_bands_from_the_colour() {
        let w = Waveform {
            preview: vec![31; 400],
            detail: vec![31; 300],
            colour: vec![(7, 0, 0); 150]
                .into_iter()
                .chain(vec![(0, 0, 7); 150])
                .collect(),
        };
        let o = from_waveform(&w, 88_200.0).expect("overview");
        assert_eq!(o.points.len(), POINTS);
        assert_eq!(o.points[0], [255, 0, 0]);
        assert_eq!(o.points[POINTS - 1], [0, 0, 255]);
        assert_eq!(o.loudest, [255, 0, 255]);
        assert!((o.samples_per_point - 88_200.0 / 1024.0).abs() < 1e-9);
        let outline = Waveform {
            preview: vec![0, 31],
            ..Waveform::default()
        };
        let o = from_waveform(&outline, 1.0).expect("outline");
        assert_eq!((o.points[0], o.points[POINTS - 1]), ([0; 3], [255; 3]));
        assert_eq!(from_waveform(&Waveform::default(), 1.0), None);
    }
}
