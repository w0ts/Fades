//! Scenarios played one after the other in a running stream free what they
//! built, even while the app's frames collect no garbage (an iPad whose
//! screen went off during the test).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use fades_capability::{KeylockQuality, Scenario, StemMode};
use fades_engine::callback_ring::CallbackRing;
use fades_separate::Quality;

use super::Lab;
use super::lab::RealLab;
use super::timing::Timing;
use crate::device_test::audio::{self, Material};
use crate::device_test::{Config, Driver, Mode, Models, Watching};

const RATE: u32 = 48_000;
const PERIOD: u32 = 256;
const MIB: u64 = 1 << 20;

/// A stream: its engine rendered at the device's pace on a thread of its
/// own; its garbage collected as the app's frames do, or never (`dark`).
struct Stream {
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Stream {
    fn start(dark: bool) -> (Self, Mode) {
        let (mut renderer, mut controller) = fades_engine::channel_for_device(RATE, PERIOD);
        let mode = Mode::Live {
            sender: controller.command_sender(),
            stats: controller.stats_reader(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let period = Duration::from_secs_f64(f64::from(PERIOD) / f64::from(RATE));
        let s = Arc::clone(&stop);
        let audio = std::thread::spawn(move || {
            let mut out = vec![0.0f32; PERIOD as usize * 2];
            let mut next = Instant::now();
            while !s.load(Ordering::Relaxed) {
                renderer.render(&mut out, 2, None);
                next += period;
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
        });
        let s = Arc::clone(&stop);
        let frames = std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                if !dark {
                    controller.collect_garbage();
                }
                std::thread::sleep(Duration::from_millis(16));
            }
        });
        let stream = Self {
            stop,
            threads: vec![audio, frames],
        };
        (stream, mode)
    }

    fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads {
            t.join().expect("the stream's threads end");
        }
    }
}

fn config(mode: Mode, timing: Timing) -> Config {
    Config {
        mode,
        rate: RATE,
        period: PERIOD,
        quality: Quality::Long,
        models: Models::beside(std::path::Path::new("/nowhere/model.onnx")),
        can_pick_model: false,
        with_stems: true,
        device: crate::device_test::this_device(),
        timing,
        long: None,
    }
}

/// One scenario's engine on stem files: handed to the stream, played a
/// little, taken off. What is left of it afterwards.
fn play_one(config: &Config) -> Weak<CallbackRing> {
    let mut driver = Driver::new(config);
    audio::effects(driver.controller(), RATE);
    audio::load_decks(driver.controller(), RATE, 2, true, (0, 4), Material::Stems);
    audio::play(driver.controller(), 0, 4);
    driver.install().expect("the stream takes it");
    for _ in 0..5 {
        driver.step();
    }
    // The engine and the test's end of it share the recorder's ring: the
    // ring lives as long as either does.
    let ring = Arc::downgrade(&driver.controller().callback_ring());
    driver.remove();
    drop(driver);
    ring
}

#[test]
fn each_scenario_frees_its_engine_though_the_app_collects_no_garbage() {
    let (stream, mode) = Stream::start(true);
    let config = config(mode, Timing::QUICK);
    let left: Vec<bool> = (0..3)
        .map(|_| play_one(&config).upgrade().is_some())
        .collect();
    stream.stop();
    assert_eq!(left, [false; 3], "no scenario's engine outlives it");
}

fn footprint_mib() -> u64 {
    fades_separate::probe::footprint().map_or(0, |f| f.current / MIB)
}

/// A measure, opt-in: the footprint after each of `FADES_ROWS` (4) stem file
/// scenarios of 20 s material, with the app's garbage collected or not
/// (`FADES_NO_GC`). `cargo test -p fades-app row_memory -- --ignored
/// --nocapture`. macOS keeps freed memory for reuse by default:
/// `MallocLargeCache=0 MallocAggressiveMadvise=1` behaves like a tablet.
#[test]
#[ignore = "a measure: plays seconds of scenarios in a stream"]
fn stem_file_scenarios_footprint() {
    let (stream, mode) = Stream::start(std::env::var("FADES_NO_GC").is_ok());
    let timing = Timing {
        settle: Duration::from_millis(500),
        count: Duration::from_secs(2),
        material_s: Some(20),
        ..Timing::QUICK
    };
    let config = config(mode, timing);
    let (cancel, watching) = (AtomicBool::new(false), Watching::default());
    let mut lab = RealLab::new(&config, &cancel, &watching);
    let rows = std::env::var("FADES_ROWS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(4);
    let s = Scenario {
        decks: 4,
        stems: StemMode::Offline,
        keylock: KeylockQuality::Fine,
    };
    let before = footprint_mib();
    let after: Vec<u64> = (0..rows)
        .map(|_| {
            lab.run(s, &mut |_, _| {}).expect("it plays");
            std::thread::sleep(Duration::from_millis(500));
            footprint_mib()
        })
        .collect();
    stream.stop();
    eprintln!(
        "footprint before {before} MiB, after each scenario {after:?} MiB, stream gone {} MiB",
        footprint_mib()
    );
}
