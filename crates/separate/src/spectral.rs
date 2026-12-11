//! The spectrum the separation model reads, and the way back from the
//! spectra it returns. The model file holds only the network, so these run
//! here, on the processor, around it (on any device).
//!
//! Spectrum of one channel of a window: the window is extended by mirroring
//! (1536 samples before it, to 336 hops + 1536 after it), then again by half
//! a frame on each side; frames of 4096 samples every 1024, under a periodic
//! Hann window, scaled by 1/64; the top bin is dropped and frames 2 to 337
//! kept. The way back puts the top bin and two silent frames on each side
//! back, overlap-adds the windowed frames, divides by the summed squared
//! window and trims the extensions.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use crate::chunks::Geometry;

/// Frame length.
const N: usize = 4096;
const HOP: usize = N / 4;
/// Bins the model sees (the top one is dropped).
pub const BINS: usize = N / 2;
/// Mirrored samples before the window.
const PAD: usize = HOP / 2 * 3;
/// Frames dropped before the ones the model sees (and put back silent).
const SKIP: usize = 2;
/// Hops a frame covers.
const COVER: usize = N / HOP;

/// FFT plans and the window, made once per separator.
pub struct Spectral {
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    /// The summed squared window at each sample of a hop: every sample kept
    /// is covered by four frames.
    envelope: Vec<f32>,
    threads: usize,
    geometry: Geometry,
}

impl std::fmt::Debug for Spectral {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spectral")
            .field("threads", &self.threads)
            .finish_non_exhaustive()
    }
}

/// Periodic Hann window.
fn hann(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos()) as f32)
        .collect()
}

/// The bins of one frame (`BINS + 1`, as the transforms give and take
/// them) and a cache line more. A channel's frames lie one after the other,
/// so the spectrum, which holds each bin's frames side by side, is read or
/// written in order while the frames stay in the cache; the padding keeps
/// the same bin of neighbouring frames off the same places in it.
type Bins = [Complex<f32>; BINS_STRIDE];
const BINS_STRIDE: usize = BINS + 1 + 16;

/// Room for the bins of `frames` frames, seen as `Bins` through
/// `as_chunks_mut`.
fn frame_bins(frames: usize) -> Vec<Complex<f32>> {
    vec![Complex::new(0.0, 0.0); frames * BINS_STRIDE]
}

/// Where position `i` of a signal `len` samples long, mirrored at both ends
/// (the edge sample not repeated), reads.
fn mirror_index(i: isize, len: usize) -> usize {
    let last = len - 1;
    if i < 0 {
        i.unsigned_abs()
    } else if i as usize > last {
        2 * last - i as usize
    } else {
        i as usize
    }
}

/// A window extended as the spectrum wants it, read in place: mirrored by
/// `PAD` before and `after` samples after, then by half a frame on each
/// side.
struct Extended<'a> {
    x: &'a [f32],
    /// Length after the first extension.
    once: usize,
}

impl<'a> Extended<'a> {
    fn new(x: &'a [f32], after: usize) -> Self {
        Self {
            x,
            once: PAD + x.len() + after,
        }
    }

    /// The index in the window of extended sample `e`.
    fn source(&self, e: usize) -> usize {
        let i = mirror_index(e as isize - (N / 2) as isize, self.once);
        mirror_index(i as isize - PAD as isize, self.x.len())
    }

    /// The `N` extended samples from `start`, each times the window's
    /// value, into `out`.
    fn windowed(&self, start: usize, window: &[f32], out: &mut [f32]) {
        let first = N / 2 + PAD;
        if start >= first && start + N <= first + self.x.len() {
            let x = &self.x[start - first..start - first + N];
            for ((v, s), w) in out.iter_mut().zip(x).zip(window) {
                *v = s * w;
            }
        } else {
            for (j, (v, w)) in out.iter_mut().zip(window).enumerate() {
                *v = self.x[self.source(start + j)] * w;
            }
        }
    }
}

impl Spectral {
    /// For the windows of `quality`'s model. `threads`: how many channels
    /// are transformed at once (the values do not depend on it).
    pub fn for_quality(threads: usize, quality: crate::Quality) -> Self {
        Self::with_geometry(threads, quality.geometry())
    }

