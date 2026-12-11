//! The spectrum and its way back as they were first written: one frame at
//! a time, over copies and sums the length of the extended window. Kept as
//! the reference the faster ones must match bit for bit.

use super::{BINS, Complex, Extended, HOP, N, PAD, SKIP, Spectral};
use crate::chunks::{Geometry, LONG, SHORT};

/// Mirrors `x` by `before` and `after` samples, the edge sample not repeated.
fn mirror(x: &[f32], before: usize, after: usize) -> Vec<f32> {
    let last = x.len() - 1;
    (0..before + x.len() + after)
        .map(|i| {
            let i = i as isize - before as isize;
            let j = if i < 0 {
                i.unsigned_abs()
            } else if i as usize > last {
                2 * last - i as usize
            } else {
                i as usize
            };
            x[j]
        })
        .collect()
}

fn channel_spectrum(sp: &Spectral, x: &[f32], out: &mut [f32]) {
    let frames = sp.geometry.frames();
    let once = mirror(x, PAD, PAD + frames * HOP - sp.geometry.segment);
    let ext = mirror(&once, N / 2, N / 2);
    let scale = 1.0 / (N as f32).sqrt();
    let mut input = sp.forward.make_input_vec();
    let mut output = sp.forward.make_output_vec();
    let mut scratch = sp.forward.make_scratch_vec();
    let (re, im) = out.split_at_mut(BINS * frames);
    for t in 0..frames {
        let start = (t + SKIP) * HOP;
        for ((v, s), w) in input.iter_mut().zip(&ext[start..start + N]).zip(&sp.window) {
            *v = s * w;
        }
        sp.forward
            .process_with_scratch(&mut input, &mut output, &mut scratch)
            .expect("buffer sizes come from the plan");
        for (f, z) in output[..BINS].iter().enumerate() {
            re[f * frames + t] = z.re * scale;
            im[f * frames + t] = z.im * scale;
        }
    }
}

fn add_channel_inverse(sp: &Spectral, spec: &[f32], out: &mut [f32]) {
    let frames = sp.geometry.frames();
    let (re, im) = spec.split_at(BINS * frames);
    let mut input = sp.inverse.make_input_vec();
    let mut frame = sp.inverse.make_output_vec();
    let mut scratch = sp.inverse.make_scratch_vec();
    let mut sum = vec![0.0f32; sp.extended()];
    let scale = 1.0 / (N as f32).sqrt();
    for t in 0..frames {
        for (f, z) in input[..BINS].iter_mut().enumerate() {
            *z = Complex::new(re[f * frames + t], im[f * frames + t]);
        }
        input[0].im = 0.0;
        input[BINS] = Complex::new(0.0, 0.0);
        sp.inverse
            .process_with_scratch(&mut input, &mut frame, &mut scratch)
            .expect("buffer sizes come from the plan");
        let start = (t + SKIP) * HOP;
        for ((acc, v), w) in sum[start..start + N].iter_mut().zip(&frame).zip(&sp.window) {
            *acc += v * w * scale;
        }
    }
    let first = N / 2 + PAD;
    for (i, o) in out.iter_mut().enumerate() {
        let n = first + i;
        *o += sum[n] / sp.envelope[n % HOP];
    }
}

/// A small xorshift, so the tests need no random crate.
fn noise(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 40) as f32 / (1u64 << 23) as f32 - 1.0
}

/// Music-like planar stereo: tones, noise, a click and silence at the end.
fn signal(segment: usize, seed: &mut u64) -> Vec<f32> {
    (0..2 * segment)
        .map(|i| {
            let n = i % segment;
            let t = n as f32 / 44_100.0;
            if n > segment - 5_000 {
                return if n.is_multiple_of(2) { 0.0 } else { -0.0 };
            }
            let tone = 0.3 * (std::f32::consts::TAU * 220.0 * t).sin();
            let click = if n == 1_000 { 0.9 } else { 0.0 };
            tone + 0.1 * noise(seed) + click
        })
        .collect()
}

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|v| v.to_bits()).collect()
}

fn geometries() -> [Geometry; 2] {
    [SHORT, LONG]
}

#[test]
fn the_extended_window_reads_as_the_two_mirrors() {
    let x: Vec<f32> = (0..5_000).map(|i| i as f32).collect();
    for after in [PAD, PAD + 700] {
        let want = mirror(&mirror(&x, PAD, after), N / 2, N / 2);
        let ext = Extended::new(&x, after);
        assert_eq!(ext.once + N, want.len());
        for (e, &w) in want.iter().enumerate() {
            assert_eq!(x[ext.source(e)], w, "sample {e}");
        }
    }
}

#[test]
fn the_spectrum_is_the_reference_bit_for_bit() {
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    for geometry in geometries() {
        let planar = signal(geometry.segment, &mut seed);
        for threads in [1, 2] {
            let sp = Spectral::with_geometry(threads, geometry);
            let got = sp.spectrum(&planar);
            let mut want = vec![0.0; sp.spec_len()];
            let (left, right) = want.split_at_mut(sp.spec_len() / 2);
            let segment = geometry.segment;
            channel_spectrum(&sp, &planar[..segment], left);
            channel_spectrum(&sp, &planar[segment..], right);
            assert_eq!(bits(&got), bits(&want), "{segment}, {threads} threads");
        }
    }
}

#[test]
fn the_way_back_is_the_reference_bit_for_bit() {
    let mut seed = 0x2545_f491_4f6c_dd1d;
    for geometry in geometries() {
        let segment = geometry.segment;
        let sp = Spectral::with_geometry(1, geometry);
        // A model's output: the spectrum of the music, changed per stem,
        // with noise in every bin (the first bin's imaginary part too).
        let spec = sp.spectrum(&signal(segment, &mut seed));
        let spectra: Vec<f32> = (0..4)
            .flat_map(|t| spec.iter().map(move |v| v * (0.2 + 0.3 * t as f32)))
            .map(|v| v + 0.01 * noise(&mut seed))
            .collect();
        let before: Vec<f32> = (0..4 * 2 * segment).map(|_| noise(&mut seed)).collect();
        let mut want = before.clone();
        for (out, spec) in want
            .chunks_mut(segment)
            .zip(spectra.chunks(2 * BINS * geometry.frames()))
        {
            add_channel_inverse(&sp, spec, out);
        }
        for threads in [1, 3] {
            let sp = Spectral::with_geometry(threads, geometry);
            let mut got = before.clone();
            sp.add_inverse(&spectra, &mut got);
            assert_eq!(bits(&got), bits(&want), "{segment}, {threads} threads");
        }
    }
}
