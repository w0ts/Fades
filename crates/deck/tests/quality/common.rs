//! Shared helpers for the audio-quality tests: synthetic signals, rendering
//! through a real `Deck`, and measurements.

use std::f64::consts::{PI, TAU};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fades_deck::{Command, Deck, Track};

pub const RATE: u32 = 48_000;
pub const BLOCK: usize = 512;
/// Output rendered and dropped before an excerpt, so priming and the declick ramp are not measured.
pub const PREROLL_S: f64 = 2.0;

#[derive(Debug, Clone, Copy)]
pub struct Play {
    pub tempo: f64,
    pub keylock: bool,
    pub key: f32,
}

impl Play {
    pub const fn new(tempo: f64, keylock: bool, key: f32) -> Self {
        Self {
            tempo,
            keylock,
            key,
        }
    }
}

/// Plays `track` so the excerpt starts at `start_s` in the source and returns
/// `frames` interleaved stereo output frames, pulled in blocks of `BLOCK` frames,
/// plus the time spent in `Deck::process` (pre-roll included).
pub fn render(
    track: Track,
    start_s: f64,
    frames: usize,
    play: Play,
    setup: impl FnOnce(&mut Deck),
) -> (Vec<f32>, Duration) {
    let mut deck = Deck::new(RATE);
    deck.handle(Command::Load(Arc::new(track)));
    setup(&mut deck);
    deck.handle(Command::SetTempo(play.tempo));
    deck.handle(Command::SetKeylock(play.keylock));
    deck.handle(Command::SetKeyAdjust(play.key));
    let preroll = (PREROLL_S * f64::from(RATE)).round() as usize;
    deck.handle(Command::Seek {
        seconds: start_s - PREROLL_S * play.tempo,
    });
    deck.handle(Command::Play);
    let wanted = preroll + frames;
    let mut all = Vec::with_capacity(2 * (wanted + BLOCK));
    let mut block = vec![0.0f32; 2 * BLOCK];
    let mut spent = Duration::ZERO;
    while all.len() < 2 * wanted {
        let t = Instant::now();
        deck.process(&mut block);
        spent += t.elapsed();
        all.extend_from_slice(&block);
    }
    all.truncate(2 * wanted);
    (all.split_off(2 * preroll), spent)
}

/// Milliseconds of processing per second of rendered audio.
pub fn cpu_ms_per_s(spent: Duration, out_frames: usize) -> f64 {
    let audio_s = out_frames as f64 / f64::from(RATE) + PREROLL_S;
    1000.0 * spent.as_secs_f64() / audio_s
}

// ---------- synthetic signals ----------

pub fn stereo(left: &[f32], right: &[f32]) -> Vec<f32> {
    left.iter().zip(right).flat_map(|(&l, &r)| [l, r]).collect()
}

pub fn sine(freq: f64, rate: u32, secs: f64, amp: f64) -> Vec<f32> {
    let n = (secs * f64::from(rate)) as usize;
    (0..n)
        .map(|i| (amp * (TAU * freq * i as f64 / f64::from(rate)).sin()) as f32)
        .collect()
}

pub fn mono_track(rate: u32, mono: &[f32]) -> Track {
    Track::from_stereo(rate, stereo(mono, mono))
}

/// Uniform noise in -1..1 from a fixed seed (repeatable).
pub fn noise(seed: u64, n: usize) -> Vec<f32> {
    let mut s = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (0..n)
        .map(|_| {
            s = s
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((s >> 40) as f64 / f64::from(1u32 << 23) - 1.0) as f32
        })
        .collect()
}

/// Sharp-onset decaying noise bursts (1 ms decay) every `period_s`, peak about 0.8.
pub fn clicks(rate: u32, secs: f64, period_s: f64) -> Vec<f32> {
    let n = (secs * f64::from(rate)) as usize;
    let period = (period_s * f64::from(rate)).round() as usize;
    let tau = 0.001 * f64::from(rate);
    let burst = (8.0 * tau) as usize;
    let grain = noise(7, burst);
    let mut out = vec![0.0f32; n];
    for start in (period / 2..n.saturating_sub(burst)).step_by(period) {
        for (i, g) in grain.iter().enumerate() {
            out[start + i] = 0.8 * g * (-(i as f64) / tau).exp() as f32;
        }
    }
    out
}