    /// For a window of the size of the model in use. `threads`: how many
    /// channels are transformed at once.
    pub(crate) fn with_geometry(threads: usize, geometry: Geometry) -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let window = hann(N);
        let envelope = (0..HOP)
            .map(|i| (0..N / HOP).map(|k| window[i + k * HOP].powi(2)).sum())
            .collect();
        Self {
            forward: planner.plan_fft_forward(N),
            inverse: planner.plan_fft_inverse(N),
            window,
            envelope,
            threads: threads.max(1),
            geometry,
        }
    }

    pub(crate) fn geometry(&self) -> Geometry {
        self.geometry
    }

    /// Length after both extensions: `frames + 2 * SKIP` frames.
    fn extended(&self) -> usize {
        self.geometry.frames() * HOP + 2 * PAD + N
    }

    /// Values in the spectrum of a window: (left re, left im, right re,
    /// right im) × bins × frames.
    pub fn spec_len(&self) -> usize {
        4 * BINS * self.geometry.frames()
    }

    /// The spectrum of a planar stereo window (`2 * SEGMENT` samples):
    /// `[channel re/im][bin][frame]`, `spec_len()` values.
    pub fn spectrum(&self, planar: &[f32]) -> Vec<f32> {
        let segment = self.geometry.segment;
        assert_eq!(planar.len(), 2 * segment, "one planar stereo window");
        let mut spec = vec![0.0f32; self.spec_len()];
        let (left, right) = spec.split_at_mut(self.spec_len() / 2);
        let _phase = crate::prep::Phase::begin("stems spectrum");
        let started = std::time::Instant::now();
        std::thread::scope(|s| {
            let run = |c: usize, out: &mut [f32]| {
                self.channel_spectrum(&planar[c * segment..(c + 1) * segment], out);
            };
            if self.threads > 1 {
                s.spawn(move || {
                    crate::threads::lower_for_stems();
                    run(1, right);
                });
                run(0, left);
            } else {
                run(0, left);
                run(1, right);
            }
        });
        crate::prep::record_spectrum(started.elapsed());
        spec
    }

    /// One channel: `out` is `[re/im][bin][frame]`. Every frame is
    /// transformed first, then the bins are written out bin by bin.
    fn channel_spectrum(&self, x: &[f32], out: &mut [f32]) {
        let frames = self.geometry.frames();
        let ext = Extended::new(x, PAD + frames * HOP - self.geometry.segment);
        debug_assert_eq!(ext.once + N, self.extended());
        let mut input = self.forward.make_input_vec();
        let mut scratch = self.forward.make_scratch_vec();
        let mut room = frame_bins(frames);
        let (bins, _) = room.as_chunks_mut::<BINS_STRIDE>();
        for (t, output) in bins.iter_mut().enumerate() {
            ext.windowed((t + SKIP) * HOP, &self.window, &mut input);
            self.forward
                .process_with_scratch(&mut input, &mut output[..=BINS], &mut scratch)
                .expect("buffer sizes come from the plan");
        }
        let scale = 1.0 / (N as f32).sqrt();
        let (re, im) = out.split_at_mut(BINS * frames);
        for (f, (re, im)) in re
            .chunks_exact_mut(frames)
            .zip(im.chunks_exact_mut(frames))
            .enumerate()
        {
            for ((r, i), output) in re.iter_mut().zip(im).zip(bins.iter()) {
                *r = output[f].re * scale;
                *i = output[f].im * scale;
            }
        }
    }

    /// Adds the sound of the stems' spectra (`[stem][channel re/im][bin][frame]`)
    /// to `stems` (`[stem][channel][SEGMENT]`).
    pub fn add_inverse(&self, spectra: &[f32], stems: &mut [f32]) {
        let (segment, frames) = (self.geometry.segment, self.geometry.frames());
        let parts = stems.len() / segment;
        assert_eq!(
            spectra.len(),
            parts * 2 * BINS * frames,
            "spectra for every stem channel"
        );
        let per = parts.div_ceil(self.threads);
        let _phase = crate::prep::Phase::begin("stems inverse");
        let started = std::time::Instant::now();
        let run = |outs: &mut [f32], ins: &[f32]| {
            let mut buffers = InverseBuffers::new(self.inverse.as_ref(), frames);
            for (out, spec) in outs.chunks_mut(segment).zip(ins.chunks(2 * BINS * frames)) {
                self.add_channel_inverse(spec, out, &mut buffers);
            }
        };
        if self.threads == 1 {
            // On the calling thread, at its priority.
            run(stems, spectra);
        } else {
            std::thread::scope(|s| {
                for (outs, ins) in stems
                    .chunks_mut(per * segment)
                    .zip(spectra.chunks(per * 2 * BINS * frames))
                {
                    s.spawn(move || {
                        crate::threads::lower_for_stems();
                        run(outs, ins);
                    });
                }
            });
        }
        crate::prep::record_inverse(started.elapsed());
    }

    /// One channel: `spec` is `[re/im][bin][frame]`. Every frame's bins
    /// are read first, bin by bin; the frames are then overlap-added in a
    /// ring of the `COVER` hops a frame covers: once the last frame over a
    /// hop is in, the hop is final and goes to `out`, so each sample gets
    /// the same additions, in the same order, as in a sum the length of the
    /// extended window.
    fn add_channel_inverse(&self, spec: &[f32], out: &mut [f32], buffers: &mut InverseBuffers) {
        let frames = self.geometry.frames();
        let first = N / 2 + PAD;
        let kept = first..first + self.geometry.segment;
        let InverseBuffers {
            inputs,
            frame,
            scratch,
            ring,
        } = buffers;
        let (inputs, _) = inputs.as_chunks_mut::<BINS_STRIDE>();
        gather_frames(spec, frames, inputs);
        ring.fill(0.0);
        for hop in 0..self.extended() / HOP {
            // The frame that starts at this hop, if any.
            if let Some(t) = hop.checked_sub(SKIP).filter(|&t| t < frames) {
                self.inverse
                    .process_with_scratch(&mut inputs[t][..=BINS], frame, scratch)
                    .expect("buffer sizes come from the plan");
                self.overlap_add(frame, hop, ring);
            }
            // No frame after this one reaches the hop: it is final.
            let at = hop % COVER * HOP;
            let span = hop * HOP..(hop + 1) * HOP;
            let (lo, hi) = (span.start.max(kept.start), span.end.min(kept.end));
            if lo < hi {
                let sums = &ring[at + lo - span.start..at + hi - span.start];
                let envelope = &self.envelope[lo - span.start..hi - span.start];
                for ((o, s), e) in out[lo - first..hi - first]
                    .iter_mut()
                    .zip(sums)
                    .zip(envelope)
                {
                    *o += s / e;
                }
            }
            ring[at..at + HOP].fill(0.0);
        }
    }

    /// Adds the windowed `frame`, which starts at hop `hop`, to the ring.
    fn overlap_add(&self, frame: &[f32], hop: usize, ring: &mut [f32]) {
        // realfft leaves the 1/N of the inverse out; the model's frames
        // carry 1/sqrt(N) from the forward side.
        let scale = 1.0 / (N as f32).sqrt();
        for q in 0..COVER {
            let at = (hop + q) % COVER * HOP;
            let part = q * HOP..(q + 1) * HOP;
            for ((acc, v), w) in ring[at..at + HOP]
                .iter_mut()
                .zip(&frame[part.clone()])
                .zip(&self.window[part])
            {
                *acc += v * w * scale;
            }
        }
    }
}

