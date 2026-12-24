use fades_dsp::Smoothed;

use crate::curves::{FilterSetting, filter_setting};
use crate::{ChannelFilter, FilterModel};

pub const STEMS: usize = 4;

/// The loudest a stem's meter holds.
const PEAK_MAX: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StemControls {
    pub volume: f32,
    pub mute: bool,
    pub filter: f32,
    pub fx_send: f32,
}

impl Default for StemControls {
    fn default() -> Self {
        Self {
            volume: 1.0,
            mute: false,
            filter: 0.5,
            // All of it, so the FX units work on a deck that plays its
            // stems as on one that plays its track.
            fx_send: 1.0,
        }
    }
}

impl StemControls {
    /// Every stem's FX send at rest.
    pub fn default_sends() -> [f32; STEMS] {
        [Self::default().fx_send; STEMS]
    }

    pub fn route_gains(&self) -> (f32, f32) {
        if self.mute {
            return (0.0, 0.0);
        }
        (
            self.volume * self.fx_send,
            self.volume * (1.0 - self.fx_send),
        )
    }

    /// The filter knob as the bipolar amount the filter takes: -1 to 1,
    /// 0 at the knob's centre.
    fn filter_amount(&self) -> f32 {
        2.0 * self.filter.clamp(0.0, 1.0) - 1.0
    }

    /// Whether the filter is on: the knob is away from its centre (outside
    /// the dead zone the channel filters have). Derived from the knob, on
    /// screen and from a controller alike, so it is never stored.
    pub fn filter_active(&self) -> bool {
        filter_setting(self.filter_amount()) != FilterSetting::Off
    }

    /// Whether the stem is sent to the effects: the send is above 0.
    pub fn fx_active(&self) -> bool {
        self.fx_send > 0.0
    }

    fn filter_knob(&self) -> f32 {
        if self.filter_active() {
            self.filter_amount()
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone)]
pub struct StemStrip {
    rate: f64,
    controls: [StemControls; STEMS],
    filters: [ChannelFilter; STEMS],
    insert: [Smoothed; STEMS],
    bypass: [Smoothed; STEMS],
    /// How loud each stem is under its volume (after its filter), falling as
    /// the channel meters do. A stem that is not heard reads 0 in the end.
    peaks: [f32; STEMS],
    fall_per_frame: f32,
}

impl StemStrip {
    pub fn new(rate: f64) -> Self {
        let (insert, bypass) = StemControls::default().route_gains();
        let mut strip = Self {
            rate,
            controls: [StemControls::default(); STEMS],
            filters: std::array::from_fn(|_| ChannelFilter::new(rate)),
            insert: [Smoothed::new(insert, 0.01, rate); STEMS],
            bypass: [Smoothed::new(bypass, 0.01, rate); STEMS],
            peaks: [0.0; STEMS],
            fall_per_frame: crate::meter_fall(rate as f32),
        };
        for stem in 0..STEMS {
            strip.apply(stem);
        }
        strip
    }

    pub fn controls(&self) -> [StemControls; STEMS] {
        self.controls
    }

    /// Each stem's level before its volume, for its meter.
    pub fn peaks(&self) -> [f32; STEMS] {
        self.peaks
    }

    /// `frames` without stems to play: the meters fall.
    pub fn rest(&mut self, frames: usize) {
        let fall = self.fall_per_frame.powi(frames as i32);
        self.peaks = self.peaks.map(|held| held * fall);
    }

    /// A block in which the stems are not played (the deck plays its own
    /// mix while the controls rest) but their meters still follow them.
    /// Real-time safe.
    pub fn meter_only(&mut self, stems: [&[f32]; STEMS]) {
        self.rest(stems[0].len() / 2);
        for (peak, stem) in self.peaks.iter_mut().zip(stems) {
            *peak = stem.iter().fold(*peak, |m, x| m.max(x.abs())).min(PEAK_MAX);
        }
    }

    /// The stems whose gains are exactly 0 on both paths and settled there:
    /// nothing of them reaches the output, so the deck need not render them.
    pub fn silent_stems(&self) -> [bool; STEMS] {
        std::array::from_fn(|k| self.insert[k].is_silent() && self.bypass[k].is_silent())
    }

    pub fn set(&mut self, stem: usize, controls: StemControls) {
        if stem < STEMS {
            self.controls[stem] = controls;
            self.apply(stem);
        }
    }

    /// Forgets the sound in the filters and the meters, keeping the controls.
    pub fn reset(&mut self) {
        for filter in &mut self.filters {
            filter.reset();
        }
        self.peaks = [0.0; STEMS];
    }