/// A music-like test signal: five tones, a little noise and clicks.
pub fn music(rate: u32, secs: f64) -> Vec<f32> {
    let parts = [
        (110.0, 0.2),
        (277.2, 0.12),
        (440.0, 0.1),
        (1250.0, 0.06),
        (3300.0, 0.03),
    ];
    let n = (secs * f64::from(rate)) as usize;
    let hiss = noise(3, n);
    let hits = clicks(rate, secs, 0.25);
    (0..n)
        .map(|i| {
            let t = i as f64 / f64::from(rate);
            let tones: f64 = parts.iter().map(|(f, a)| a * (TAU * f * t).sin()).sum();
            tones as f32 + 0.02 * hiss[i] + 0.3 * hits[i]
        })
        .collect()
}

// ---------- measurements ----------

pub fn channel(x: &[f32], c: usize) -> Vec<f32> {
    x.iter().skip(c).step_by(2).copied().collect()
}

pub fn mid(x: &[f32]) -> Vec<f32> {
    x.as_chunks::<2>()
        .0
        .iter()
        .map(|&[l, r]| f32::midpoint(l, r))
        .collect()
}

fn blackman_harris(i: usize, n: usize) -> f64 {
    let k = TAU * i as f64 / n as f64;
    0.35875 - 0.48829 * k.cos() + 0.14128 * (2.0 * k).cos() - 0.01168 * (3.0 * k).cos()
}

pub fn db(power_ratio: f64) -> f64 {
    10.0 * power_ratio.max(1e-30).log10()
}

/// Level of `freq` in dB, 0 dB = a full-scale sine (Blackman-Harris window).
pub fn tone_db(x: &[f32], freq: f64, rate: u32) -> f64 {
    let n = x.len();
    let dphi = TAU * freq / f64::from(rate);
    let (mut re, mut im, mut wsum) = (0.0, 0.0, 0.0);
    for (i, &v) in x.iter().enumerate() {
        let w = blackman_harris(i, n);
        let p = dphi * i as f64;
        re += f64::from(v) * w * p.cos();
        im += f64::from(v) * w * p.sin();
        wsum += w;
    }
    20.0 * (2.0 * (re * re + im * im).sqrt() / wsum).max(1e-15).log10()
}

/// Frequency of the strongest component within ±3 % of `approx`, to about 0.01 cent.
pub fn peak_freq(x: &[f32], approx: f64, rate: u32) -> f64 {
    let at = |cents: f64| approx * 2f64.powf(cents / 1200.0);
    let mut best = (0.0, f64::MIN);
    for k in -100..=100 {
        let c = f64::from(k) * 0.5;
        let level = tone_db(x, at(c), rate);
        if level > best.1 {
            best = (c, level);
        }
    }
    let centre = best.0;
    for k in -50..=50 {
        let c = centre + f64::from(k) * 0.01;
        let level = tone_db(x, at(c), rate);
        if level > best.1 {
            best = (c, level);
        }
    }
    at(best.0)
}

pub fn cents(freq: f64, target: f64) -> f64 {
    1200.0 * (freq / target).log2()
}

