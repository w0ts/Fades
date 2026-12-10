//! Band-limited reading of a track at a fractional position.
//!
//! A Kaiser-windowed sinc, tabulated once. When the deck reads faster than the
//! output rate (pitch up, scratching, a file at a higher rate than the device),
//! the kernel is widened so content above the output's Nyquist frequency is
//! filtered out instead of folding back as aliases.

#[cfg(target_arch = "aarch64")]
use crate::resample_neon::Acc;

/// A stereo sum of `frame * weight`, in call order.
trait Accumulate {
    fn new() -> Self;
    fn add(&mut self, frame: [f32; 2], weight: f32);
    fn divided(self, total: f32) -> [f32; 2];
}

#[cfg(target_arch = "aarch64")]
impl Accumulate for Acc {
    #[inline]
    fn new() -> Self {
        Acc::new()
    }
    #[inline]
    fn add(&mut self, frame: [f32; 2], weight: f32) {
        Acc::add(self, frame, weight);
    }
    #[inline]
    fn divided(self, total: f32) -> [f32; 2] {
        Acc::divided(self, total)
    }
}

/// The scalar accumulator: what `resample_neon::Acc` does lane by lane, for
/// other targets and as the reference of the tests.
#[cfg(any(test, not(target_arch = "aarch64")))]
#[derive(Clone, Copy)]
struct ScalarAcc([f32; 2]);

#[cfg(any(test, not(target_arch = "aarch64")))]
impl Accumulate for ScalarAcc {
    #[inline]
    fn new() -> Self {
        Self([0.0; 2])
    }

    #[inline]
    fn add(&mut self, frame: [f32; 2], weight: f32) {
        self.0[0] += frame[0] * weight;
        self.0[1] += frame[1] * weight;
    }

    #[inline]
    fn divided(self, total: f32) -> [f32; 2] {
        [self.0[0] / total, self.0[1] / total]
    }
}

#[cfg(not(target_arch = "aarch64"))]
type Acc = ScalarAcc;

/// Zero crossings on each side of the kernel at full bandwidth.
const HALF: usize = 16;
/// Table points per zero crossing.
const OVERSAMPLE: usize = 256;
/// Kaiser window shape: about 90 dB of stopband.
const BETA: f64 = 9.0;
/// Passband edge as a fraction of the slower side's Nyquist frequency.
const PASSBAND: f64 = 0.97;
/// Fastest read speed filtered properly; faster reads reuse this kernel width.
const MAX_SPEED: f64 = 8.0;

/// Most taps one read has: both sides of the widest kernel, plus one.
const MAX_TAPS: usize = 2 * (HALF * MAX_SPEED as usize * 100 / 97 + 1) + 2;

/// The taps of the last read: when the next read has the same width and the
/// same fractional position (a keylock read at a constant step, the same
/// for every layer), its weights are the same bits, so they are not worked
/// out again.
///
/// A tap's distance to the position is exactly `(k - floor(pos)) - frac`
/// (both parts are exact), so the weights follow from the kernel's width
/// (`cutoff`), the fraction and the tap range alone.
#[derive(Debug)]
struct Taps {
    speed: u64,
    cutoff: f64,
    reach: f64,
    frac: u64,
    /// The last fraction that missed: a read that repeats it is worth caching.
    seen: u64,
    /// First tap relative to `floor(pos)`, and how many taps the range holds.
    first: isize,
    span: usize,
    /// The taps the table reaches, in order: offset from `floor(pos)` and weight.
    live: usize,
    offsets: [i16; MAX_TAPS],
    weights: [f32; MAX_TAPS],
    total: f32,
    valid: bool,
}

#[derive(Debug)]
pub struct Kernel {
    table: Box<[f32]>,
    taps: std::cell::RefCell<Box<Taps>>,
}

impl Kernel {
    /// Builds the table. Allocates: call it outside the audio callback.
    pub fn new() -> Self {
        let len = HALF * OVERSAMPLE + 2;
        let norm = bessel_i0(BETA);
        let table = (0..len)
            .map(|i| {
                let t = i as f64 / OVERSAMPLE as f64;
                if t >= HALF as f64 {
                    return 0.0;
                }
                let x = t / HALF as f64;
                let window = bessel_i0(BETA * (1.0 - x * x).sqrt()) / norm;
                (sinc(t) * window) as f32
            })
            .collect();
        let taps = Taps {
            speed: 0,
            cutoff: 1.0,
            reach: 0.0,
            frac: 0,
            seen: u64::MAX,
            first: 0,
            span: 0,
            live: 0,
            offsets: [0; MAX_TAPS],
            weights: [0.0; MAX_TAPS],
            total: 0.0,
            valid: false,
        };
        Self {
            table,
            taps: std::cell::RefCell::new(Box::new(taps)),
        }
    }

