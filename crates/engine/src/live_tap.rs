//! A live input deck's trim and its tap: the input's samples, after the
//! trim, copied for the screen (level meter, spectrum, scope). An
//! Overbridge deck's sound goes to its deck's tap too, as it is, and a
//! Digitone II's four track groups to the deck's four stem taps.
//!
//! On the audio thread: no allocation, no lock. The rings are made once
//! with the renderer; a full ring drops what does not fit. Nothing runs
//! for a deck that is not a live input.

use crate::{Controller, DECKS, STEMS};

/// Floats per deck in a tap's ring (stereo, interleaved): about a third
/// of a second at 48 kHz, many frames of the screen.
pub const TAP_CAPACITY: usize = 1 << 15;
/// How long the trim takes to reach a new value.
pub const RAMP_S: f32 = 0.02;
/// The highest trim the engine takes (+24 dB is about 15.8).
pub const MAX_GAIN: f32 = 16.0;

/// A gain that moves to a new value in a straight line over `RAMP_S`,
/// frame by frame, so turning the knob never clicks.
#[derive(Debug, Clone, Copy)]
pub struct GainRamp {
    current: f32,
    target: f32,
    step: f32,
    ramp_frames: f32,
}

impl GainRamp {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            current: 1.0,
            target: 1.0,
            step: 0.0,
            ramp_frames: (sample_rate as f32 * RAMP_S).max(1.0),
        }
    }

    /// Moves towards `gain` from where the ramp is now. A value that is not
    /// a number is taken as unity.
    pub fn set(&mut self, gain: f32) {
        let gain = if gain.is_finite() {
            gain.clamp(0.0, MAX_GAIN)
        } else {
            1.0
        };
        self.target = gain;
        self.step = (gain - self.current) / self.ramp_frames;
    }

    /// The gain applied to the last frame.
    pub fn current(&self) -> f32 {
        self.current
    }

    /// Applies the gain to stereo frames, ramping while it moves. At unity
    /// and still, the samples are left as they are, bit for bit.
    pub fn apply(&mut self, stereo: &mut [f32]) {
        if self.current.to_bits() == self.target.to_bits() {
            if self.current.to_bits() != 1.0f32.to_bits() {
                let gain = self.current;
                for x in stereo.iter_mut() {
                    *x *= gain;
                }
            }
            return;
        }
        for frame in stereo.as_chunks_mut::<2>().0 {
            self.current += self.step;
            let passed = if self.step > 0.0 {
                self.current >= self.target
            } else {
                self.current <= self.target
            };
            if passed {
                self.current = self.target;
                self.step = 0.0;
            }
            frame[0] *= self.current;
            frame[1] *= self.current;
        }
    }
}

/// The audio thread's side: each deck's trim, the ring its input goes
/// to, and its stems' rings (an Overbridge deck's track groups).
#[derive(Debug)]
pub struct Taps {
    rings: [rtrb::Producer<f32>; DECKS],
    stems: [[rtrb::Producer<f32>; STEMS]; DECKS],
    gains: [GainRamp; DECKS],
}

/// The screen's side: each deck's ring and its stems' rings.
#[derive(Debug)]
pub struct TapReaders {
    rings: [rtrb::Consumer<f32>; DECKS],
    stems: [[rtrb::Consumer<f32>; STEMS]; DECKS],
}

/// `N` rings of `TAP_CAPACITY`: their writing and their reading sides.
fn ring_set<const N: usize>() -> ([rtrb::Producer<f32>; N], [rtrb::Consumer<f32>; N]) {
    let (producers, consumers): (Vec<_>, Vec<_>) =
        (0..N).map(|_| rtrb::RingBuffer::new(TAP_CAPACITY)).unzip();
    (array(producers), array(consumers))
}

fn array<T, const N: usize>(items: Vec<T>) -> [T; N] {
    items
        .try_into()
        .unwrap_or_else(|_| unreachable!("made N of them"))
}

pub fn taps(sample_rate: u32) -> (Taps, TapReaders) {
    let (rings, readers) = ring_set::<DECKS>();
    let (stems, stem_readers): (Vec<_>, Vec<_>) = (0..DECKS).map(|_| ring_set::<STEMS>()).unzip();
    (
        Taps {
            rings,
            stems: array(stems),
            gains: [GainRamp::new(sample_rate); DECKS],
        },
        TapReaders {
            rings: readers,
            stems: array(stem_readers),
        },
    )
}

impl Taps {
    pub fn set_gain(&mut self, deck: usize, gain: f32) {
        if let Some(ramp) = self.gains.get_mut(deck) {
            ramp.set(gain);
        }
    }

    /// Trims a live deck's stereo input in place and copies it to the
    /// deck's ring, as much as fits.
    pub fn process(&mut self, deck: usize, stereo: &mut [f32]) {
        let (Some(ramp), Some(ring)) = (self.gains.get_mut(deck), self.rings.get_mut(deck)) else {
            return;
        };
        ramp.apply(stereo);
        write(ring, stereo);
    }

