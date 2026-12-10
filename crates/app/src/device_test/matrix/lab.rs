//! The real [`Lab`]: scenarios played on the test's own engine, in the
//! running stream (`Command::Shadow`) or, with no audio device, rendered by
//! the test itself, paced like a device. A fresh engine for every run, so a
//! scenario never inherits a deck, a growing stem or an effect from the one
//! before it, whatever order the planner asks them in.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fades_capability::{Capability, Env, Measured, MeasuredIn, MemoryResult, Scenario, StemMode};
use fades_separate::Quality;

use super::bench::{self, Machine};
use super::buffer::BufferWatch;
use super::live::Jobs;
use super::measure::{self, Observed};
use super::timing::Timing;
use super::{BenchOutcome, Executed, Lab, SoFar, Update};
use crate::device_test::audio::{self, Material, PhaseStats};
use crate::device_test::memory::{self, Sampler};
use crate::device_test::stems::{CLIP_SECONDS, Real, Windows};
use crate::device_test::{Abort, Config, Driver, Notifier, Watching, guard, hop_s, window_of};
use crate::stem_jobs::LoadWatch;

/// What the runner watches while it waits: the memory, the person's decks,
/// the stream and the Cancel button.
struct Watch<'a> {
    cancel: &'a AtomicBool,
    watching: &'a Watching,
    /// The whole test's samples (the result's memory).
    sampler: Sampler,
    /// The samples of the scenario running.
    scenario: Sampler,
    available: Option<u64>,
    footprint: Option<u64>,
}

impl<'a> Watch<'a> {
    fn new(cancel: &'a AtomicBool, watching: &'a Watching) -> Self {
        Self {
            cancel,
            watching,
            sampler: Sampler::default(),
            scenario: Sampler::default(),
            available: None,
            footprint: None,
        }
    }

    /// What is watched each time round: the memory (every 100 ms), the
    /// person's decks, the stream and the Cancel button.
    fn tick(&mut self) -> Result<(), Abort> {
        let now = Instant::now();
        if self.sampler.due(now) {
            let (available, footprint) = memory::read();
            self.available = available;
            self.footprint = footprint;
            self.sampler.observe(now, available, footprint);
            self.scenario.observe(now, available, footprint);
        }
        let watch = guard::Watch {
            cancelled: self.cancel.load(Ordering::Relaxed),
            deck_playing: self.watching.deck_playing.load(Ordering::Relaxed),
            engine_lost: self.watching.engine_lost.load(Ordering::Relaxed),
            memory: guard::Memory {
                available: self.available,
                limited: crate::memory::limited(),
            },
        };
        guard::should_abort(&watch).map_or(Ok(()), Err)
    }

    /// Waits `time`, watching; `each` runs every turn (it tells a live worker
    /// where the decks are), and `progress` is told how far the wait is, with
    /// the driver to read what it counted.
    fn wait(
        &mut self,
        driver: &mut Driver,
        time: Duration,
        each: &mut dyn FnMut(&mut Driver),
        progress: &mut dyn FnMut(f32, &Driver),
    ) -> Result<(), Abort> {
        let started = Instant::now();
        loop {
            self.tick()?;
            let elapsed = started.elapsed();
            if elapsed >= time {
                return Ok(());
            }
            progress(elapsed.as_secs_f32() / time.as_secs_f32(), driver);
            each(driver);
            driver.step();
        }
    }
}

/// Settles for `settle`, then counts the callbacks for `count`; `each` runs
/// every turn. `progress` is told how far the run is over both, with the
/// numbers counted so far once the count has begun.
fn settle_and_count(
    watch: &mut Watch<'_>,
    driver: &mut Driver,
    (settle, count): (Duration, Duration),
    each: &mut dyn FnMut(&mut Driver),
    progress: &mut dyn FnMut(f32, Option<SoFar>),
) -> Result<PhaseStats, Abort> {
    let part = settle.as_secs_f32() / (settle + count).as_secs_f32();
    watch.wait(driver, settle, each, &mut |f, _| progress(f * part, None))?;
    driver.begin();
    watch.wait(driver, count, each, &mut |f, d| {
        progress(part + f * (1.0 - part), measure::so_far(&d.so_far()));
    })?;
    Ok(driver.end())
}

/// The windows of a model, held back by the memory a device that stops an app
/// by it has.
struct Guarded {
    real: Real,
    best: bool,
}

impl Windows for Guarded {
    fn load(&mut self) -> Result<crate::device_test::stems::Loaded, fades_capability::Skipped> {
        Machine::now().may_load(self.best)?;
        self.real.load()
    }
    fn new_jobs(&mut self, n: usize) {
        self.real.new_jobs(n);
    }
    fn run(&mut self, job: usize, k: usize) -> Result<Duration, String> {
        self.real.run(job, k)
    }
}