    /// The stereo frame at `pos` (in source frames) of the material read by
    /// `frame`, filtered for reading at `speed` source frames per output
    /// frame.
    #[inline]
    pub fn sample(&self, frame: impl Fn(isize) -> [f32; 2], pos: f64, speed: f64) -> [f32; 2] {
        let mut cache = self.taps.borrow_mut();
        let taps = &mut **cache;
        // The width follows from the speed alone.
        if !taps.valid || taps.speed != speed.to_bits() {
            let cutoff = PASSBAND / speed.abs().clamp(1.0, MAX_SPEED);
            taps.speed = speed.to_bits();
            taps.cutoff = cutoff;
            taps.reach = HALF as f64 / cutoff;
            taps.valid = false;
        }
        let (cutoff, reach) = (taps.cutoff, taps.reach);
        let first = (pos - reach).floor() as isize + 1;
        let last = (pos + reach).floor() as isize;
        let base = pos.floor();
        let span = (last - first + 1).max(0) as usize;
        // Far out or odd positions (and a range too wide for the cache) take
        // the plain path.
        if !base.is_finite() || base.abs() >= 1e12 || span > MAX_TAPS {
            drop(cache);
            return self.sample_direct(frame, pos, speed);
        }
        let base = base as isize;
        let frac = pos - pos.floor();
        let hit = taps.valid
            && taps.frac == frac.to_bits()
            && taps.first == first - base
            && taps.span == span;
        if !hit {
            // A fraction that does not repeat (a read at a changing step)
            // would only spoil the cache: it is read the plain way.
            if taps.seen != frac.to_bits() {
                taps.seen = frac.to_bits();
                drop(cache);
                return self.sample_direct(frame, pos, speed);
            }
            self.fill_taps(taps, cutoff, frac, first - base, span);
        }
        let mut acc = Acc::new();
        for (&offset, &weight) in taps.offsets[..taps.live].iter().zip(&taps.weights) {
            acc.add(frame(base + offset as isize), weight);
        }
        // Normalised per sample: a constant signal comes out exactly constant.
        if taps.total == 0.0 {
            return [0.0; 2];
        }
        acc.divided(taps.total)
    }

    /// `sample` with the scalar accumulator, whatever the target: the
    /// reference the NEON read is checked against.
    #[cfg(test)]
    fn sample_scalar(&self, frame: impl Fn(isize) -> [f32; 2], pos: f64, speed: f64) -> [f32; 2] {
        self.read::<ScalarAcc>(frame, pos, speed)
    }

    /// Works out the taps `sample` reads for this width, fraction and range.
    fn fill_taps(&self, taps: &mut Taps, cutoff: f64, frac: f64, first: isize, span: usize) {
        let scale = cutoff * OVERSAMPLE as f64;
        let mut total = 0.0f32;
        let mut live = 0;
        for offset in first..first + span as isize {
            let t = ((offset as f64 - frac).abs() * scale) as f32;
            let index = t as usize;
            if index + 1 >= self.table.len() {
                continue;
            }
            let frac = t - index as f32;
            let weight = self.table[index] + (self.table[index + 1] - self.table[index]) * frac;
            taps.offsets[live] = offset as i16;
            taps.weights[live] = weight;
            live += 1;
            total += weight;
        }
        taps.frac = frac.to_bits();
        taps.first = first;
        taps.span = span;
        taps.live = live;
        taps.total = total;
        taps.valid = true;
    }

    /// `sample` without the cache: every tap's weight worked out.
    #[inline]
    pub fn sample_direct(
        &self,
        frame: impl Fn(isize) -> [f32; 2],
        pos: f64,
        speed: f64,
    ) -> [f32; 2] {
        self.read::<Acc>(frame, pos, speed)
    }

    #[inline]
    fn read<A: Accumulate>(
        &self,
        frame: impl Fn(isize) -> [f32; 2],
        pos: f64,
        speed: f64,
    ) -> [f32; 2] {
        let cutoff = PASSBAND / speed.abs().clamp(1.0, MAX_SPEED);
        let reach = HALF as f64 / cutoff;
        let first = (pos - reach).floor() as isize + 1;
        let last = (pos + reach).floor() as isize;
        let scale = cutoff * OVERSAMPLE as f64;
        let mut acc = A::new();
        let mut total = 0.0f32;
        for k in first..=last {
            let t = ((k as f64 - pos).abs() * scale) as f32;
            let index = t as usize;
            if index + 1 >= self.table.len() {
                continue;
            }
            let frac = t - index as f32;
            let weight = self.table[index] + (self.table[index + 1] - self.table[index]) * frac;
            acc.add(frame(k), weight);
            total += weight;
        }
        // Normalised per sample: a constant signal comes out exactly constant.
        if total == 0.0 {
            return [0.0; 2];
        }
        acc.divided(total)
    }
}

impl Default for Kernel {
    fn default() -> Self {
        Self::new()
    }
}

