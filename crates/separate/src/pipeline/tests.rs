use std::sync::Arc;
use std::time::{Duration, Instant};

use fades_decode::Track;

use super::*;
use crate::{MODEL_RATE, Quality};

/// A few windows of a made-up stereo clip.
fn job() -> Progressive {
    let frames = 14 * MODEL_RATE as usize;
    let mix: Vec<f32> = (0..frames)
        .flat_map(|i| {
            let t = i as f32 / MODEL_RATE as f32;
            [
                0.4 * (std::f32::consts::TAU * 110.0 * t).sin() + 0.1 * (t * 3000.0).sin(),
                0.3 * (std::f32::consts::TAU * 330.0 * t).cos(),
            ]
        })
        .collect();
    Progressive::new(
        Arc::new(Track::from_stereo(MODEL_RATE, mix)),
        Quality::Short,
    )
}

/// A stand-in for the model: every stem is the input scaled differently,
/// in the spectrum and in the wave.
fn fake(planar: &[f32], spec: &[f32]) -> Raw {
    let mut wave = Vec::new();
    let mut spec_stems = Vec::new();
    for t in 0..4 {
        let gain = 0.2 * (t + 1) as f32;
        wave.extend(planar.iter().map(|v| v * gain));
        spec_stems.extend(spec.iter().map(|v| v * gain * 0.5));
    }
    Raw {
        spec_stems,
        wave_stems: wave,
    }
}

fn nothing<S>(_: &mut S) {}

/// The serial path: the same stages, one after the other.
fn serial(job: &mut Progressive, spectral: &Spectral, model: &dyn Fn(&[f32], &[f32]) -> Raw) {
    for k in 0..job.windows() {
        let planar = job.input(k);
        let spec = spectral.spectrum(&planar);
        let raw = model(&planar, &spec);
        let mut stems = raw.wave_stems;
        spectral.add_inverse(&raw.spec_stems, &mut stems);
        job.add(k, &stems);
    }
}

fn spectral() -> Spectral {
    Spectral::with_geometry(1, Quality::Short.geometry())
}

fn bits(job: Progressive) -> Vec<Vec<u32>> {
    job.into_stems()
        .iter()
        .map(|s| s.iter().map(|v| v.to_bits()).collect())
        .collect()
}

#[test]
fn the_pipelined_windows_equal_the_serial_ones_bit_for_bit() {
    let spectral = spectral();
    let mut want = job();
    serial(&mut want, &spectral, &fake);
    let mut got = job();
    let order: Vec<usize> = (0..got.windows()).collect();
    assert!(order.len() >= 4, "{} windows", order.len());
    let mut seen = Vec::new();
    let mut predict = |_state: &mut (), p: &[f32], s: &[f32]| Ok(fake(p, s));
    let mut progress = |n: usize| seen.push(n);
    let cancel = AtomicBool::new(false);
    let mut hooks = Hooks {
        before: &mut nothing,
        predict: &mut predict,
        progress: &mut progress,
        cancel: &cancel,
    };
    run(&mut (), &mut got, &order, &spectral, &mut hooks).unwrap();
    assert!(got.is_complete());
    assert_eq!(seen, (1..=order.len()).collect::<Vec<_>>());
    assert_eq!(bits(got), bits(want));
}

#[test]
fn the_host_work_hides_behind_the_model() {
    let spectral = spectral();
    let mut probe = job();
    let host = {
        let began = Instant::now();
        serial(&mut probe, &spectral, &|p, s| fake(p, s));
        began.elapsed() / probe.windows() as u32
    };
    let model = 2 * host + Duration::from_millis(20);
    let slow = |p: &[f32], s: &[f32]| {
        std::thread::sleep(model);
        fake(p, s)
    };
    let mut one = job();
    let n = one.windows() as u32;
    let began = Instant::now();
    serial(&mut one, &spectral, &slow);
    let serial_time = began.elapsed();
    let mut two = job();
    let order: Vec<usize> = (0..two.windows()).collect();
    let mut predict = |_state: &mut (), p: &[f32], s: &[f32]| Ok(slow(p, s));
    let cancel = AtomicBool::new(false);
    let mut hooks = Hooks {
        before: &mut nothing,
        predict: &mut predict,
        progress: &mut |_| {},
        cancel: &cancel,
    };
    let began = Instant::now();
    run(&mut (), &mut two, &order, &spectral, &mut hooks).unwrap();
    let piped = began.elapsed();
    // The ideal saving is about (n - 1) windows of host work; ask for half.
    assert!(
        piped + host * (n - 2) / 2 < serial_time,
        "pipelined {piped:?}, serial {serial_time:?}, host per window {host:?}"
    );
    assert_eq!(bits(two), bits(one));
}

#[test]
fn a_cancel_in_the_middle_stops_cleanly_with_the_finished_windows_in() {
    let spectral = spectral();
    let mut got = job();
    let order: Vec<usize> = (0..got.windows()).collect();
    let cancel = AtomicBool::new(false);
    let mut calls = 0;
    let mut predict = |_state: &mut (), p: &[f32], s: &[f32]| {
        calls += 1;
        if calls == 3 {
            cancel.store(true, Ordering::Relaxed);
        }
        Ok(fake(p, s))
    };
    let mut hooks = Hooks {
        before: &mut nothing,
        predict: &mut predict,
        progress: &mut |_| {},
        cancel: &cancel,
    };
    let stopped = run(&mut (), &mut got, &order, &spectral, &mut hooks).unwrap_err();
    assert!(matches!(stopped.why, Failure::Fatal(Error::Cancelled)));
    assert_eq!(stopped.done, 3, "the windows predicted before the cancel");
    assert_eq!(got.windows_done(), 3);
    // The windows that got in are the right ones: finishing the rest gives
    // the serial result.
    for k in 3..got.windows() {
        let planar = got.input(k);
        let raw = fake(&planar, &spectral.spectrum(&planar));
        let mut stems = raw.wave_stems;
        spectral.add_inverse(&raw.spec_stems, &mut stems);
        got.add(k, &stems);
    }
    let mut want = job();
    serial(&mut want, &spectral, &fake);
    assert_eq!(bits(got), bits(want));
}

