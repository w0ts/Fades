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
use super::live::{Jobs, WindowTime};
use super::long::{self, LongRow, SpanEnd, SpanFigures, Spans};
use super::measure::{self, Observed};
use super::timing::Timing;
use super::{BenchOutcome, Executed, Lab, SoFar, Update};
use crate::device_test::audio::{self, Material, PhaseStats};
use crate::device_test::memory::{self, Sampler};
use crate::device_test::stems::{CLIP_SECONDS, Real, Windows};
use crate::device_test::{Abort, Config, Driver, Notifier, Watching, guard, hop_s, window_of};
use crate::stem_jobs::LoadWatch;

/// How often the long row's rest looks at the memory, the decks and Cancel.
const REST_TICK: Duration = Duration::from_millis(100);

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
/// numbers counted so far once the count has begun (a callback lasts
/// `period_ms`).
fn settle_and_count(
    watch: &mut Watch<'_>,
    driver: &mut Driver,
    (settle, count, period_ms): (Duration, Duration, f32),
    each: &mut dyn FnMut(&mut Driver),
    progress: &mut dyn FnMut(f32, Option<SoFar>),
) -> Result<PhaseStats, Abort> {
    let part = settle.as_secs_f32() / (settle + count).as_secs_f32();
    watch.wait(driver, settle, each, &mut |f, _| progress(f * part, None))?;
    driver.begin();
    watch.wait(driver, count, each, &mut |f, d| {
        progress(
            part + f * (1.0 - part),
            measure::so_far(&d.so_far(), period_ms),
        );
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
    /// The last run's keylock preparer (`Driver::prepare_note`).
    prepare_note: String,
    /// What streaming did while the last live run played (its decks' pools
    /// and files are gone by the time its line is written).
    streaming: Option<fades_engine::StreamCounters>,
}

impl<'a> RealLab<'a> {
    pub fn new(config: &'a Config, cancel: &'a AtomicBool, watching: &'a Watching) -> Self {
        Self {
            config,
            watch: Watch::new(cancel, watching),
            chosen: None,
            seconds: 0,
            prepare_note: String::new(),
            streaming: None,
        }
    }

    /// A callback's time in milliseconds.
    fn period_ms(&self) -> f32 {
        measure::period_ms(self.config.period, self.config.rate)
    }

    /// The hop of the model the live scenarios use.
    fn hop(&self) -> f32 {
        hop_s(
            self.chosen
                .as_ref()
                .map_or(self.config.quality, |c| c.quality),
        )
    }

    /// What the run observed; `buffer`: the live stems' watch (none for
    /// plain tracks and stem files).
    fn observed(
        &self,
        stats: PhaseStats,
        windows: &[WindowTime],
        buffer: Option<&BufferWatch>,
    ) -> Observed {
        let windows: Vec<f32> = windows.iter().map(|w| w.cycle_s).collect();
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
            min_stem_buffer_s: buffer.and_then(BufferWatch::least_s),
            first_stems_s: buffer.and_then(BufferWatch::first_stems_s),
            hop_s: self.hop(),
            period_ms: self.period_ms(),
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
        Ok(self.observed(stats, &[], None))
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
        let times = (
            timing.settle_for(s.stems),
            timing.count_for(s.stems, hop),
            self.period_ms(),
        );
        settle_and_count(&mut self.watch, driver, times, each, progress)
    }

    /// Plays plain tracks whose stems are separated live, one track a deck,
    /// by the app's own worker on a thread of its own. `long`: counted that
    /// long (the long row) with a log line every `long::SPAN`, else as the
    /// timing says.
    fn play_live(
        &mut self,
        driver: &mut Driver,
        s: Scenario,
        long: Option<Duration>,
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<Observed, Abort> {
        let decks = usize::from(s.decks);
        let (timing, hop) = (self.config.timing, self.hop());
        let count = long.unwrap_or_else(|| timing.count_for(s.stems, hop));
        let secs = timing.live_material_for(count, hop);
        let mixes: Vec<_> = (0..decks)
            .map(|d| audio::mix_for(self.config.rate, secs, d))
            .collect();
        let fine = s.keylock == fades_capability::KeylockQuality::Fine;
        let mut streams = StreamWatch::new();
        let jobs = Jobs::start(driver.controller(), decks, fine, &mixes);
        audio::play(driver.controller(), 0, decks);
        driver.install()?;
        let stop = AtomicBool::new(false);
        let windows = Mutex::new(Vec::new());
        let period_ms = self.period_ms();
        let mut spans =
            long.map(|_| Spans::new(long::SPAN, timing.settle_for(s.stems).as_secs_f32()));
        let Some(separator) = self.chosen.as_mut().and_then(|c| c.model.real.separator()) else {
            return Err(Abort::Busy);
        };
        let watch = &mut self.watch;
        let began = Instant::now();
        let mut buffer = BufferWatch::new(decks);
        let mut load = LoadWatch::default();
        let stats = std::thread::scope(|scope| {
            scope.spawn(|| {
                crate::stem_jobs::lower_test_thread();
                jobs.serve(separator, &stop, &windows);
            });
            let mut each = |d: &mut Driver| {
                let state = d.controller().state();
                let load_permille = load.observe(Instant::now(), &d.histogram());
                jobs.follow(&state, d.dropouts(), load_permille);
                let now = began.elapsed().as_secs_f32();
                if buffer.due(now) {
                    buffer.read(now, &jobs.buffers(&state));
                }
                if let Some(spans) = spans.as_mut()
                    && let Some(end) = spans.due(now, windows.lock().map_or(0, |w| w.len()))
                {
                    let streaming = streams.look();
                    log_span(d, &end, &windows, &mut buffer, period_ms, &streaming);
                }
            };
            let times = (timing.settle_for(s.stems), count, period_ms);
            let counted = settle_and_count(watch, driver, times, &mut each, progress);
            stop.store(true, Ordering::Relaxed);
            counted
        });
        self.streaming = Some(streams.look());
        let stats = stats?;
        let windows = windows.into_inner().unwrap_or_default();
        Ok(self.observed(stats, &windows, Some(&buffer)))
    }

    /// One scenario on a fresh engine; `long` as `play_live` has it.
    fn run_counted(
        &mut self,
        s: Scenario,
        long: Option<Duration>,
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<Measured, Abort> {
        self.watch.tick()?;
        if self.seconds == 0 {
            self.seconds = self.config.timing.material_s.unwrap_or_else(|| {
                guard::material_seconds(crate::memory::limited(), self.watch.available)
            });
        }
        self.watch.scenario = Sampler::default();
        self.streaming = None;
        let mut driver = Driver::new(self.config);
        audio::effects(driver.controller(), self.config.rate);
        let observed = match s.stems {
            StemMode::Realtime => self.play_live(&mut driver, s, long, progress),
            _ => self.play_files(&mut driver, s, progress),
        };
        self.prepare_note = driver.prepare_note();
        // Whatever happened, the stream gets its own engine back alone, and
        // the test's engine is freed here before the next one is built.
        driver.remove();
        drop(driver);
        log::info!(
            "performance test: scenario's engine freed, footprint now {:?} MiB",
            memory::read().1.map(|b| b >> 20)
        );
        Ok(measure::measured(s, &observed?))
    }
}

/// What streaming does while a run plays: the counters when it began and
/// what it has seen since (`streaming::during`).
struct StreamWatch {
    base: fades_engine::StreamCounters,
    seen: fades_engine::StreamCounters,
}

impl StreamWatch {
    fn new() -> Self {
        let base = fades_engine::streamed::counters();
        Self {
            base,
            seen: fades_engine::StreamCounters::default(),
        }
    }

    /// What streaming did since the run began, as of now.
    fn look(&mut self) -> fades_engine::StreamCounters {
        let now = fades_engine::streamed::counters();
        self.seen = crate::streaming::during(&self.base, &self.seen, &now);
        self.seen
    }
}

/// The long row's line for the span that ended (`end`): its windows, the
/// least buffer and the callbacks since the last span, the thermal state,
/// the footprint now and what streaming did so far (`streaming`).
fn log_span(
    driver: &mut Driver,
    end: &SpanEnd,
    windows: &Mutex<Vec<WindowTime>>,
    buffer: &mut BufferWatch,
    period_ms: f32,
    streaming: &fades_engine::StreamCounters,
) {
    let span: Vec<WindowTime> = windows.lock().map_or_else(
        |_| Vec::new(),
        |all| all.get(end.windows.clone()).unwrap_or_default().to_vec(),
    );
    let figures = SpanFigures {
        from_s: end.from_s,
        to_s: end.to_s,
        windows: &span,
        least_buffer_s: buffer.take_span_least(),
        audio: measure::so_far(&driver.span(), period_ms),
        thermal: crate::spikes::system::now().map(|(thermal, _)| thermal),
        footprint_mib: memory::read().1.map(|b| b >> 20),
    };
    log::info!(
        "performance test: {}; {}",
        long::span_line(&figures),
        crate::streaming::log_text(streaming)
    );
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

    fn prepare_note(&self) -> String {
        self.prepare_note.clone()
    }

    fn streaming_note(&self) -> String {
        let seen = self
            .streaming
            .unwrap_or_else(fades_engine::streamed::counters);
        crate::streaming::log_text(&seen)
    }

    fn run(
        &mut self,
        s: Scenario,
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<Measured, Abort> {
        self.run_counted(s, None, progress)
    }

    fn rest(&mut self, time: Duration) -> Result<(), Abort> {
        let began = Instant::now();
        loop {
            self.watch.tick()?;
            let left = time.saturating_sub(began.elapsed());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(REST_TICK));
        }
        log::info!(
            "performance test: long row: rested {} s, thermal {}, footprint {:?} MiB",
            time.as_secs(),
            long::thermal_text(crate::spikes::system::now().map(|(thermal, _)| thermal)),
            self.watch.footprint.map(|b| b >> 20)
        );
        Ok(())
    }

    fn run_long(
        &mut self,
        s: Scenario,
        count: Duration,
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<Measured, Abort> {
        self.run_counted(s, Some(count), progress)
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

/// The long row on the real engine (`long::execute_long`): its result, or
/// none when this device has no live stems.
pub fn run_long(
    config: &Config,
    row: LongRow,
    cancel: &AtomicBool,
    watching: &Watching,
    notify: &Notifier,
) -> Result<Option<fades_capability::ScenarioResult>, Abort> {
    let mut lab = RealLab::new(config, cancel, watching);
    lab.watch.tick()?;
    let env = Env {
        limited_memory: crate::memory::limited(),
    };
    long::execute_long(&mut lab, row, config.with_stems, env, &mut |u: Update| {
        notify.send(u);
    })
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
            long: None,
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
    fn the_long_row_without_a_stem_model_plays_nothing_and_its_rest_watches_cancel() {
        let config = config(true);
        let (notify, rx) = notifier();
        let (cancel, watching) = (AtomicBool::new(false), Watching::default());
        let row = LongRow::playing(1).expect("a row");
        assert_eq!(
            run_long(&config, row, &cancel, &watching, &notify),
            Ok(None)
        );
        let said: Vec<_> = rx.try_iter().collect();
        assert!(
            !said
                .iter()
                .any(|m| matches!(m, Message::Update(Update::Started(_)))),
            "no row started"
        );
        let mut lab = RealLab::new(&config, &cancel, &watching);
        assert_eq!(lab.rest(Duration::from_millis(30)), Ok(()));
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(lab.rest(Duration::from_secs(60)), Err(Abort::Cancelled));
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