fn sinc(t: f64) -> f64 {
    if t == 0.0 {
        1.0
    } else {
        let x = std::f64::consts::PI * t;
        x.sin() / x
    }
}

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let half = x / 2.0;
    for k in 1..50u32 {
        term *= half / f64::from(k);
        sum += term * term;
        if term * term < sum * 1e-17 {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame source with a little of everything.
    fn signal(k: isize) -> [f32; 2] {
        let x = k as f32;
        [
            (x * 0.37).sin() + (x * 1.9).cos() * 0.3,
            (x * 0.11).cos() * 0.8,
        ]
    }

    fn same(a: [f32; 2], b: [f32; 2]) -> bool {
        a[0].to_bits() == b[0].to_bits() && a[1].to_bits() == b[1].to_bits()
    }

    /// The cached read is the plain read, bit for bit, for every kind of
    /// step: constant (hits), varying (misses), fast, backwards, and a
    /// position that has gone round a long way.
    #[test]
    fn the_tap_cache_reads_the_same_bits() {
        let kernel = Kernel::new();
        let steps = [1.0, 0.91875, 1.0734, -1.0, 2.7, 7.9, 12.0, 0.25, -0.5];
        let starts = [0.0, 0.3, 17.125, 123_456.789, 3_000_000.5, 40_000_000.25];
        for step in steps {
            for start in starts {
                let mut pos = start;
                for _ in 0..600 {
                    let want = kernel.sample_direct(signal, pos, step);
                    assert!(same(kernel.sample(signal, pos, step), want), "{pos} {step}");
                    // Twice: the second read is a hit.
                    assert!(same(kernel.sample(signal, pos, step), want), "{pos} {step}");
                    pos += step;
                }
            }
        }
    }

    /// The NEON read is the scalar read, bit for bit (both channels, every
    /// step, fraction and start, the ends of a short buffer included). On
    /// other targets both sides are the scalar code.
    #[test]
    fn the_accumulator_reads_the_scalar_bits() {
        let kernel = Kernel::new();
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        // A short buffer: reads near and past its ends see the zeros outside.
        let noise: Vec<[f32; 2]> = (0..64)
            .map(|_| {
                [
                    (next() >> 40) as f32 / 8e6 - 1.0,
                    (next() >> 40) as f32 / 8e6 - 1.0,
                ]
            })
            .collect();
        let short = |k: isize| {
            usize::try_from(k)
                .ok()
                .and_then(|i| noise.get(i))
                .copied()
                .unwrap_or([0.0; 2])
        };
        for _ in 0..20_000 {
            let pos = (next() >> 20) as f64 / 1e11 - 40.0 + (next() % 3) as f64 * 0.0;
            let speed = [1.0, 1.0734, -1.0, 0.5, 2.7, 7.9, 12.0, 0.91875][(next() % 8) as usize];
            let want = kernel.sample_scalar(short, pos, speed);
            assert!(
                same(kernel.sample_direct(short, pos, speed), want),
                "{pos} {speed}"
            );
            assert!(
                same(kernel.sample(short, pos, speed), want),
                "{pos} {speed}"
            );
            assert!(
                same(kernel.sample(short, pos, speed), want),
                "{pos} {speed} (hit)"
            );
            let want = kernel.sample_scalar(signal, pos + 1e5, speed);
            assert!(same(kernel.sample_direct(signal, pos + 1e5, speed), want));
        }
        // Silence reads and the exact fractions of a constant step.
        assert!(same(kernel.sample(|_| [0.0; 2], 3.25, 1.0), [0.0; 2]));
        for i in 0..2000 {
            let pos = 1000.0 + f64::from(i) * 1.0;
            let want = kernel.sample_scalar(signal, pos, 1.0);
            assert!(same(kernel.sample(signal, pos, 1.0), want));
        }
    }

    /// Several widths and positions interleaved, as layers and seam fades do.
    #[test]
    fn the_tap_cache_survives_interleaved_reads() {
        let kernel = Kernel::new();
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        for _ in 0..5_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let pos = (x >> 20) as f64 / 1e5 - 3.0;
            let speed = [1.0, 1.0, 0.9, 3.3, -1.0][(x % 5) as usize];
            assert!(same(
                kernel.sample(signal, pos, speed),
                kernel.sample_direct(signal, pos, speed)
            ));
        }
    }

    /// `cargo test --release -p fades-deck --lib resample -- --ignored
    /// --nocapture`: a block of reads, with and without the cache.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn bench_the_tap_cache() {
        let track = fades_decode::Track::from_stereo(
            48_000,
            (0..96_000 * 4).map(|i| (i as f32 * 0.01).sin()).collect(),
        );
        let kernel = Kernel::new();
        for (name, step, start) in [("step 1.0", 1.0, 5000.3), ("step 1.0734", 1.0734, 5000.3)] {
            for cached in [false, true] {
                let mut sink = 0.0f32;
                let mut best = f64::MAX;
                for _ in 0..15 {
                    let t = std::time::Instant::now();
                    for _ in 0..400 {
                        let mut pos = start;
                        for _ in 0..256 {
                            let frame = |k| track.frame(k);
                            let [l, r] = if cached {
                                kernel.sample(frame, pos, step)
                            } else {
                                kernel.sample_direct(frame, pos, step)
                            };
                            sink += l + r;
                            pos += step;
                        }
                    }
                    best = best.min(t.elapsed().as_secs_f64() / 400.0);
                }
                println!(
                    "{name} {}: {:.2} us per block of 256 ({sink:e})",
                    if cached { "cached " } else { "direct " },
                    best * 1e6
                );
            }
        }
    }
}
