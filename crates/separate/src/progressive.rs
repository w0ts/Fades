//! Separation one window at a time, in any order: the stems of a stretch of
//! the track can be taken as soon as the windows over it are done, and they
//! equal, sample for sample, the stems of the whole track separated at once.
//!
//! The windows are those of a [`Plan`]: the fixed grid of the model's
//! geometry, unless a realtime job spaces them out while its separator is
//! near its limit ([`Progressive::set_overlap`]; the plan's module says how
//! the weights stay whole across the change). Without a change, the stems
//! are the whole track's, bit for bit; with one, they differ only around and
//! after the windows that were spaced out, until the windows are back on the
//! grid.

use std::ops::Range;
use std::sync::Arc;

use fades_analysis::signal::Resampler;
use fades_decode::Track;

use crate::chunks::{Geometry, OverlapAdd};
use crate::plan::{Overlap, Plan};
use crate::quality::Quality;
use crate::{MODEL_RATE, STEMS};

#[derive(Debug)]
pub struct Progressive {
    quality: Quality,
    track: Arc<Track>,
    to_model: Resampler,
    from_model: Resampler,
    model_frames: usize,
    windows: Plan,
    /// The spacing of the windows not taken yet.
    overlap: Overlap,
    done: Vec<bool>,
    /// Windows done or taken (sent to the model and not added yet): the
    /// choice of the next window and the lead count them as done.
    claimed: Vec<bool>,
    sum: OverlapAdd,
}

impl Progressive {
    /// A separation of `track` on the windows of `quality`: the model it is
    /// run with must be the same (`Separator::run` checks).
    pub fn new(track: Arc<Track>, quality: Quality) -> Self {
        let geometry = quality.geometry();
        let rate = track.sample_rate();
        let to_model = Resampler::new(rate, MODEL_RATE);
        let model_frames = to_model.output_len(track.frames());
        let windows = Plan::new(geometry, model_frames);
        Self {
            quality,
            to_model,
            from_model: Resampler::new(MODEL_RATE, rate),
            model_frames,
            done: vec![false; windows.len()],
            claimed: vec![false; windows.len()],
            windows,
            overlap: Overlap::Normal,
            sum: OverlapAdd::with_geometry(geometry, STEMS, 2, model_frames),
            track,
        }
    }

    pub fn quality(&self) -> Quality {
        self.quality
    }

    fn geometry(&self) -> Geometry {
        self.quality.geometry()
    }

    pub fn track(&self) -> &Arc<Track> {
        &self.track
    }

    pub fn windows(&self) -> usize {
        self.windows.len()
    }

    pub fn windows_done(&self) -> usize {
        self.done.iter().filter(|&&d| d).count()
    }

    pub fn is_complete(&self) -> bool {
        self.done.iter().all(|&d| d)
    }

    /// The window to run next: from the playhead (seconds) when there is
    /// one, else in order.
    pub fn next_window(&self, playhead_s: Option<f64>) -> Option<usize> {
        self.windows
            .next_window(&self.claimed, playhead_s.map(Self::model_frame))
    }

    /// The spacing of the windows not taken yet.
    pub fn overlap(&self) -> Overlap {
        self.overlap
    }

    /// Spaces the windows not taken yet at `overlap`: those after the
    /// first one past the last window taken (that one keeps its start, and
    /// every taken window its number and its neighbours). Whether the
    /// spacing changed.
    pub fn set_overlap(&mut self, overlap: Overlap) -> bool {
        if overlap == self.overlap {
            return false;
        }
        self.overlap = overlap;
        let free = self.claimed.iter().rposition(|&c| c).map_or(0, |k| k + 1);
        if free < self.windows.len() {
            self.windows.replan_after(free, overlap);
            // Every window from `free` on is neither done nor taken.
            self.done.resize(self.windows.len(), false);
            self.claimed.resize(self.windows.len(), false);
        }
        true
    }

    /// Where window `k` starts (at the model's rate): a window made ready
    /// ahead is for this start only.
    pub fn window_start(&self, k: usize) -> usize {
        self.windows.start(k)
    }

    /// Window `k` is on its way (sent to the model): `next_window` passes it
    /// over and `lead_s` counts it, until it is added or given back.
    pub fn take(&mut self, k: usize) {
        self.claimed[k] = true;
    }