    /// Copies a deck's stereo sound to its ring, as much as fits, without
    /// touching it (an Overbridge deck: its box's main).
    pub fn copy(&mut self, deck: usize, stereo: &[f32]) {
        if let Some(ring) = self.rings.get_mut(deck) {
            write(ring, stereo);
        }
    }

    /// Copies one of a deck's stems (stereo), times `gain`, to the stem's
    /// ring, as much as fits. Written before the deck's own sound of the
    /// same block (`copy`), so the reader never finds the deck's sound
    /// ahead of its stems.
    pub fn copy_stem(&mut self, deck: usize, stem: usize, stereo: &[f32], gain: f32) {
        if let Some(ring) = self.stems.get_mut(deck).and_then(|s| s.get_mut(stem)) {
            write_scaled(ring, stereo, gain);
        }
    }
}

/// Whole frames of `stereo` into `ring`, as many as fit.
fn write(ring: &mut rtrb::Producer<f32>, stereo: &[f32]) {
    let n = ring.slots().min(stereo.len());
    let n = n - n % 2;
    if n > 0
        && let Ok(chunk) = ring.write_chunk_uninit(n)
    {
        chunk.fill_from_iter(stereo[..n].iter().copied());
    }
}

/// [`write`], each sample times `gain` (at unity, as it is).
fn write_scaled(ring: &mut rtrb::Producer<f32>, stereo: &[f32], gain: f32) {
    let n = ring.slots().min(stereo.len());
    let n = n - n % 2;
    if n > 0
        && let Ok(chunk) = ring.write_chunk_uninit(n)
    {
        chunk.fill_from_iter(stereo[..n].iter().map(|x| x * gain));
    }
}

/// Hands up to `floats` of what `ring` holds to `read` (one or two
/// pieces, oldest first) and takes them out.
fn read_up_to(ring: &mut rtrb::Consumer<f32>, floats: usize, read: &mut impl FnMut(&[f32])) {
    let n = ring.slots().min(floats);
    if let Ok(chunk) = ring.read_chunk(n) {
        let (a, b) = chunk.as_slices();
        read(a);
        if !b.is_empty() {
            read(b);
        }
        chunk.commit_all();
    }
}

impl Controller {
    /// Hands what a live input deck's tap holds to `read` (stereo,
    /// interleaved, oldest first, in one or two pieces) and empties it.
    pub fn read_live_input(&mut self, deck: usize, mut read: impl FnMut(&[f32])) {
        let Some(ring) = self.live_taps.rings.get_mut(deck) else {
            return;
        };
        let n = ring.slots();
        read_up_to(ring, n, &mut read);
    }

    /// An Overbridge deck's tap and its stems' together, in step: first
    /// each stem's samples (`read(Some(stem), samples)`), as many as the
    /// deck's own tap holds and no more (a stem's block whose deck's sound
    /// is not written yet waits for the next read), then the deck's sound
    /// (`read(None, samples)`), as `read_live_input` hands it.
    pub fn read_box_sound(&mut self, deck: usize, read: impl FnMut(Option<usize>, &[f32])) {
        self.live_taps.read_box(deck, read);
    }
}