/// In-place radix-2 FFT; `re.len()` must be a power of two.
pub fn fft(re: &mut [f64], im: &mut [f64], inverse: bool) {
    let size = re.len();
    let mut rev = 0;
    for idx in 1..size {
        let mut bit = size >> 1;
        while rev & bit != 0 {
            rev ^= bit;
            bit >>= 1;
        }
        rev |= bit;
        if idx < rev {
            re.swap(idx, rev);
            im.swap(idx, rev);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2;
    while len <= size {
        let ang = sign * TAU / len as f64;
        for start in (0..size).step_by(len) {
            for step in 0..len / 2 {
                let (sin, cos) = (ang * step as f64).sin_cos();
                let (top, low) = (start + step, start + step + len / 2);
                let tr = re[low] * cos - im[low] * sin;
                let ti = re[low] * sin + im[low] * cos;
                re[low] = re[top] - tr;
                im[low] = im[top] - ti;
                re[top] += tr;
                im[top] += ti;
            }
        }
        len <<= 1;
    }
}

/// Spectrum in dB (0 dB = full-scale sine) over the largest power-of-two prefix; returns (levels, Hz per bin).
pub fn spectrum_db(x: &[f32], rate: u32) -> (Vec<f64>, f64) {
    let n = 1usize << (usize::BITS - 1 - x.len().leading_zeros());
    let wsum: f64 = (0..n).map(|i| blackman_harris(i, n)).sum();
    let mut re: Vec<f64> = (0..n)
        .map(|i| f64::from(x[i]) * blackman_harris(i, n))
        .collect();
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im, false);
    let levels = (0..=n / 2)
        .map(|k| 20.0 * (2.0 * re[k].hypot(im[k]) / wsum).max(1e-15).log10())
        .collect();
    (levels, f64::from(rate) / n as f64)
}

/// Strongest component between `lo` and `hi` Hz that is more than `guard` Hz
/// from every frequency in `skip`, in dB relative to the level of `tone`.
pub fn worst_spur(
    x: &[f32],
    rate: u32,
    tone: f64,
    skip: &[f64],
    guard: f64,
    lo: f64,
    hi: f64,
) -> (f64, f64) {
    let (levels, hz) = spectrum_db(x, rate);
    let bin = (tone / hz).round() as usize;
    let main = levels[bin.saturating_sub(2)..=(bin + 2).min(levels.len() - 1)]
        .iter()
        .copied()
        .fold(f64::MIN, f64::max);
    levels
        .iter()
        .enumerate()
        .map(|(bin, &level)| (bin as f64 * hz, level - main))
        .filter(|&(freq, _)| {
            (lo..=hi).contains(&freq) && skip.iter().all(|other| (freq - other).abs() > guard)
        })
        .fold(
            (0.0, f64::MIN),
            |best, next| if next.1 > best.1 { next } else { best },
        )
}

/// Pearson correlation of two signals.
pub fn correlation(left: &[f32], right: &[f32]) -> f64 {
    let len = left.len().min(right.len()) as f64;
    let mean_l = left.iter().map(|&v| f64::from(v)).sum::<f64>() / len;
    let mean_r = right.iter().map(|&v| f64::from(v)).sum::<f64>() / len;
    let (mut lr, mut ll, mut rr) = (0.0, 0.0, 0.0);
    for (&l, &r) in left.iter().zip(right) {
        let (dl, dr) = (f64::from(l) - mean_l, f64::from(r) - mean_r);
        lr += dl * dr;
        ll += dl * dl;
        rr += dr * dr;
    }
    lr / (ll * rr).sqrt().max(1e-30)
}

/// Lag `d` (fractional samples) such that `b[n + d] ≈ a[n]`, searched within ±`max_lag`.
pub fn lag(a: &[f32], b: &[f32], max_lag: usize) -> f64 {
    let window = (1usize << 18).min(a.len().min(b.len()).next_power_of_two() / 2);
    let size = 2 * window;
    let mut ar: Vec<f64> = a.iter().take(window).map(|&v| f64::from(v)).collect();
    let mut br: Vec<f64> = b.iter().take(window).map(|&v| f64::from(v)).collect();
    ar.resize(size, 0.0);
    br.resize(size, 0.0);
    let (mut ai, mut bi) = (vec![0.0; size], vec![0.0; size]);
    fft(&mut ar, &mut ai, false);
    fft(&mut br, &mut bi, false);
    let mut cr: Vec<f64> = (0..size).map(|k| br[k] * ar[k] + bi[k] * ai[k]).collect();
    let mut ci: Vec<f64> = (0..size).map(|k| bi[k] * ar[k] - br[k] * ai[k]).collect();
    fft(&mut cr, &mut ci, true);
    let at = |shift: isize| cr[shift.rem_euclid(size as isize) as usize];
    let max = max_lag as isize;
    let best = (-max..=max)
        .max_by(|&p, &q| at(p).total_cmp(&at(q)))
        .unwrap_or(0);
    let (before, centre, after) = (at(best - 1), at(best), at(best + 1));
    let denom = before - 2.0 * centre + after;
    let frac = if denom.abs() > 1e-30 {
        0.5 * (before - after) / denom
    } else {
        0.0
    };
    best as f64 + frac.clamp(-0.5, 0.5)
}

/// `x` read at `n + d` with a windowed-sinc fractional delay (zeros outside).
pub fn shifted(x: &[f32], d: f64) -> Vec<f32> {
    const TAPS: isize = 32;
    let whole = d.floor();
    let frac = d - whole;
    let whole = whole as isize;
    if frac.abs() < 1e-9 {
        return (0..x.len() as isize)
            .map(|n| {
                usize::try_from(n + whole)
                    .ok()
                    .and_then(|i| x.get(i))
                    .copied()
                    .unwrap_or(0.0)
            })
            .collect();
    }
    let weights: Vec<f64> = (-TAPS + 1..=TAPS)
        .map(|k| {
            let t = k as f64 - frac;
            let sinc = (PI * t).sin() / (PI * t);
            let w =
                0.42 + 0.5 * (PI * t / TAPS as f64).cos() + 0.08 * (TAU * t / TAPS as f64).cos();
            sinc * w
        })
        .collect();
    (0..x.len() as isize)
        .map(|n| {
            let mut acc = 0.0;
            for (j, k) in (-TAPS + 1..=TAPS).enumerate() {
                if let Some(&v) = usize::try_from(n + whole + k).ok().and_then(|i| x.get(i)) {
                    acc += f64::from(v) * weights[j];
                }
            }
            acc as f32
        })
        .collect()
}

/// Welch power in three bands: below 250 Hz, 250 Hz to 4 kHz, above 4 kHz.
pub fn band_powers(x: &[f32], rate: u32) -> [f64; 3] {
    const N: usize = 4096;
    let hz = f64::from(rate) / N as f64;
    let mut bands = [0.0; 3];
    let mut start = 0;
    while start + N <= x.len() {
        let mut re: Vec<f64> = (0..N)
            .map(|i| f64::from(x[start + i]) * (0.5 - 0.5 * (TAU * i as f64 / N as f64).cos()))
            .collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im, false);
        for k in 1..N / 2 {
            let f = k as f64 * hz;
            let band = if f < 250.0 {
                0
            } else if f < 4000.0 {
                1
            } else {
                2
            };
            bands[band] += re[k] * re[k] + im[k] * im[k];
        }
        start += N / 2;
    }
    bands
}