    /// Window `k` will not be added after all (its run failed or was
    /// dropped): it is chosen again.
    pub fn give_back(&mut self, k: usize) {
        self.claimed[k] = self.done[k];
    }

    /// Seconds of stems ready, or on their way, from the playhead on.
    pub fn lead_s(&self, playhead_s: f64) -> f64 {
        let from = Self::model_frame(playhead_s);
        let end = self.windows.first_unready(&self.claimed, from);
        (end - from.min(end)) as f64 / f64::from(MODEL_RATE)
    }

    fn model_frame(seconds: f64) -> usize {
        (seconds.max(0.0) * f64::from(MODEL_RATE)) as usize
    }

    /// The model's input for window `k`: planar stereo, two windows of
    /// samples, zero after the end of the track.
    pub fn input(&self, k: usize) -> Vec<f32> {
        let _phase = crate::prep::Phase::begin("stems input");
        let segment = self.geometry().segment;
        let seg = self.windows.window(k);
        let mix = self
            .to_model
            .stereo_frames(self.track.samples(), seg.clone());
        let mut planar = vec![0.0f32; 2 * segment];
        for i in 0..seg.len() {
            planar[i] = mix[2 * i];
            planar[segment + i] = mix[2 * i + 1];
        }
        planar
    }

    /// Adds the model's output for window `k` (`[stem][channel][segment]`).
    /// A window is added once.
    pub fn add(&mut self, k: usize, stems: &[f32]) {
        self.claimed[k] = true;
        if std::mem::replace(&mut self.done[k], true) {
            return;
        }
        let _phase = crate::prep::Phase::begin("stems add");
        let seg = self.windows.window(k);
        let segment = self.geometry().segment;
        self.sum
            .add_planar(&seg, self.windows.weights(k), stems, segment);
    }

    /// Whether the stems of these frames (at the track's rate) are final.
    pub fn is_ready(&self, frames: Range<usize>) -> bool {
        let end = frames
            .end
            .min(self.from_model.output_len(self.model_frames));
        if frames.start >= end {
            return true;
        }
        let span = self.from_model.input_span(frames.start..end);
        let clamp = |i: isize| usize::try_from(i).unwrap_or(0).min(self.model_frames);
        self.windows
            .is_final(&self.done, clamp(span.start)..clamp(span.end))
    }

    /// Says that the stems of these frames (at the track's rate) were handed
    /// on and are not asked for again: the memory of the sum under them goes
    /// back once whole pages are done with. Ask `stems` only for frames not
    /// released.
    pub fn release(&mut self, frames: Range<usize>) {
        let end = frames
            .end
            .min(self.from_model.output_len(self.model_frames));
        if frames.start >= end {
            return;
        }
        let span = self.from_model.input_span(frames.start..end);
        let clamp = |i: isize| usize::try_from(i).unwrap_or(0).min(self.model_frames);
        let margin = self.from_model.input_span(0..2).len();
        self.sum.release(clamp(span.start)..clamp(span.end), margin);
    }

    /// The four stems of the whole track, the sum given back as they are
    /// taken (the two never both whole).
    pub fn into_stems(mut self) -> [Vec<f32>; STEMS] {
        const CHUNK: usize = 1 << 18;
        let frames = self.track.frames();
        let mut out: [Vec<f32>; STEMS] = std::array::from_fn(|_| Vec::with_capacity(2 * frames));
        for start in (0..frames).step_by(CHUNK) {
            let range = start..(start + CHUNK).min(frames);
            for (all, part) in out.iter_mut().zip(self.stems(range.clone())) {
                all.extend_from_slice(&part);
            }
            self.release(range);
        }
        out
    }

    /// Bytes the separation's sum holds now.
    pub fn sum_bytes(&self) -> usize {
        self.sum.bytes()
    }