/// The buffers of the way back, made once per call and used for every
/// channel.
struct InverseBuffers {
    /// Every frame's bins, as the inverse transform takes them.
    inputs: Vec<Complex<f32>>,
    frame: Vec<f32>,
    scratch: Vec<Complex<f32>>,
    /// The sums of the `COVER` hops a frame covers: hop `h` at `h % COVER`.
    ring: Vec<f32>,
}

impl InverseBuffers {
    fn new(inverse: &dyn ComplexToReal<f32>, frames: usize) -> Self {
        Self {
            inputs: frame_bins(frames),
            frame: inverse.make_output_vec(),
            scratch: inverse.make_scratch_vec(),
            ring: vec![0.0; N],
        }
    }
}

/// One channel's spectrum (`[re/im][bin][frame]`, `frames` frames) as the
/// inverse transform's inputs, one per frame: the top bin silent and the
/// first bin's imaginary part zero.
fn gather_frames(spec: &[f32], frames: usize, inputs: &mut [Bins]) {
    let (re, im) = spec.split_at(BINS * frames);
    for (f, (re, im)) in re
        .chunks_exact(frames)
        .zip(im.chunks_exact(frames))
        .enumerate()
    {
        for ((input, &r), &i) in inputs.iter_mut().zip(re).zip(im) {
            input[f] = Complex::new(r, i);
        }
    }
    for input in inputs {
        input[0].im = 0.0;
        input[BINS] = Complex::new(0.0, 0.0);
    }
}