#[derive(Debug, Clone)]
pub struct Null {
    /// Samples `b` was moved by to line up with `a`.
    pub lag: f64,
    /// Gain applied to `b` (dB) for the deepest null.
    pub gain_db: f64,
    /// Difference relative to `a`, whole band and low / mid / high (dB).
    pub overall_db: f64,
    pub bands_db: [f64; 3],
}

/// Lines `b` up with `a` in time (cross-correlation, fractional), matches its gain
/// (least squares) and returns the difference. Edges of `edge` frames are left out of the numbers.
pub fn null(a: &[f32], b: &[f32], rate: u32, max_lag: usize) -> Null {
    let frames = a.len().min(b.len()) / 2;
    let d = lag(&mid(a), &mid(b), max_lag);
    let (bl, br) = (shifted(&channel(b, 0), d), shifted(&channel(b, 1), d));
    let (al, ar) = (channel(a, 0), channel(a, 1));
    let edge = max_lag + 64;
    let valid = edge..frames.saturating_sub(edge);
    let (mut ab, mut bb) = (0.0, 0.0);
    for i in valid.clone() {
        ab += f64::from(al[i]) * f64::from(bl[i]) + f64::from(ar[i]) * f64::from(br[i]);
        bb += f64::from(bl[i]).powi(2) + f64::from(br[i]).powi(2);
    }
    let g = if bb > 0.0 { ab / bb } else { 1.0 };
    let diff: Vec<f32> = (0..frames)
        .flat_map(|i| {
            [
                (f64::from(al[i]) - g * f64::from(bl[i])) as f32,
                (f64::from(ar[i]) - g * f64::from(br[i])) as f32,
            ]
        })
        .collect();
    let dv = &diff[2 * valid.start..2 * valid.end];
    let av = &a[2 * valid.start..2 * valid.end];
    let overall_db = db(dv.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>()
        / av.iter()
            .map(|&v| f64::from(v).powi(2))
            .sum::<f64>()
            .max(1e-30));
    let (dl, dr) = (channel(dv, 0), channel(dv, 1));
    let (rl, rr) = (channel(av, 0), channel(av, 1));
    let (bdl, bdr, brl, brr) = (
        band_powers(&dl, rate),
        band_powers(&dr, rate),
        band_powers(&rl, rate),
        band_powers(&rr, rate),
    );
    let bands_db: [f64; 3] =
        std::array::from_fn(|k| db((bdl[k] + bdr[k]) / (brl[k] + brr[k]).max(1e-30)));
    Null {
        lag: d,
        gain_db: 20.0 * g.abs().max(1e-15).log10(),
        overall_db,
        bands_db,
    }
}

