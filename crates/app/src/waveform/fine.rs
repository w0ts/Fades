//! What a waveform zoomed in past its bins draws from: the decoded audio
//! itself, or, where the audio is not kept (the Track Editor's stem
//! lanes), a finer outline of it.

use fades_decode::Track;

use super::sample_range;

/// The frames of one bin of a [`FineOutline`]: 16 x finer than the
/// waveform's bins (under half a millisecond at 44.1 kHz). A 6-minute
/// track takes about 1 million of them, 4 MB.
pub const FINE_FRAMES: usize = 16;

/// Where a column shorter than a bin gets its outline.
pub trait Fine {
    /// The lowest and highest sample between the two times; `None`
    /// outside the track.
    fn outline(&self, from_s: f64, to_s: f64) -> Option<(f32, f32)>;
}

impl Fine for Track {
    fn outline(&self, from_s: f64, to_s: f64) -> Option<(f32, f32)> {
        sample_range(self, from_s, to_s)
    }
}

/// The lowest and highest sample (the middle of left and right) of every
/// [`FINE_FRAMES`] frames of a track, as 16-bit levels.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FineOutline {
    bins: Vec<[i16; 2]>,
    bin_s: f64,
}

/// A level as 16 bits, and back.
fn quantised(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
}

fn level(q: i16) -> f32 {
    f32::from(q) / f32::from(i16::MAX)
}

impl FineOutline {
    pub fn of(track: &Track) -> Self {
        let bins =
            track
                .samples()
                .chunks(FINE_FRAMES * 2)
                .map(|chunk| {
                    let (lo, hi) = chunk.as_chunks::<2>().0.iter().fold(
                        (0.0f32, 0.0f32),
                        |(lo, hi), &[l, r]| {
                            let s = l.midpoint(r);
                            (lo.min(s), hi.max(s))
                        },
                    );
                    [quantised(lo), quantised(hi)]
                })
                .collect();
        Self {
            bins,
            bin_s: FINE_FRAMES as f64 / f64::from(track.sample_rate().max(1)),
        }
    }
}

impl Fine for FineOutline {
    fn outline(&self, from_s: f64, to_s: f64) -> Option<(f32, f32)> {
        if self.bins.is_empty() || to_s <= 0.0 || self.bin_s <= 0.0 {
            return None;
        }
        let start = ((from_s.max(0.0) / self.bin_s) as usize).min(self.bins.len());
        let end = ((to_s / self.bin_s).ceil() as usize).clamp(start, self.bins.len());
        (start < end).then(|| {
            self.bins[start..end]
                .iter()
                .fold((0.0f32, 0.0f32), |(lo, hi), &[a, b]| {
                    (lo.min(level(a)), hi.max(level(b)))
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::Color32;

    use super::super::{FRAMES_PER_BIN, Peaks, WaveMode, WaveStyle, column, fine_column};
    use super::*;

    /// Where the click starts: half way through a 256-frame bin, on a
    /// fine bin's start.
    const CLICK: usize = 40 * FRAMES_PER_BIN + 128;

    /// One second of silence with a click of 0.8, `FINE_FRAMES` long, at
    /// frame `CLICK`.
    fn a_click() -> Track {
        let rate = 44_100;
        let mut samples = vec![0.0; 2 * rate];
        for s in &mut samples[2 * CLICK..2 * (CLICK + FINE_FRAMES)] {
            *s = 0.8;
        }
        Track::from_stereo(rate as u32, samples)
    }

    /// A stem lane's coarse waveform: the outline only.
    fn lane_peaks(track: &Track) -> Peaks {
        let mut peaks = Peaks::silent(track.frames(), track.sample_rate());
        peaks.fill(0, track.samples());
        peaks
    }

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn the_fine_outline_keeps_a_click_to_its_own_bins() {
        let track = a_click();
        let fine = FineOutline::of(&track);
        let at = |frame: usize| frame as f64 / 44_100.0;
        let click = fine.outline(at(CLICK), at(CLICK + FINE_FRAMES)).unwrap();
        assert!(close(click, (0.0, 0.8)), "{click:?}");
        let before = fine.outline(at(9_900), at(9_990)).unwrap();
        assert!(close(before, (0.0, 0.0)), "silence a few frames before");
        assert_eq!(fine.outline(2.0, 3.0), None, "after the end");
        assert_eq!(fine.outline(-1.0, -0.5), None, "before the start");
        assert_eq!(
            fine.bins.len(),
            44_100usize.div_ceil(FINE_FRAMES),
            "4 bytes each"
        );
    }

    #[test]
    fn zoomed_in_a_stem_lane_shows_its_click_as_a_narrow_spike() {
        let track = a_click();
        let (peaks, fine) = (lane_peaks(&track), FineOutline::of(&track));
        let style = WaveStyle {
            mode: WaveMode::Mono,
            colors: [Color32::RED; 3],
            direct: false,
        };
        let at = |frame: usize| frame as f64 / 44_100.0;
        // Columns of 8 frames: the click's, and one 64 frames before it,
        // in the same 256-frame bin.
        let bin_start = CLICK / FRAMES_PER_BIN * FRAMES_PER_BIN;
        let before = CLICK - 64;
        assert!(before >= bin_start, "the same bin");
        let spike = fine_column((&peaks, &fine), &style, at(CLICK), at(CLICK + 8));
        assert_eq!(spike.len(), 1);
        assert!((spike[0].top - 0.8).abs() < 1e-3, "{spike:?}");
        let beside = fine_column((&peaks, &fine), &style, at(before), at(before + 8));
        assert!(beside.is_empty(), "silent beside the click: {beside:?}");
        let coarse = column(&peaks, &style, at(before), at(before + 8));
        assert_eq!(coarse.len(), 1, "the bins alone draw the click there");
        // Zoomed out, the bins as before.
        assert_eq!(
            fine_column((&peaks, &fine), &style, 0.0, 0.1),
            column(&peaks, &style, 0.0, 0.1)
        );
    }
}