    /// The four stems of these frames at the track's rate, interleaved,
    /// silent past the end of the separated audio. Ask only when ready.
    /// The sum under them is read once into a block and resampled from
    /// there, all stems and channels together: the same values, bit for bit,
    /// as reading the sum at every tap.
    pub fn stems(&self, frames: Range<usize>) -> [Vec<f32>; STEMS] {
        let len = self.model_frames;
        let out_len = self.from_model.output_len(len);
        let mut out: [Vec<f32>; STEMS] =
            std::array::from_fn(|_| Vec::with_capacity(2 * frames.len()));
        let real = frames.start.min(out_len)..frames.end.min(out_len);
        if !real.is_empty() {
            let span = self.from_model.input_span(real.clone());
            let clamp = |i: isize| usize::try_from(i).unwrap_or(0).min(len);
            let first = clamp(span.start);
            let block: Vec<[f32; 2 * STEMS]> = (first..clamp(span.end))
                .map(|i| std::array::from_fn(|l| self.sum.value(l / 2, i, l % 2)))
                .collect();
            self.from_model
                .frames_of(len, real, &block, first, |frame| {
                    for (t, stem) in out.iter_mut().enumerate() {
                        stem.extend_from_slice(&frame[2 * t..2 * t + 2]);
                    }
                });
        }
        for stem in &mut out {
            stem.resize(2 * frames.len(), 0.0);
        }
        out
    }
}