/// The model the live scenarios separate with.
struct Chosen {
    model: Guarded,
    quality: Quality,
}

/// The audio engine's lab.
pub struct RealLab<'a> {
    config: &'a Config,
    watch: Watch<'a>,
    chosen: Option<Chosen>,
    /// Seconds of material the decks of a plain or stem-file scenario play.
    seconds: u32,
}

impl<'a> RealLab<'a> {
    pub fn new(config: &'a Config, cancel: &'a AtomicBool, watching: &'a Watching) -> Self {
        Self {
            config,
            watch: Watch::new(cancel, watching),
            chosen: None,
            seconds: 0,
        }
    }

    /// The hop of the model the live scenarios use.
    fn hop(&self) -> f32 {
        hop_s(
            self.chosen
                .as_ref()
                .map_or(self.config.quality, |c| c.quality),
        )
    }

    fn observed(
        &self,
        stats: PhaseStats,
        windows: Vec<f32>,
        min_stem_buffer_s: Option<f32>,
    ) -> Observed {
        if !windows.is_empty() {
            log::info!("performance test: live window times in s: {windows:.3?}");
        }
        Observed {
            stats,
            footprint_peak_mib: self.watch.scenario.result().footprint_peak_mib,
            ceiling_mib: measure::ceiling_mib(
                crate::memory::limited(),
                self.watch.footprint,
                self.watch.available,
            ),
            windows,
            min_stem_buffer_s,
            hop_s: self.hop(),
            period_ms: measure::period_ms(self.config.period, self.config.rate),
        }
    }