impl TapReaders {
    /// [`Controller::read_box_sound`].
    pub(crate) fn read_box(&mut self, deck: usize, mut read: impl FnMut(Option<usize>, &[f32])) {
        let (Some(ring), Some(stems)) = (self.rings.get_mut(deck), self.stems.get_mut(deck)) else {
            return;
        };
        let n = ring.slots();
        for (k, stem_ring) in stems.iter_mut().enumerate() {
            read_up_to(stem_ring, n, &mut |s| read(Some(k), s));
        }
        read_up_to(ring, n, &mut |s| read(None, s));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    #[test]
    fn a_copy_reaches_the_reader_untouched_and_whole_frames_only() {
        let (mut taps, mut readers) = taps(RATE);
        taps.set_gain(1, 4.0);
        let sound: Vec<f32> = (0..9).map(|i| i as f32 * 0.1).collect();
        taps.copy(1, &sound);
        taps.copy(DECKS, &sound);
        let mut got = Vec::new();
        let ring = &mut readers.rings[1];
        let chunk = ring.read_chunk(ring.slots()).unwrap();
        got.extend(chunk);
        assert_eq!(got, sound[..8], "no gain, the odd sample left out");
    }

    /// A deck's stems reach the reader with the deck's sound, in step: no
    /// more of a stem than of the deck's sound, the rest kept for the next
    /// read; each stem times its gain.
    #[test]
    fn a_box_s_stems_come_in_step_with_its_sound() {
        let (mut taps, mut readers) = taps(RATE);
        let block = |k: f32| -> Vec<f32> { (0..8).map(|i| k + i as f32).collect() };
        for s in 0..STEMS {
            taps.copy_stem(2, s, &block(10.0 * s as f32), 1.0);
        }
        taps.copy(2, &block(100.0));
        // The next block's stems are written, its sound not yet.
        for s in 0..STEMS {
            taps.copy_stem(2, s, &block(1_000.0), 0.5);
        }
        taps.copy_stem(DECKS, 0, &block(0.0), 1.0);
        taps.copy_stem(2, STEMS, &block(0.0), 1.0);
        let mut stems: Vec<Vec<f32>> = vec![Vec::new(); STEMS];
        let mut main = Vec::new();
        readers.read_box(2, |part, x| match part {
            Some(s) => stems[s].extend_from_slice(x),
            None => main.extend_from_slice(x),
        });
        assert_eq!(main, block(100.0));
        for (s, got) in stems.iter().enumerate() {
            assert_eq!(*got, block(10.0 * s as f32), "stem {s}");
        }
        taps.copy(2, &block(200.0));
        let mut later = Vec::new();
        readers.read_box(2, |part, x| {
            if let Some(s) = part {
                later.extend(x.iter().map(|v| (s, *v)));
            }
        });
        let first: Vec<f32> = later.iter().filter(|(s, _)| *s == 0).map(|p| p.1).collect();
        let halved: Vec<f32> = block(1_000.0).iter().map(|x| x * 0.5).collect();
        assert_eq!(first, halved, "the waiting block, at its gain");
        assert_eq!(
            readers.stems[0][0].slots(),
            0,
            "another deck's stems untouched"
        );
    }

    #[test]
    fn at_unity_the_input_is_left_bit_for_bit() {
        let mut ramp = GainRamp::new(RATE);
        let input: Vec<f32> = (0..512).map(|i| (i as f32 * 0.37).sin() * 0.7).collect();
        let mut out = input.clone();
        ramp.apply(&mut out);
        ramp.set(1.0);
        ramp.apply(&mut out);
        assert!(
            input
                .iter()
                .zip(&out)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }

    #[test]
    fn a_turned_trim_ramps_without_a_step() {
        let mut ramp = GainRamp::new(RATE);
        // Steady input, the worst case for a click: any jump in the gain
        // shows as a jump between neighbouring samples.
        let mut out = vec![0.5f32; 2 * 4_800];
        ramp.set(4.0);
        ramp.apply(&mut out);
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let largest = left
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        // A step to 4× would jump by 1.5; the ramp moves 3 × 0.5 over
        // 960 frames.
        assert!(largest < 0.002, "largest step {largest}");
        assert!((left[0] - 0.5).abs() < 0.01, "starts where it was");
        assert!((left[left.len() - 1] - 2.0).abs() < 1e-6, "arrives");
        assert!((ramp.current() - 4.0).abs() < 1e-6);
        let arrived = left.iter().position(|&x| (x - 2.0).abs() < 1e-6).unwrap();
        let ramp_frames = (RATE as f32 * RAMP_S) as usize;
        assert!(arrived.abs_diff(ramp_frames) <= 2, "{arrived}");
    }

    #[test]
    fn a_trim_turned_mid_ramp_turns_back_from_where_it_is() {
        let mut ramp = GainRamp::new(RATE);
        let mut out = vec![1.0f32; 2 * 480];
        ramp.set(2.0);
        ramp.apply(&mut out);
        let halfway = ramp.current();
        assert!((halfway - 1.5).abs() < 0.01, "{halfway}");
        ramp.set(0.0);
        let mut next = vec![1.0f32; 2];
        ramp.apply(&mut next);
        assert!((next[0] - halfway).abs() < 0.01, "no jump back to unity");
    }

    #[test]
    fn nonsense_gains_stay_in_range() {
        let mut ramp = GainRamp::new(RATE);
        ramp.set(f32::NAN);
        let mut out = vec![1.0f32; 2 * 2_000];
        ramp.apply(&mut out);
        assert_eq!(ramp.current().to_bits(), 1.0f32.to_bits());
        ramp.set(1e9);
        ramp.apply(&mut out);
        assert!((ramp.current() - MAX_GAIN).abs() < 1e-3);
    }

    #[test]
    fn the_tap_drops_what_does_not_fit_and_keeps_the_frames_whole() {
        let (mut taps, readers) = taps(RATE);
        let mut block = vec![0.25f32; 2 * 1_000];
        for _ in 0..(TAP_CAPACITY / block.len() + 3) {
            taps.process(1, &mut block);
        }
        let held = readers.rings[1].slots();
        assert!(held <= TAP_CAPACITY && held % 2 == 0, "{held}");
        assert_eq!(readers.rings[0].slots(), 0, "only the deck's own ring");
        taps.process(DECKS + 3, &mut block);
    }
}