#[cfg(test)]
mod bench;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SEGMENT;
    use fades_analysis::signal::resample_stereo;

    /// A stand-in for the model: each stem is the input scaled, so the
    /// windows' cross-fades are exercised without the real model.
    pub(super) fn fake_run(job: &mut Progressive, k: usize) {
        let input = job.input(k);
        let segment = input.len() / 2;
        let out: Vec<f32> = (0..STEMS)
            .flat_map(|t| {
                let input = &input;
                (0..2).flat_map(move |c| {
                    (0..segment).map(move |i| input[c * segment + i] * (t + 1) as f32 * 0.25)
                })
            })
            .collect();
        job.add(k, &out);
    }

    /// The old way: the whole track at once.
    fn whole(track: &Track) -> [Vec<f32>; STEMS] {
        whole_with(track, crate::chunks::LONG)
    }

    /// The whole track at once on the fixed windows of `geometry`.
    fn whole_with(track: &Track, geometry: Geometry) -> [Vec<f32>; STEMS] {
        let rate = track.sample_rate();
        let mix = resample_stereo(track.samples(), rate, MODEL_RATE);
        let frames = mix.len() / 2;
        let mut sum = OverlapAdd::with_geometry(geometry, STEMS, 2, frames);
        for seg in geometry.segments(frames) {
            sum.add(&seg, |t, c, i| {
                mix[(seg.start + i) * 2 + c] * (t + 1) as f32 * 0.25
            });
        }
        let stems: Vec<Vec<f32>> = sum.finish();
        std::array::from_fn(|t| {
            let mut back = resample_stereo(&stems[t], MODEL_RATE, rate);
            back.resize(track.samples().len(), 0.0);
            back
        })
    }

    fn track(rate: u32, seconds: f32) -> Arc<Track> {
        let n = (rate as f32 * seconds) as usize;
        let samples = (0..n)
            .flat_map(|i| {
                let t = i as f32 / rate as f32;
                [(t * 440.0).sin() * 0.5, (t * 97.0).cos() * 0.3]
            })
            .collect();
        Arc::new(Track::from_stereo(rate, samples))
    }

    fn bits(x: &[f32]) -> Vec<u32> {
        x.iter().map(|v| v.to_bits()).collect()
    }

    #[test]
    fn stems_in_any_order_equal_the_whole_track_at_once() {
        for rate in [44_100, 48_000] {
            let track = track(rate, 20.0);
            let want = whole(&track);
            let mut job = Progressive::new(Arc::clone(&track), Quality::Long);
            assert!(job.windows() >= 4);
            let order: Vec<usize> = (0..job.windows()).rev().collect();
            let block = 30_000;
            let frames = track.frames();
            let mut got: [Vec<f32>; STEMS] = Default::default();
            let mut published = vec![false; frames.div_ceil(block)];
            for k in order {
                fake_run(&mut job, k);
                for (b, p) in published.iter_mut().enumerate() {
                    let range = b * block..((b + 1) * block).min(frames);
                    if !*p && job.is_ready(range.clone()) {
                        *p = true;
                        let stems = job.stems(range.clone());
                        for t in 0..STEMS {
                            got[t].resize(2 * frames, f32::NAN);
                            got[t][2 * range.start..2 * range.end].copy_from_slice(&stems[t]);
                        }
                    }
                }
            }
            assert!(job.is_complete() && published.iter().all(|&p| p));
            for t in 0..STEMS {
                assert_eq!(bits(&got[t]), bits(&want[t]), "{rate} Hz, stem {t}");
            }
        }
    }

    /// Whatever the order of the windows and wherever the playhead jumps,
    /// handing the blocks on and releasing them gives the very stems of the
    /// whole track, and the sum never holds the whole of it.
    #[test]
    fn paged_and_released_sums_equal_the_whole_track_for_any_seek_pattern() {
        const BLOCK: usize = 65_536;
        let patterns: [&[f64]; 3] = [&[0.0], &[20.0, 8.0, 3.0, 24.0, 14.0, 0.0], &[25.0, 1.0]];
        for rate in [44_100, 48_000] {
            let track = track(rate, 26.0);
            let want = whole(&track);
            let frames = track.frames();
            let mut all = Progressive::new(Arc::clone(&track), Quality::Long);
            while let Some(k) = all.next_window(None) {
                fake_run(&mut all, k);
            }
            let taken = all.into_stems();
            for t in 0..STEMS {
                assert_eq!(bits(&taken[t]), bits(&want[t]), "{rate} Hz into_stems {t}");
            }
            for pattern in patterns {
                let mut job = Progressive::new(Arc::clone(&track), Quality::Long);
                let mut got: [Vec<f32>; STEMS] =
                    std::array::from_fn(|_| vec![f32::NAN; 2 * frames]);
                let mut published = vec![false; frames.div_ceil(BLOCK)];
                let (mut n, mut peak) = (0, 0);
                while let Some(k) = job.next_window(Some(pattern[n % pattern.len()])) {
                    fake_run(&mut job, k);
                    peak = peak.max(job.sum_bytes());
                    n += 1;
                    for (b, p) in published.iter_mut().enumerate() {
                        let range = b * BLOCK..((b + 1) * BLOCK).min(frames);
                        if !*p && job.is_ready(range.clone()) {
                            *p = true;
                            let stems = job.stems(range.clone());
                            for t in 0..STEMS {
                                got[t][2 * range.start..2 * range.end].copy_from_slice(&stems[t]);
                            }
                            job.release(range);
                        }
                    }
                }
                assert!(published.iter().all(|&p| p));
                for t in 0..STEMS {
                    assert_eq!(
                        bits(&got[t]),
                        bits(&want[t]),
                        "{rate} Hz {pattern:?} stem {t}"
                    );
                }
                let whole_sum = 9 * 4 * (frames * MODEL_RATE as usize / rate as usize);
                let limit = if pattern.len() == 1 {
                    whole_sum / 2
                } else {
                    whole_sum
                };
                assert!(peak < limit, "peak {peak} of {whole_sum}");
                assert!(job.sum_bytes() < whole_sum / 4, "kept {}", job.sum_bytes());
            }
        }
    }

    #[test]
    fn nothing_is_ready_before_its_windows_run() {
        let track = track(48_000, 20.0);
        let mut job = Progressive::new(track, Quality::Long);
        assert!(!job.is_ready(0..10));
        assert!(job.is_ready(5..5));
        let k = job.next_window(Some(10.0)).unwrap();
        fake_run(&mut job, k);
        assert!(job.is_ready(500_000..501_000), "10.4 s, inside window {k}");
        assert!(!job.is_ready(0..10));
        assert!(job.lead_s(10.4) > 1.0);
        assert!(job.lead_s(1.0).abs() < f64::EPSILON);
        let again = job.windows_done();
        fake_run(&mut job, k);
        assert_eq!(job.windows_done(), again, "a window is added once");
    }

    #[test]
    fn a_taken_window_is_passed_over_until_added_or_given_back() {
        let track = track(44_100, 20.0);
        let mut job = Progressive::new(track, Quality::Long);
        assert_eq!(job.next_window(Some(0.0)), Some(0));
        let lead = job.lead_s(0.0);
        job.take(0);
        assert_eq!(
            job.next_window(Some(0.0)),
            Some(1),
            "window 0 is on its way"
        );
        assert!(job.lead_s(0.0) > lead, "and counts in the lead");
        assert!(
            !job.is_ready(0..10) && job.windows_done() == 0,
            "but is not done"
        );
        job.give_back(0);
        assert_eq!(job.next_window(Some(0.0)), Some(0));
        job.take(0);
        fake_run(&mut job, 0);
        job.give_back(0);
        assert_eq!(
            job.next_window(Some(0.0)),
            Some(1),
            "an added window stays done"
        );
        assert!(job.is_ready(0..10));
    }

    /// Every window from the playhead on, `switches` changing the spacing
    /// after so many windows; the stems of the whole track.
    fn separated(track: &Arc<Track>, switches: &[(usize, Overlap)]) -> [Vec<f32>; STEMS] {
        let mut job = Progressive::new(Arc::clone(track), Quality::Short);
        let mut n = 0;
        while let Some(k) = job.next_window(Some(0.0)) {
            for &(at, overlap) in switches {
                if at == n {
                    job.set_overlap(overlap);
                }
            }
            job.set_overlap(job.overlap());
            fake_run(&mut job, k);
            n += 1;
        }
        job.into_stems()
    }

    #[test]
    fn without_a_change_of_spacing_the_stems_are_the_fixed_windows_bit_for_bit() {
        let track = track(48_000, 30.0);
        let want = whole_with(&track, Quality::Short.geometry());
        let got = separated(&track, &[(3, Overlap::Normal)]);
        for t in 0..STEMS {
            assert_eq!(bits(&got[t]), bits(&want[t]), "stem {t}");
        }
    }

    /// An identity model across a change of spacing and back: the input
    /// comes back at every sample (no click at a seam), and once the
    /// windows are back on the grid the stems are the fixed windows' again.
    #[test]
    fn across_a_change_of_spacing_an_identity_model_gives_the_input_back() {
        let track = track(MODEL_RATE, 45.0);
        let samples = track.samples();
        let want = whole_with(&track, Quality::Short.geometry());
        let got = separated(&track, &[(2, Overlap::Reduced), (7, Overlap::Normal)]);
        for t in 0..STEMS {
            let scale = (t + 1) as f32 * 0.25;
            for (i, (&y, &x)) in got[t].iter().zip(samples).enumerate().skip(2) {
                assert!((y - x * scale).abs() < 1e-5, "stem {t} sample {i}: {y}");
            }
        }
        let mut job = Progressive::new(Arc::clone(&track), Quality::Short);
        for k in 0..7 {
            job.add(k, &vec![0.0; STEMS * 2 * Quality::Short.geometry().segment]);
            if k == 1 {
                job.set_overlap(Overlap::Reduced);
            }
        }
        job.set_overlap(Overlap::Normal);
        let segment = Quality::Short.geometry().segment;
        let same_from = 2 * (job.window_start(7) + 3 * segment);
        assert!(same_from < samples.len(), "the track goes on past it");
        for t in 0..STEMS {
            assert_ne!(bits(&got[t]), bits(&want[t]), "the spacing changed");
            assert_eq!(
                bits(&got[t][same_from..]),
                bits(&want[t][same_from..]),
                "stem {t}"
            );
        }
    }

    #[test]
    fn a_change_of_spacing_leaves_the_taken_windows_as_they_are() {
        let track = track(44_100, 60.0);
        let mut job = Progressive::new(track, Quality::Short);
        let before = job.windows();
        let out = vec![0.5; STEMS * 2 * Quality::Short.geometry().segment];
        for k in 0..3 {
            job.add(k, &out);
        }
        job.take(3);
        let starts: Vec<usize> = (0..=4).map(|k| job.window_start(k)).collect();
        assert!(job.set_overlap(Overlap::Reduced));
        assert!(!job.set_overlap(Overlap::Reduced), "once");
        assert_eq!(
            (0..=4).map(|k| job.window_start(k)).collect::<Vec<_>>(),
            starts
        );
        assert!(job.windows() < before, "{} of {before}", job.windows());
        assert_eq!(job.next_window(Some(0.0)), Some(4));
        job.add(3, &out);
        assert_eq!(job.windows_done(), 4);
        while let Some(k) = job.next_window(Some(0.0)) {
            job.add(k, &out);
        }
        assert!(job.is_complete() && job.is_ready(0..job.track().frames()));
    }

    #[test]
    fn the_short_quality_runs_on_the_short_windows() {
        let track = track(44_100, 20.0);
        let long = Progressive::new(Arc::clone(&track), Quality::Long);
        let mut short = Progressive::new(track, Quality::Short);
        assert_eq!(short.quality(), Quality::Short);
        assert_eq!(short.input(0).len(), 2 * Quality::Short.geometry().segment);
        assert_eq!(long.input(0).len(), 2 * SEGMENT);
        assert!(short.windows() > 2 * long.windows() - 2);
        let out = vec![0.5; STEMS * 2 * Quality::Short.geometry().segment];
        short.add(0, &out);
        assert_eq!(short.windows_done(), 1);
    }
}