    /// Plays plain tracks or stem files and counts the callbacks.
    fn play_files(
        &mut self,
        driver: &mut Driver,
        s: Scenario,
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<Observed, Abort> {
        let material = if s.stems == StemMode::Offline {
            Material::Stems
        } else {
            Material::Plain
        };
        let decks = usize::from(s.decks);
        let controller = driver.controller();
        audio::load_decks(
            controller,
            self.config.rate,
            self.seconds,
            s.keylock == fades_capability::KeylockQuality::Fine,
            (0, decks),
            material,
        );
        audio::play(controller, 0, decks);
        driver.install()?;
        let stats = self.count(driver, s, &mut |_| {}, progress)?;
        Ok(self.observed(stats, Vec::new(), None))
    }

    /// Settles, then counts the callbacks; `each` runs every turn.
    fn count(
        &mut self,
        driver: &mut Driver,
        s: Scenario,
        each: &mut dyn FnMut(&mut Driver),
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<PhaseStats, Abort> {
        let timing = self.config.timing;
        let hop = self.hop();
        let (settle, count) = (timing.settle_for(s.stems), timing.count_for(s.stems, hop));
        settle_and_count(&mut self.watch, driver, (settle, count), each, progress)
    }

    /// Plays plain tracks whose stems are separated live, one track a deck,
    /// by the app's own worker on a thread of its own.
    fn play_live(
        &mut self,
        driver: &mut Driver,
        s: Scenario,
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<Observed, Abort> {
        let decks = usize::from(s.decks);
        let secs = self.config.timing.live_material_s(self.hop());
        let mixes: Vec<_> = (0..decks)
            .map(|d| audio::mix_for(self.config.rate, secs, d))
            .collect();
        let fine = s.keylock == fades_capability::KeylockQuality::Fine;
        let jobs = Jobs::start(driver.controller(), decks, fine, &mixes);
        audio::play(driver.controller(), 0, decks);
        driver.install()?;
        let stop = AtomicBool::new(false);
        let windows = Mutex::new(Vec::new());
        let (timing, hop) = (self.config.timing, self.hop());
        let Some(separator) = self.chosen.as_mut().and_then(|c| c.model.real.separator()) else {
            return Err(Abort::Busy);
        };
        let watch = &mut self.watch;
        let began = Instant::now();
        let mut buffer = BufferWatch::new(decks);
        let mut load = LoadWatch::default();
        let stats = std::thread::scope(|scope| {
            scope.spawn(|| jobs.serve(separator, &stop, &windows));
            let mut each = |d: &mut Driver| {
                let state = d.controller().state();
                let load_permille = load.observe(Instant::now(), &d.histogram());
                jobs.follow(&state, d.dropouts(), load_permille);
                let now = began.elapsed().as_secs_f32();
                if buffer.due(now) {
                    buffer.read(now, &jobs.buffers(&state));
                }
            };
            let times = (timing.settle_for(s.stems), timing.count_for(s.stems, hop));
            let counted = settle_and_count(watch, driver, times, &mut each, progress);
            stop.store(true, Ordering::Relaxed);
            counted
        })?;
        let windows = windows.into_inner().unwrap_or_default();
        Ok(self.observed(stats, windows, buffer.least_s()))
    }
}

impl Lab for RealLab<'_> {
    fn bench(&mut self) -> Result<BenchOutcome, Abort> {
        let config = self.config;
        let seconds = if crate::memory::limited() {
            12
        } else {
            CLIP_SECONDS
        };
        let mut make = |q: Quality| Guarded {
            real: Real::new(config.models.path(q).to_path_buf(), q, seconds),
            best: q == Quality::Long,
        };
        let watch = &mut self.watch;
        let found = bench::run(&mut make, &hop_s, config.can_pick_model, &mut || {
            watch.tick()
        })?;
        Ok(match found {
            Ok(b) => {
                let quality = match b.bench.model {
                    fades_capability::StemModel::Short => Quality::Short,
                    _ => Quality::Long,
                };
                let outcome = BenchOutcome::Done {
                    bench: b.bench,
                    backend: b.backend,
                    report: b.report,
                };
                self.chosen = Some(Chosen {
                    model: b.model,
                    quality,
                });
                outcome
            }
            // No live stems: the first reason is the one the page gives.
            Err(report) => BenchOutcome::Skipped(
                report
                    .best
                    .err()
                    .or(report.fast.err())
                    .unwrap_or(fades_capability::Skipped::Unsupported),
            ),
        })
    }

    fn run(
        &mut self,
        s: Scenario,
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<Measured, Abort> {
        self.watch.tick()?;
        if self.seconds == 0 {
            self.seconds = self.config.timing.material_s.unwrap_or_else(|| {
                guard::material_seconds(crate::memory::limited(), self.watch.available)
            });
        }
        self.watch.scenario = Sampler::default();
        let mut driver = Driver::new(self.config);
        audio::effects(driver.controller(), self.config.rate);
        let observed = match s.stems {
            StemMode::Realtime => self.play_live(&mut driver, s, progress),
            _ => self.play_files(&mut driver, s, progress),
        };
        // Whatever happened, the stream gets its own engine back alone.
        driver.remove();
        Ok(measure::measured(s, &observed?))
    }
}

/// The result from the schedule's parts.
pub fn assemble(
    config: &Config,
    measured_in: MeasuredIn,
    executed: Executed,
    memory: MemoryResult,
) -> Capability {
    let (backend, bench) = match executed.bench {
        Some((bench, backend)) => (backend, Some(bench)),
        None => (fades_capability::Backend::Unknown, None),
    };
    let (quality, hop) = match &bench {
        Some(b) => (
            match b.model {
                fades_capability::StemModel::Short => fades_capability::ModelWindow::Short,
                _ => fades_capability::ModelWindow::Long,
            },
            b.hop_s,
        ),
        None => (window_of(config.quality), hop_s(config.quality)),
    };
    Capability {
        device: config.device.clone(),
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        measured_at: crate::device_test::now_s(),
        backend,
        quality,
        hop_s: hop,
        audio: fades_capability::AudioResult {
            measured_in,
            sample_rate: config.rate,
            period_frames: config.period,
            ..fades_capability::AudioResult::default()
        },
        memory,
        scenarios: executed.results,
        stem_bench: bench,
        stem_benches: executed.benches,
        ..Capability::default()
    }
}

/// The whole test on the real engine: the bench, the scenarios, the result.
pub fn run_test(
    config: &Config,
    cancel: &AtomicBool,
    watching: &Watching,
    notify: &Notifier,
) -> Result<Capability, Abort> {
    let mut lab = RealLab::new(config, cancel, watching);
    lab.watch.tick()?;
    let env = Env {
        limited_memory: crate::memory::limited(),
    };
    let measured_in = config.measured_in();
    let executed = super::execute(&mut lab, config.with_stems, env, &mut |u: Update| {
        notify.send(u);
    })?;
    let memory = lab.watch.sampler.result();
    Ok(assemble(config, measured_in, executed, memory))
}

/// The seconds the page promises before it starts.
pub fn promised_secs(timing: &Timing, with_stems: bool, quality: Quality) -> u32 {
    timing.typical_secs(with_stems, hop_s(quality))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;

    use fades_capability::{Backend, BenchBackend, ModelWindow, StemBench, StemModel};

    use super::*;
    use crate::device_test::{Message, Mode, Models};

    /// A config that renders the engine itself, for tiny durations, with the
    /// stem models nowhere.
    fn config(with_stems: bool) -> Config {
        Config {
            mode: Mode::Offline,
            rate: 44_100,
            period: fades_engine::DEFAULT_BUFFER_FRAMES,
            quality: Quality::Long,
            models: Models::beside(std::path::Path::new("/nowhere/model.onnx")),
            can_pick_model: false,
            with_stems,
            device: crate::device_test::this_device(),
            timing: Timing::QUICK,
        }
    }

    fn notifier() -> (Notifier, mpsc::Receiver<Message>) {
        let (tx, rx) = mpsc::channel();
        let notify = Notifier {
            tx,
            wake: Box::new(|| {}),
            last: std::sync::Mutex::new(None),
        };
        (notify, rx)
    }

    #[test]
    fn the_plain_scenarios_run_on_the_offline_engine_and_become_a_result_with_scenarios() {
        let config = config(false);
        let (notify, rx) = notifier();
        let (cancel, watching) = (AtomicBool::new(false), Watching::default());
        let c = run_test(&config, &cancel, &watching, &notify).expect("it finishes");
        assert!(!c.scenarios.is_empty(), "the grid's results are in it");
        assert!(c.scenarios.iter().all(|r| r.stems == StemMode::None));
        assert_eq!(c.audio.measured_in, MeasuredIn::Offline);
        assert_eq!(c.audio.sample_rate, 44_100);
        assert_eq!(c.stem_bench, None, "no stems, no bench");
        assert_eq!(c.backend, Backend::Unknown);
        assert!(c.scenarios[0].worst_ms > 0.0, "the callbacks were timed");
        // What it said reached the page: a start and a result for each.
        let said: Vec<_> = rx.try_iter().collect();
        let started = said
            .iter()
            .filter(|m| matches!(m, Message::Update(Update::Started(_))))
            .count();
        let done = said
            .iter()
            .filter(|m| matches!(m, Message::Update(Update::Done { .. })))
            .count();
        assert!(started >= 1 && started == done, "{started} {done}");
    }

    #[test]
    fn with_no_stem_model_the_bench_is_skipped_but_the_stem_files_still_play() {
        let config = config(true);
        let (notify, rx) = notifier();
        let (cancel, watching) = (AtomicBool::new(false), Watching::default());
        let c = run_test(&config, &cancel, &watching, &notify).expect("it finishes");
        assert_eq!(c.stem_bench, None);
        assert!(c.scenarios.iter().any(|r| r.stems == StemMode::Offline));
        assert!(c.scenarios.iter().all(|r| r.stems != StemMode::Realtime));
        let said: Vec<_> = rx.try_iter().collect();
        assert!(said.iter().any(|m| matches!(
            m,
            Message::Update(Update::BenchSkipped(
                fades_capability::Skipped::NoModel | fades_capability::Skipped::Unsupported
            ))
        )));
    }

    #[test]
    fn cancel_stops_it_before_anything_plays_and_nothing_is_kept() {
        let config = config(true);
        let (notify, rx) = notifier();
        let (cancel, watching) = (AtomicBool::new(true), Watching::default());
        let stopped = run_test(&config, &cancel, &watching, &notify).unwrap_err();
        assert_eq!(stopped, Abort::Cancelled);
        assert!(rx.try_iter().next().is_none(), "it said nothing");
    }

    #[test]
    fn a_person_starting_a_deck_stops_it_between_two_blocks() {
        let config = config(false);
        let (notify, _rx) = notifier();
        let (cancel, watching) = (AtomicBool::new(false), Watching::default());
        watching.deck_playing.store(true, Ordering::Relaxed);
        assert_eq!(
            run_test(&config, &cancel, &watching, &notify).unwrap_err(),
            Abort::DeckStarted
        );
    }

    #[test]
    fn the_result_takes_its_window_and_hop_from_the_bench_and_else_from_the_preference() {
        let config = config(true);
        let none = assemble(
            &config,
            MeasuredIn::Offline,
            Executed {
                bench: None,
                benches: Vec::new(),
                results: Vec::new(),
            },
            MemoryResult::default(),
        );
        assert_eq!(none.quality, ModelWindow::Long);
        assert!((none.hop_s - hop_s(Quality::Long)).abs() < 1e-6);
        let bench = StemBench {
            backend: BenchBackend::Cpu,
            model: StemModel::Short,
            window_s: 1.0,
            hop_s: hop_s(Quality::Short),
            gpu_valid_db: None,
            cpu_window_s: Some(1.0),
        };
        let short = assemble(
            &config,
            MeasuredIn::Live,
            Executed {
                bench: Some((bench, Backend::Cpu { threads: 4 })),
                benches: vec![bench],
                results: Vec::new(),
            },
            MemoryResult::default(),
        );
        assert_eq!(short.quality, ModelWindow::Short);
        assert!((short.hop_s - hop_s(Quality::Short)).abs() < 1e-6);
        assert_eq!(short.backend, Backend::Cpu { threads: 4 });
        assert_eq!(short.stem_bench, Some(bench));
        assert_eq!(short.stem_benches, vec![bench]);
        assert_eq!(short.audio.measured_in, MeasuredIn::Live);
    }
}