#[test]
fn a_cancel_from_another_thread_while_the_model_runs_does_not_hang() {
    let spectral = spectral();
    let mut got = job();
    let order: Vec<usize> = (0..got.windows()).collect();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        flag.store(true, Ordering::Relaxed);
    });
    let mut predict = |_state: &mut (), p: &[f32], s: &[f32]| {
        std::thread::sleep(Duration::from_millis(40));
        Ok(fake(p, s))
    };
    let mut hooks = Hooks {
        before: &mut nothing,
        predict: &mut predict,
        progress: &mut |_| {},
        cancel: &cancel,
    };
    let stopped = run(&mut (), &mut got, &order, &spectral, &mut hooks).unwrap_err();
    stopper.join().unwrap();
    assert!(matches!(stopped.why, Failure::Fatal(Error::Cancelled)));
    assert_eq!(got.windows_done(), stopped.done);
    assert!(stopped.done < order.len());
}

#[test]
fn a_waiting_job_keeps_the_windows_it_has() {
    let spectral = spectral();
    let mut got = job();
    let order: Vec<usize> = (0..got.windows()).collect();
    let mut calls = 0;
    let mut predict = |_state: &mut (), p: &[f32], s: &[f32]| {
        calls += 1;
        if calls == 4 {
            return Err(Failure::Fatal(Error::MemoryLow(300 << 20)));
        }
        Ok(fake(p, s))
    };
    let cancel = AtomicBool::new(false);
    let mut hooks = Hooks {
        before: &mut nothing,
        predict: &mut predict,
        progress: &mut |_| {},
        cancel: &cancel,
    };
    let stopped = run(&mut (), &mut got, &order, &spectral, &mut hooks).unwrap_err();
    assert!(matches!(stopped.why, Failure::Fatal(Error::MemoryLow(_))));
    assert_eq!(stopped.done, 3);
    assert_eq!(got.windows_done(), 3);
    // Asking again goes on from the next window.
    let rest: Vec<usize> = (3..got.windows()).collect();
    let mut predict = |_state: &mut (), p: &[f32], s: &[f32]| Ok(fake(p, s));
    let mut hooks = Hooks {
        before: &mut nothing,
        predict: &mut predict,
        progress: &mut |_| {},
        cancel: &cancel,
    };
    run(&mut (), &mut got, &rest, &spectral, &mut hooks).unwrap();
    let mut want = job();
    serial(&mut want, &spectral, &fake);
    assert_eq!(bits(got), bits(want));
}

#[test]
fn a_backend_failure_or_bad_numbers_leave_the_rest_to_the_caller() {
    let spectral = spectral();
    for bad_numbers in [false, true] {
        let mut got = job();
        let order: Vec<usize> = (0..got.windows()).collect();
        let mut calls = 0;
        let mut predict = |_state: &mut (), p: &[f32], s: &[f32]| {
            calls += 1;
            if calls == 3 {
                if !bad_numbers {
                    return Err(Failure::Backend("gone".into()));
                }
                let mut raw = fake(p, s);
                raw.wave_stems[7] = f32::NAN;
                return Ok(raw);
            }
            Ok(fake(p, s))
        };
        let cancel = AtomicBool::new(false);
        let mut hooks = Hooks {
            before: &mut nothing,
            predict: &mut predict,
            progress: &mut |_| {},
            cancel: &cancel,
        };
        let stopped = run(&mut (), &mut got, &order, &spectral, &mut hooks).unwrap_err();
        assert!(matches!(stopped.why, Failure::Backend(_)));
        assert_eq!(stopped.done, 2, "bad_numbers {bad_numbers}");
        assert_eq!(got.windows_done(), 2);
        // The caller finishes the rest serially: the result is the serial one.
        for k in 2..got.windows() {
            let planar = got.input(k);
            let raw = fake(&planar, &spectral.spectrum(&planar));
            let mut stems = raw.wave_stems;
            spectral.add_inverse(&raw.spec_stems, &mut stems);
            got.add(k, &stems);
        }
        let mut want = job();
        serial(&mut want, &spectral, &fake);
        assert_eq!(bits(got), bits(want));
    }
}

#[test]
fn the_before_hook_runs_once_a_window_in_order() {
    let spectral = spectral();
    let mut got = job();
    let order: Vec<usize> = (0..got.windows()).collect();
    let mut state = Vec::new();
    let mut before = |s: &mut Vec<&'static str>| s.push("before");
    let mut predict = |s: &mut Vec<&'static str>, p: &[f32], sp: &[f32]| {
        s.push("predict");
        Ok(fake(p, sp))
    };
    let cancel = AtomicBool::new(false);
    let mut hooks = Hooks {
        before: &mut before,
        predict: &mut predict,
        progress: &mut |_| {},
        cancel: &cancel,
    };
    run(&mut state, &mut got, &order, &spectral, &mut hooks).unwrap();
    let want: Vec<&str> = (0..order.len())
        .flat_map(|_| ["before", "predict"])
        .collect();
    assert_eq!(state, want);
}
