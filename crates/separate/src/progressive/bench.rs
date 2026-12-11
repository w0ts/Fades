//! Opt-in measure of the work around the model in a realtime job: per
//! window, the input, the add and the publish (the stems of the blocks the
//! window made final, read from the sum at the track's rate), at the rates
//! tracks come in. It prints a hash of everything published, so a change of
//! how the stems are read can be shown to give the same bits:
//! `cargo test -p fades-separate --release --lib -- --ignored --nocapture
//! --test-threads=1 publish_cost`.

use std::hash::{DefaultHasher, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fades_decode::Track;

use super::Progressive;
use super::tests::fake_run;
use crate::{Quality, STEMS};

/// Frames of one of the decks' blocks (`fades_deck::growing::BLOCK`).
const BLOCK: usize = 65_536;

/// Seconds of made-up music, the same at every rate.
fn music(rate: u32, seconds: usize) -> Arc<Track> {
    let frames = rate as usize * seconds;
    let samples = (0..frames)
        .flat_map(|i| {
            let t = i as f32 / rate as f32;
            [
                0.4 * (std::f32::consts::TAU * 110.0 * t).sin() + 0.1 * (t * 3_000.0).sin(),
                0.3 * (std::f32::consts::TAU * 330.0 * t).cos() + 0.05 * (t * 7_919.0).sin(),
            ]
        })
        .collect();
    Arc::new(Track::from_stereo(rate, samples))
}

#[derive(Default)]
struct Times {
    input: Vec<Duration>,
    add: Vec<Duration>,
    publish: Vec<Duration>,
}

fn ms(d: &[Duration]) -> String {
    let mut v: Vec<f64> = d.iter().map(|d| d.as_secs_f64() * 1e3).collect();
    v.sort_by(f64::total_cmp);
    let mean = v.iter().sum::<f64>() / v.len().max(1) as f64;
    format!("mean {mean:6.2} ms, median {:6.2} ms", v[v.len() / 2])
}

/// Runs every window of `seconds` of music at `rate` with the stand-in
/// model and publishes as the realtime job does; the hash of what was
/// published and the times.
fn run(rate: u32, seconds: usize) -> (u64, Times, usize) {
    let track = music(rate, seconds);
    let frames = track.frames();
    let mut job = Progressive::new(track, Quality::Short);
    let mut published = vec![false; frames.div_ceil(BLOCK)];
    let mut hash = DefaultHasher::new();
    let mut times = Times::default();
    while let Some(k) = job.next_window(Some(0.0)) {
        let began = Instant::now();
        drop(std::hint::black_box(job.input(k)));
        times.input.push(began.elapsed());
        let began = Instant::now();
        fake_run(&mut job, k);
        // The stand-in's own input and output are counted with the add.
        times.add.push(began.elapsed());
        let began = Instant::now();
        for (b, done) in published.iter_mut().enumerate() {
            let range = b * BLOCK..((b + 1) * BLOCK).min(frames);
            if *done || !job.is_ready(range.clone()) {
                continue;
            }
            *done = true;
            for stem in job.stems(range.clone()) {
                for v in stem {
                    hash.write_u32(v.to_bits());
                }
            }
            job.release(range);
        }
        times.publish.push(began.elapsed());
    }
    assert!(published.iter().all(|&p| p));
    (hash.finish(), times, job.windows())
}

#[test]
#[ignore = "a measure: run it in release on its own"]
fn publish_cost() {
    for rate in [44_100, 48_000, 96_000] {
        let (hash, times, windows) = run(rate, 90);
        eprintln!(
            "publish_cost {rate} Hz, {windows} windows, {STEMS} stems: hash {hash:016x}\n  \
             input   {}\n  input+fake+add {}\n  publish {}",
            ms(&times.input),
            ms(&times.add),
            ms(&times.publish)
        );
    }
}

/// Hashes the bits of `values` into `hash`.
fn hash_bits(hash: &mut DefaultHasher, values: &[f32]) {
    for v in values {
        hash.write_u32(v.to_bits());
    }
}

/// Opt-in measure of each step the processor runs per window around the
/// model, on one thread, at the rates tracks come in: the input, its
/// spectrum, the way back (with a stand-in output: the input and its
/// spectrum scaled per stem), the add and the publish. It prints a hash of
/// each step's output, so a faster step can be shown to give the same bits:
/// `cargo test -p fades-separate --release --lib -- --ignored --nocapture
/// --test-threads=1 host_steps`.
#[test]
#[ignore = "a measure: run it in release on its own"]
fn host_steps() {
    let spectral = crate::Spectral::for_quality(1, Quality::Short);
    for rate in [44_100, 48_000] {
        let track = music(rate, 60);
        let frames = track.frames();
        let mut job = Progressive::new(track, Quality::Short);
        let mut published = vec![false; frames.div_ceil(BLOCK)];
        let mut hashes: [DefaultHasher; 4] = Default::default();
        let mut steps = Steps::default();
        let mut raw = crate::Raw::default();
        while let Some(k) = job.next_window(None) {
            let window = crate::prepare(&spectral, &job, k);
            let (input, spectrum) = window.took();
            steps.input.push(input);
            steps.spectrum.push(spectrum);
            hash_bits(&mut hashes[0], window.planar());
            hash_bits(&mut hashes[1], window.spec());
            raw.wave_stems.clear();
            raw.spec_stems.clear();
            for t in 0..STEMS {
                let gain = 0.2 * (t + 1) as f32;
                raw.wave_stems
                    .extend(window.planar().iter().map(|v| v * gain));
                raw.spec_stems
                    .extend(window.spec().iter().map(|v| v * gain * 0.5));
            }
            let began = Instant::now();
            crate::finish(&spectral, &mut raw).expect("finite");
            steps.inverse.push(began.elapsed());
            hash_bits(&mut hashes[2], &raw.wave_stems);
            let began = Instant::now();
            job.add(k, &raw.wave_stems);
            steps.add.push(began.elapsed());
            let began = Instant::now();
            let mut blocks = Vec::new();
            for (b, done) in published.iter_mut().enumerate() {
                let range = b * BLOCK..((b + 1) * BLOCK).min(frames);
                if !*done && job.is_ready(range.clone()) {
                    *done = true;
                    blocks.push(job.stems(range.clone()));
                    job.release(range);
                }
            }
            steps.publish.push(began.elapsed());
            for stem in blocks.iter().flatten() {
                hash_bits(&mut hashes[3], stem);
            }
        }
        assert!(published.iter().all(|&p| p));
        let [input, spectrum, inverse, published] = hashes.map(|h| h.finish());
        eprintln!(
            "host_steps {rate} Hz, {} windows\n  input    {} hash {input:016x}\n  spectrum {} hash {spectrum:016x}\n  inverse  {} hash {inverse:016x}\n  add      {}\n  publish  {} hash {published:016x}",
            job.windows(),
            ms(&steps.input),
            ms(&steps.spectrum),
            ms(&steps.inverse),
            ms(&steps.add),
            ms(&steps.publish),
        );
    }
}

/// The model of the cycle measure: Core ML itself, or a stand-in that
/// sleeps as long as the graphics processor would take (no processor used)
/// and gives the input scaled.
enum Stand {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    CoreMl(crate::coreml::Backend),
    Sleep(Duration),
}

impl Stand {
    fn predict(&mut self, window: &crate::Window, raw: &mut crate::Raw) {
        match self {
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            Self::CoreMl(backend) => backend
                .predict_into(
                    Quality::Short.geometry(),
                    window.planar(),
                    window.spec(),
                    raw,
                )
                .expect("Core ML runs"),
            Self::Sleep(d) => {
                std::thread::sleep(*d);
                raw.wave_stems.clear();
                raw.spec_stems.clear();
                for t in 0..STEMS {
                    let gain = 0.2 * (t + 1) as f32;
                    raw.wave_stems
                        .extend(window.planar().iter().map(|v| v * gain));
                    raw.spec_stems
                        .extend(window.spec().iter().map(|v| v * gain * 0.5));
                }
            }
        }
    }
}

/// A window waiting for its way back, add and publish.
struct Out {
    job: usize,
    k: usize,
    raw: crate::Raw,
}

#[derive(Default)]
struct Steps {
    input: Vec<Duration>,
    spectrum: Vec<Duration>,
    model: Vec<Duration>,
    inverse: Vec<Duration>,
    add: Vec<Duration>,
    publish: Vec<Duration>,
    cycle: Vec<Duration>,
    helper: Vec<Duration>,
}

/// The way back, add and publish of `out`, timed into `steps`.
fn finish_out(
    jobs: &mut [(Progressive, Vec<bool>)],
    spectral: &crate::Spectral,
    out: &mut Out,
    steps: &mut Steps,
) {
    let began = Instant::now();
    crate::finish(spectral, &mut out.raw).expect("finite");
    steps.inverse.push(began.elapsed());
    let (job, published) = &mut jobs[out.job];
    let began = Instant::now();
    job.add(out.k, &out.raw.wave_stems);
    steps.add.push(began.elapsed());
    let began = Instant::now();
    let frames = job.track().frames();
    for (b, done) in published.iter_mut().enumerate() {
        let range = b * BLOCK..((b + 1) * BLOCK).min(frames);
        if !*done && job.is_ready(range.clone()) {
            *done = true;
            drop(std::hint::black_box(job.stems(range.clone())));
            job.release(range);
        }
    }
    steps.publish.push(began.elapsed());
}

/// The windows of four decks, taken in turn, serial or with the
/// processor's steps of one window beside the model of the next (the
/// realtime path's two orders).
fn cycle(stand: &mut Stand, overlap: bool, seconds: usize) -> Steps {
    let spectral = crate::Spectral::for_quality(1, Quality::Short);
    let mut jobs: Vec<(Progressive, Vec<bool>)> = (0..4)
        .map(|_| {
            let track = music(48_000, seconds);
            let blocks = track.frames().div_ceil(BLOCK);
            (Progressive::new(track, Quality::Short), vec![false; blocks])
        })
        .collect();
    let mut steps = Steps::default();
    let mut pending: Option<Out> = None;
    let mut ahead: Option<(usize, crate::Window)> = None;
    let mut spare = crate::Raw::default();
    let mut turn = 0;
    loop {
        let began = Instant::now();
        let Some((j, k)) = (0..4)
            .map(|i| (turn + i) % 4)
            .find_map(|j| jobs[j].0.next_window(None).map(|k| (j, k)))
        else {
            break;
        };
        turn += 1;
        let window = match ahead.take() {
            Some((aj, w)) if aj == j && w.k() == k => w,
            _ => crate::prepare(&spectral, &jobs[j].0, k),
        };
        jobs[j].0.take(k);
        let (input, spectrum) = window.took();
        steps.input.push(input);
        steps.spectrum.push(spectrum);
        let next = (0..4)
            .map(|i| (turn + i) % 4)
            .find_map(|j| jobs[j].0.next_window(None).map(|k| (j, k)));
        let mut raw = std::mem::take(&mut spare);
        if overlap {
            if let Some((nj, nk)) = next {
                jobs[nj].0.take(nk);
            }
            let mut before = pending.take();
            let (model, (helper, ahead_window, steps_back)) = std::thread::scope(|s| {
                let jobs = &mut jobs;
                let spectral = &spectral;
                let before = &mut before;
                let helper = s.spawn(move || {
                    crate::lower_for_helper();
                    let started = Instant::now();
                    let mut part = Steps::default();
                    if let Some(out) = before.as_mut() {
                        finish_out(jobs, spectral, out, &mut part);
                    }
                    let ahead =
                        next.map(|(nj, nk)| (nj, crate::prepare(spectral, &jobs[nj].0, nk)));
                    (started.elapsed(), ahead, part)
                });
                let started = Instant::now();
                stand.predict(&window, &mut raw);
                (started.elapsed(), helper.join().expect("helper"))
            });
            if let Some((nj, w)) = &ahead_window {
                jobs[*nj].0.give_back(w.k());
            }
            ahead = ahead_window;
            if let Some(out) = before {
                spare = out.raw;
            }
            steps.inverse.extend(steps_back.inverse);
            steps.add.extend(steps_back.add);
            steps.publish.extend(steps_back.publish);
            steps.helper.push(helper);
            steps.model.push(model);
            pending = Some(Out { job: j, k, raw });
        } else {
            let started = Instant::now();
            stand.predict(&window, &mut raw);
            steps.model.push(started.elapsed());
            let mut out = Out { job: j, k, raw };
            finish_out(&mut jobs, &spectral, &mut out, &mut steps);
            spare = out.raw;
        }
        steps.cycle.push(began.elapsed());
    }
    if let Some(mut out) = pending.take() {
        finish_out(&mut jobs, &spectral, &mut out, &mut steps);
    }
    assert!(
        jobs.iter()
            .all(|(job, p)| job.is_complete() && p.iter().all(|&d| d))
    );
    steps
}

/// Opt-in measure of a realtime window's steps and cycle on four decks of
/// 48 kHz music, serial and overlapped: with Core ML when
/// `FADES_COREML_MODEL` names the compiled short model, and with a stand-in
/// model of 40 and 500 ms (`--release`, `--test-threads=1`, `window_cycle`).
#[test]
#[ignore = "a measure: run it in release on its own"]
fn window_cycle() {
    let mut stands: Vec<(String, Stand)> = [40, 500]
        .map(|ms| {
            (
                format!("stand-in {ms} ms"),
                Stand::Sleep(Duration::from_millis(ms)),
            )
        })
        .into_iter()
        .collect();
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    if let Some(path) = fades_formats::env::var_os("FADES_COREML_MODEL") {
        let backend = crate::coreml::Backend::load(std::path::Path::new(&path)).expect("model");
        stands.insert(0, ("Core ML".to_owned(), Stand::CoreMl(backend)));
    }
    for (name, stand) in &mut stands {
        // One window first: the model's first run compiles and warms up.
        drop(cycle(stand, false, 4));
        for overlap in [false, true] {
            let began = Instant::now();
            let s = cycle(stand, overlap, 30);
            let wall = began.elapsed();
            let busy: Duration = s.helper.iter().sum();
            eprintln!(
                "window_cycle {name}, {}: {} windows in {:.2} s\n  input {}\n  spectrum {}\n  model {}\n  inverse {}\n  add {}\n  publish {}\n  cycle {}\n  helper busy {:.0} % of the time",
                if overlap { "overlapped" } else { "serial" },
                s.cycle.len(),
                wall.as_secs_f64(),
                ms(&s.input),
                ms(&s.spectrum),
                ms(&s.model),
                ms(&s.inverse),
                ms(&s.add),
                ms(&s.publish),
                ms(&s.cycle),
                100.0 * busy.as_secs_f64() / wall.as_secs_f64(),
            );
        }
    }
}