#[cfg(test)]
mod reference;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SEGMENT;
    use crate::chunks::LONG;

    const FRAMES: usize = LONG.frames();

    fn long(threads: usize) -> Spectral {
        Spectral::with_geometry(threads, LONG)
    }

    /// A few tones, well below the top bin (which the model drops).
    fn tones() -> Vec<f32> {
        (0..2 * SEGMENT)
            .map(|i| {
                let t = (i % SEGMENT) as f32 / 44_100.0;
                let c = (i / SEGMENT) as f32;
                [55.0, 220.0 + 3.0 * c, 1234.5, 7000.0]
                    .iter()
                    .map(|f| 0.2 * (std::f32::consts::TAU * f * t + c).sin())
                    .sum()
            })
            .collect()
    }

    #[test]
    fn mirrors_without_repeating_the_edge() {
        let read: Vec<usize> = (-2..5).map(|i| mirror_index(i, 3)).collect();
        assert_eq!(read, [2, 1, 0, 1, 2, 1, 0]);
    }

    #[test]
    fn the_overlapping_windows_sum_to_a_constant() {
        let sp = long(1);
        assert!(sp.envelope.iter().all(|e| (e - 1.5).abs() < 1e-5));
    }

    #[test]
    fn a_tone_lands_in_its_bin_with_the_model_scale() {
        let sp = long(2);
        let bin = 100;
        let planar: Vec<f32> = (0..2 * SEGMENT)
            .map(|i| (std::f32::consts::TAU * bin as f32 * (i % SEGMENT) as f32 / N as f32).cos())
            .collect();
        let spec = sp.spectrum(&planar);
        let t = FRAMES / 2;
        let mag = |c: usize, f: usize| {
            let re = spec[(2 * c) * BINS * FRAMES + f * FRAMES + t];
            let im = spec[(2 * c + 1) * BINS * FRAMES + f * FRAMES + t];
            re.hypot(im)
        };
        // sum of the window / 2, scaled by 1/sqrt(N): sqrt(N) / 4
        let want = (N as f32).sqrt() / 4.0;
        for c in 0..2 {
            assert!((mag(c, bin) - want).abs() < 1e-2 * want, "{}", mag(c, bin));
            assert!(mag(c, bin + 5) < 1e-3 * want);
        }
    }

    #[test]
    fn the_way_back_restores_the_window_away_from_its_ends() {
        let sp = long(3);
        let planar = tones();
        let spec = sp.spectrum(&planar);
        let mut back = vec![0.0f32; 2 * SEGMENT];
        sp.add_inverse(&spec, &mut back);
        // The two frames dropped at each end leave the first and last few
        // thousand samples short; the cross-fade with the neighbouring
        // windows covers those.
        let inner = 3 * N..SEGMENT - 3 * N;
        for c in 0..2 {
            let x = &planar[c * SEGMENT..(c + 1) * SEGMENT];
            let y = &back[c * SEGMENT..(c + 1) * SEGMENT];
            let err = inner
                .clone()
                .map(|i| (x[i] - y[i]).abs())
                .fold(0.0, f32::max);
            assert!(err < 1e-4, "channel {c}: {err}");
        }
    }

    #[test]
    fn the_way_back_adds_to_what_is_there() {
        let sp = long(2);
        let spec = vec![0.0f32; 2 * 2 * BINS * FRAMES];
        let mut stems = vec![0.25f32; 2 * SEGMENT];
        sp.add_inverse(&spec, &mut stems);
        assert!(stems.iter().all(|&v| (v - 0.25).abs() < 1e-7));
    }

    #[test]
    fn the_short_window_gives_168_frames_and_round_trips() {
        use crate::chunks::SHORT;
        let segment = SHORT.segment;
        let sp = Spectral::with_geometry(2, SHORT);
        assert_eq!(SHORT.frames(), 168);
        assert_eq!(sp.spec_len(), 4 * BINS * 168);
        let planar: Vec<f32> = (0..2 * segment)
            .map(|i| {
                let t = (i % segment) as f32 / 44_100.0;
                [55.0, 1234.5, 7000.0]
                    .iter()
                    .map(|f| 0.2 * (std::f32::consts::TAU * f * t).sin())
                    .sum()
            })
            .collect();
        let spec = sp.spectrum(&planar);
        assert_eq!(spec.len(), sp.spec_len());
        let mut back = vec![0.0f32; 2 * segment];
        sp.add_inverse(&spec, &mut back);
        for c in 0..2 {
            let x = &planar[c * segment..(c + 1) * segment];
            let y = &back[c * segment..(c + 1) * segment];
            let err = (3 * N..segment - 3 * N)
                .map(|i| (x[i] - y[i]).abs())
                .fold(0.0, f32::max);
            assert!(err < 1e-4, "channel {c}: {err}");
        }
    }
}