/// 1 ms RMS envelope, centred.
pub fn envelope(x: &[f32], rate: u32) -> Vec<f64> {
    let half = (rate / 2000) as usize;
    let mut prefix = vec![0.0; x.len() + 1];
    for (i, &v) in x.iter().enumerate() {
        prefix[i + 1] = prefix[i] + f64::from(v).powi(2);
    }
    (0..x.len())
        .map(|i| {
            let (lo, hi) = (i.saturating_sub(half), (i + half).min(x.len()));
            ((prefix[hi] - prefix[lo]) / (hi - lo) as f64).sqrt()
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
pub struct Transients {
    /// Median of the loudest 1 ms just before each click (3..20 ms before its peak), dB re the peak.
    pub pre_echo_db: f64,
    /// Median time the envelope stays above -20 dB of each click's peak (ms).
    pub width_ms: f64,
    /// Click position error, last click minus first, against the expected spacing (ms).
    pub drift_ms: f64,
    /// Largest click position error after removing the drift line (ms).
    pub jitter_ms: f64,
    /// Time of the first click's envelope peak (s).
    pub first_s: f64,
    pub count: usize,
}

/// Measures click bursts expected every `period_s` seconds of output.
pub fn transients(x: &[f32], rate: u32, period_s: f64) -> Transients {
    let env = envelope(x, rate);
    let r = f64::from(rate);
    let period = period_s * r;
    let first = (0..period as usize)
        .max_by(|&a, &b| env[a].total_cmp(&env[b]))
        .unwrap_or(0);
    let (mut pre, mut width, mut pos) = (Vec::new(), Vec::new(), Vec::new());
    let mut k = 0usize;
    loop {
        let centre = first as f64 + k as f64 * period;
        let lo = (centre - period / 3.0).max(0.0) as usize;
        let hi = (centre + period / 3.0) as usize;
        if hi >= env.len() {
            break;
        }
        let p = (lo..hi)
            .max_by(|&a, &b| env[a].total_cmp(&env[b]))
            .unwrap_or(lo);
        let peak = env[p];
        let before = (p.saturating_sub((0.020 * r) as usize)
            ..p.saturating_sub((0.003 * r) as usize))
            .map(|i| env[i])
            .fold(0.0, f64::max);
        pre.push(20.0 * (before / peak).max(1e-15).log10());
        let floor = peak * 0.1;
        let start = (lo..=p).rev().find(|&i| env[i] < floor).unwrap_or(lo);
        let end = (p..hi).find(|&i| env[i] < floor).unwrap_or(hi);
        width.push((end - start) as f64 / r * 1000.0);
        pos.push(p as f64);
        k += 1;
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
    };
    let errors: Vec<f64> = pos
        .iter()
        .enumerate()
        .map(|(k, &p)| (p - pos[0] - k as f64 * period) / r * 1000.0)
        .collect();
    let drift = errors.last().copied().unwrap_or(0.0);
    let n = errors.len().max(2) - 1;
    let jitter = errors
        .iter()
        .enumerate()
        .map(|(k, e)| (e - drift * k as f64 / n as f64).abs())
        .fold(0.0, f64::max);
    Transients {
        pre_echo_db: median(&mut pre),
        width_ms: median(&mut width),
        drift_ms: drift,
        jitter_ms: jitter,
        first_s: pos.first().copied().unwrap_or(f64::NAN) / r,
        count: pos.len(),
    }
}