    fn apply(&mut self, stem: usize) {
        let c = self.controls[stem];
        let (insert, bypass) = c.route_gains();
        self.insert[stem].set(insert);
        self.bypass[stem].set(bypass);
        self.filters[stem].set(c.filter_knob());
    }

    pub fn process(
        &mut self,
        stems: &mut [&mut [f32]],
        insert: &mut [f32],
        bypass: &mut [f32],
        (model, resonance): (FilterModel, f32),
    ) {
        insert.fill(0.0);
        bypass.fill(0.0);
        self.rest(insert.len() / 2);
        for (k, stem) in stems.iter_mut().enumerate().take(STEMS) {
            self.filters[k].process(stem, model, resonance, self.rate);
            let (frames, _) = stem.as_chunks::<2>();
            let (ins, _) = insert.as_chunks_mut::<2>();
            let (byp, _) = bypass.as_chunks_mut::<2>();
            let mut peak = self.peaks[k];
            for ((x, i), b) in frames.iter().zip(ins).zip(byp) {
                let gi = self.insert[k].tick();
                let gb = self.bypass[k].tick();
                for ch in 0..2 {
                    i[ch] += x[ch] * gi;
                    b[ch] += x[ch] * gb;
                    peak = peak.max(x[ch].abs());
                }
            }
            // A broken sample (not a number, or endless) never stays in the meter.
            self.peaks[k] = peak.min(PEAK_MAX);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_are_right() {
        let c = StemControls {
            volume: 0.8,
            fx_send: 0.0,
            ..StemControls::default()
        };
        assert_eq!(c.route_gains(), (0.0, 0.8), "no FX: all past the effects");
        let fx = StemControls { fx_send: 0.25, ..c };
        let (i, b) = fx.route_gains();
        assert!((i - 0.2).abs() < 1e-6 && (b - 0.6).abs() < 1e-6);
        let muted = StemControls { mute: true, ..fx };
        assert_eq!(muted.route_gains(), (0.0, 0.0));
        let fresh = StemControls::default();
        assert_eq!(fresh.route_gains(), (1.0, 0.0), "all through the effects");
    }

    #[test]
    fn meters_follow_stems_that_are_not_played() {
        let mut strip = StemStrip::new(1_000.0);
        let a = [0.5f32; 16];
        let b = [-0.25f32; 16];
        let quiet = [0.0f32; 16];
        strip.meter_only([&a, &b, &quiet, &quiet]);
        assert_eq!(strip.peaks(), [0.5, 0.25, 0.0, 0.0]);
        strip.meter_only([&quiet; STEMS]);
        let held = strip.peaks();
        assert!(held[0] > 0.0 && held[0] < 0.5, "the meter falls: {held:?}");
    }

    #[test]
    fn a_strip_that_starts_over_shows_no_level() {
        let mut strip = StemStrip::new(1_000.0);
        let mut broken = [[0.5, f32::INFINITY, 0.5, 0.5]; STEMS];
        let mut stems = broken.each_mut().map(|s| &mut s[..]);
        let filter = (FilterModel::default(), 0.0);
        strip.process(&mut stems, &mut [0.0; 4], &mut [0.0; 4], filter);
        assert!(strip.peaks().iter().all(|&p| p > 0.0));
        strip.reset();
        assert_eq!(strip.peaks(), [0.0; STEMS]);
    }

    #[test]
    fn stems_sum_into_the_two_paths() {
        let rate = 1_000.0;
        let mut strip = StemStrip::new(rate);
        for (stem, fx_send) in [(0, 1.0), (1, 0.5), (2, 1.0)] {
            strip.set(
                stem,
                StemControls {
                    fx_send,
                    ..StemControls::default()
                },
            );
        }
        strip.set(
            3,
            StemControls {
                mute: true,
                ..StemControls::default()
            },
        );
        let frames = 200;
        let mut stems: Vec<Vec<f32>> = (0..STEMS)
            .map(|k| vec![(k + 1) as f32; 2 * frames])
            .collect();
        let mut views: Vec<&mut [f32]> = stems.iter_mut().map(Vec::as_mut_slice).collect();
        let (mut insert, mut bypass) = (vec![0.0; 2 * frames], vec![0.0; 2 * frames]);
        strip.process(
            &mut views,
            &mut insert,
            &mut bypass,
            (FilterModel::Standard, 0.0),
        );
        let last = 2 * frames - 1;
        assert!(
            (insert[last] - (1.0 + 1.0 + 3.0)).abs() < 1e-3,
            "{}",
            insert[last]
        );
        assert!((bypass[last] - 1.0).abs() < 1e-3, "{}", bypass[last]);
    }

    #[test]
    fn each_stem_has_its_level_before_its_volume_and_it_falls_at_rest() {
        let mut strip = StemStrip::new(1_000.0);
        let quiet = StemControls {
            volume: 0.1,
            ..StemControls::default()
        };
        strip.set(1, quiet);
        let mut stems: Vec<Vec<f32>> = (1..=STEMS).map(|k| vec![-0.2 * k as f32; 200]).collect();
        let mut views: Vec<&mut [f32]> = stems.iter_mut().map(Vec::as_mut_slice).collect();
        let (mut insert, mut bypass) = (vec![0.0; 200], vec![0.0; 200]);
        let filter = (FilterModel::Standard, 0.0);
        strip.process(&mut views, &mut insert, &mut bypass, filter);
        for (peak, level) in strip.peaks().into_iter().zip([0.2, 0.4, 0.6, 0.8]) {
            assert!((peak - level).abs() < 1e-3, "{:?}", strip.peaks());
        }
        let mut broken = [vec![f32::NAN; 200], vec![f32::INFINITY; 200]];
        let mut views: Vec<&mut [f32]> = broken.iter_mut().map(Vec::as_mut_slice).collect();
        let mut other = StemStrip::new(1_000.0);
        other.process(&mut views, &mut insert, &mut bypass, filter);
        assert!(other.peaks().iter().all(|p| p.is_finite()));
        strip.rest(1_000);
        assert!((strip.peaks()[3] - 0.08).abs() < 1e-3, "20 dB in a second");
    }

    #[test]
    fn a_stem_is_silent_once_its_gain_has_settled_at_zero() {
        let mut strip = StemStrip::new(1_000.0);
        assert_eq!(strip.silent_stems(), [false; STEMS]);
        let mute = StemControls {
            mute: true,
            ..StemControls::default()
        };
        strip.set(2, mute);
        strip.set(
            0,
            StemControls {
                volume: 0.0,
                ..StemControls::default()
            },
        );
        // Not yet: the gain is still ramping down.
        assert_eq!(strip.silent_stems(), [false; STEMS]);
        let mut stems = vec![vec![1.0f32; 2 * 500]; STEMS];
        let mut views: Vec<&mut [f32]> = stems.iter_mut().map(Vec::as_mut_slice).collect();
        let (mut insert, mut bypass) = (vec![0.0; 2 * 500], vec![0.0; 2 * 500]);
        strip.process(
            &mut views,
            &mut insert,
            &mut bypass,
            (FilterModel::Standard, 0.0),
        );
        assert_eq!(strip.silent_stems(), [true, false, true, false]);
        // Heard again as soon as it is asked for.
        strip.set(2, StemControls::default());
        assert_eq!(strip.silent_stems(), [true, false, false, false]);
    }

    #[test]
    fn a_stem_that_only_skips_the_effects_is_not_silent() {
        let mut strip = StemStrip::new(1_000.0);
        // No effects send: all of it goes past them, still heard.
        strip.set(
            1,
            StemControls {
                fx_send: 0.0,
                ..StemControls::default()
            },
        );
        let mut stems = vec![vec![1.0f32; 2 * 500]; STEMS];
        let mut views: Vec<&mut [f32]> = stems.iter_mut().map(Vec::as_mut_slice).collect();
        let (mut insert, mut bypass) = (vec![0.0; 2 * 500], vec![0.0; 2 * 500]);
        strip.process(
            &mut views,
            &mut insert,
            &mut bypass,
            (FilterModel::Standard, 0.0),
        );
        assert_eq!(strip.silent_stems(), [false; STEMS]);
    }

    #[test]
    fn the_filter_is_on_away_from_the_centre_and_off_in_its_dead_zone() {
        let at = |filter| StemControls {
            filter,
            ..StemControls::default()
        };
        assert!(!at(0.5).filter_active(), "centre: off");
        assert!(!at(0.504).filter_active() && !at(0.496).filter_active());
        assert!(at(0.52).filter_active() && at(0.48).filter_active());
        assert!(at(0.0).filter_active() && at(1.0).filter_active());
        assert!((at(0.1).filter_amount() + 0.8).abs() < 1e-6);
        assert!(at(0.5).filter_knob().abs() < f32::EPSILON, "off: untouched");
        assert!((at(0.1).filter_knob() + 0.8).abs() < 1e-6);
    }

    #[test]
    fn the_effects_send_is_on_above_zero_only() {
        let at = |fx_send| StemControls {
            fx_send,
            ..StemControls::default()
        };
        assert!(!at(0.0).fx_active());
        assert!(at(0.001).fx_active() && at(1.0).fx_active());
    }
}
