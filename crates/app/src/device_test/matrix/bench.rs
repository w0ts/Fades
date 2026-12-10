//! The stem bench: ONE backend, ONE track, a few windows timed in steady
//! state, for BOTH models (Best, then Fast), one resident at a time. The
//! graphics processor is used whenever it validated (the separator checks it
//! against the processor when it loads, so a device that is the GPU after the
//! load is a validated one) and then no processor timing is taken; the
//! processor is timed only when there is no graphics processor that works.
//! The model in use comes from the two numbers (`choose_model`). More tracks
//! scale linearly, so one is enough.

use fades_capability::{
    Backend, BenchBackend, Skipped, StemBench, StemModel, choose_backend, choose_model,
};
use fades_separate::Quality;

use crate::device_test::Abort;
use crate::device_test::stems::{Loaded, WARM_WINDOWS, Windows, median};

/// Windows timed after the cold one.
pub const SCORED_WINDOWS: usize = 3;

/// What the machine says of its memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    /// A device that stops an app by its memory.
    pub limited: bool,
    pub physical: u64,
    pub available: Option<u64>,
}

impl Machine {
    pub fn now() -> Self {
        Self {
            limited: crate::memory::limited(),
            physical: crate::memory::physical(),
            available: crate::memory::available(),
        }
    }

    /// Whether a model may be loaded (`best`: the long one): on a device that
    /// stops an app by its memory the long model needs the memory the
    /// preference gives it, and any model the room Core ML itself needs.
    pub fn may_load(self, best: bool) -> Result<(), Skipped> {
        if !self.limited {
            return Ok(());
        }
        if best && self.physical < fades_separate::BEST_MIN_MEMORY {
            return Err(Skipped::NotEnoughMemory);
        }
        match self.available {
            Some(a) if a >= fades_separate::coreml::MIN_TO_LOAD => Ok(()),
            _ => Err(Skipped::NotEnoughMemory),
        }
    }
}

/// A model's windows timed.
#[derive(Debug, Clone, PartialEq)]
struct Timed {
    backend: Backend,
    window_s: f32,
}

/// Loads the model and times its windows: the cold first one is run and not
/// counted. `Err` inside is why the model gave no number (a result); the
/// outer `Err` is an abort.
fn time_model<W: Windows>(
    w: &mut W,
    check: &mut dyn FnMut() -> Result<(), Abort>,
) -> Result<Result<Timed, Skipped>, Abort> {
    let Loaded { backend, .. } = match w.load() {
        Ok(l) => l,
        Err(why) => return Ok(Err(why)),
    };
    w.new_jobs(1);
    let mut times = Vec::with_capacity(SCORED_WINDOWS);
    for k in 0..WARM_WINDOWS + SCORED_WINDOWS {
        check()?;
        match w.run(0, k) {
            Ok(took) if k >= WARM_WINDOWS => times.push(took.as_secs_f32()),
            Ok(_) => {}
            Err(e) => return Ok(Err(Skipped::Failed(e))),
        }
    }
    Ok(Ok(Timed {
        backend,
        window_s: median(times),
    }))
}

/// What each model's bench came to: a number, or why there is none.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchReport {
    /// The long model (Best).
    pub best: Result<StemBench, Skipped>,
    /// The short model (Fast).
    pub fast: Result<StemBench, Skipped>,
}

/// One model's row on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchRow {
    pub model: StemModel,
    pub bench: Result<StemBench, Skipped>,
    /// The model the live scenarios use.
    pub in_use: bool,
}

impl BenchReport {
    /// The model the live scenarios use, from the measured numbers: the Long
    /// one when it keeps up (`choose_model`), the Short one when it does not
    /// or when it is the only one measured; none when nothing was measured.
    pub fn chosen(&self) -> Option<StemModel> {
        match (&self.best, &self.fast) {
            (Ok(b), Ok(_)) => Some(choose_model(b.window_s, b.hop_s)),
            (Ok(_), Err(_)) => Some(StemModel::Long),
            (Err(_), Ok(_)) => Some(StemModel::Short),
            (Err(_), Err(_)) => None,
        }
    }

    /// The measured models, Best first.
    pub fn measured(&self) -> Vec<StemBench> {
        [&self.best, &self.fast]
            .into_iter()
            .filter_map(|r| r.as_ref().ok().copied())
            .collect()
    }

    /// The two rows, Best first.
    pub fn rows(&self) -> Vec<BenchRow> {
        let chosen = self.chosen();
        [
            (StemModel::Long, &self.best),
            (StemModel::Short, &self.fast),
        ]
        .into_iter()
        .map(|(model, bench)| BenchRow {
            model,
            bench: bench.clone(),
            in_use: chosen == Some(model),
        })
        .collect()
    }
}

/// The bench's result and the model that stays loaded for the live scenarios.
#[derive(Debug)]
pub struct Benched<W> {
    pub model: W,
    /// The bench of the model that stays loaded.
    pub bench: StemBench,
    pub backend: Backend,
    /// Both models' benches.
    pub report: BenchReport,
}

fn bench_of(timed: &Timed, quality: Quality, hop_s: f32) -> StemBench {
    let gpu = (!matches!(timed.backend, Backend::Cpu { .. } | Backend::Unknown))
        .then_some(fades_separate::device::MIN_MATCH_DB as f32);
    let backend = choose_backend(gpu, fades_separate::device::MIN_MATCH_DB as f32);
    StemBench {
        backend,
        model: match quality {
            Quality::Long => StemModel::Long,
            Quality::Short => StemModel::Short,
        },
        window_s: timed.window_s,
        hop_s,
        // The separator only uses the graphics processor when it matched the
        // processor by at least the bar; the exact figure is not kept.
        gpu_valid_db: gpu,
        // Never taken when a graphics processor validated.
        cpu_window_s: (backend == BenchBackend::Cpu).then_some(timed.window_s),
    }
}

/// Runs the bench: `make` builds the windows of a model (not loaded yet),
/// `hop` is the hop of a model in seconds, `may_pick` whether the Short model
/// may be used at all (it may not where the system only runs the Long one: it
/// is then skipped as unsupported). Both models are always timed, Best first,
/// ONE resident at a time: the first is let go before the second loads. The
/// model in use stays loaded for the live scenarios; when that is the one let
/// go, it is loaded again. `Err` inside: no live stems on this device, with
/// what each model gave.
pub fn run<W: Windows>(
    make: &mut dyn FnMut(Quality) -> W,
    hop: &dyn Fn(Quality) -> f32,
    may_pick: bool,
    check: &mut dyn FnMut() -> Result<(), Abort>,
) -> Result<Result<Benched<W>, BenchReport>, Abort> {
    let mut best = make(Quality::Long);
    let best_t = time_model(&mut best, check)?;
    let mut kept = Some(best);
    let fast_t = if may_pick {
        drop(kept.take());
        let mut fast = make(Quality::Short);
        let t = time_model(&mut fast, check)?;
        kept = Some(fast);
        t
    } else {
        Err(Skipped::Unsupported)
    };
    let report = BenchReport {
        best: best_t
            .clone()
            .map(|t| bench_of(&t, Quality::Long, hop(Quality::Long))),
        fast: fast_t
            .clone()
            .map(|t| bench_of(&t, Quality::Short, hop(Quality::Short))),
    };
    let (timed, quality) = match report.chosen() {
        Some(StemModel::Short) => (fast_t, Quality::Short),
        Some(_) => (best_t, Quality::Long),
        None => return Ok(Err(report)),
    };
    let (Ok(timed), Some(mut model)) = (timed, kept) else {
        return Ok(Err(report));
    };
    // The Long model was let go for the Short one: it is the one in use, so
    // it comes back (the Short one is dropped first: one resident at a time).
    if quality == Quality::Long && may_pick {
        drop(model);
        model = make(Quality::Long);
        if model.load().is_err() {
            return Ok(Err(report));
        }
    }
    Ok(Ok(Benched {
        bench: bench_of(&timed, quality, hop(quality)),
        backend: timed.backend,
        model,
        report,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::time::Duration;

    /// A model with made-up timings: its quality, the time of every window
    /// after the first, and how it loads.
    struct Fake {
        quality: Quality,
        window: f32,
        load: Result<Backend, Skipped>,
        log: std::rc::Rc<RefCell<Vec<String>>>,
    }

    impl Windows for Fake {
        fn load(&mut self) -> Result<Loaded, Skipped> {
            self.log
                .borrow_mut()
                .push(format!("load {:?}", self.quality));
            self.load.clone().map(|backend| Loaded {
                backend,
                load_s: 0.1,
            })
        }
        fn new_jobs(&mut self, n: usize) {
            assert_eq!(n, 1, "one track");
        }
        fn run(&mut self, job: usize, k: usize) -> Result<Duration, String> {
            assert_eq!(job, 0);
            self.log.borrow_mut().push(format!("window {k}"));
            // The first window is the cold one: ten times slower.
            let s = if k == 0 {
                10.0 * self.window
            } else {
                self.window
            };
            Ok(Duration::from_secs_f32(s))
        }
    }

    fn hop(q: Quality) -> f32 {
        match q {
            Quality::Long => 7.8,
            Quality::Short => 3.9,
        }
    }

    fn bench_with(
        long: (f32, Result<Backend, Skipped>),
        short: (f32, Result<Backend, Skipped>),
        may_pick: bool,
    ) -> (Result<Benched<Fake>, BenchReport>, Vec<String>) {
        let log = std::rc::Rc::new(RefCell::new(Vec::new()));
        let l2 = log.clone();
        let mut make = move |q| {
            let (window, load) = if q == Quality::Long {
                long.clone()
            } else {
                short.clone()
            };
            Fake {
                quality: q,
                window,
                load,
                log: l2.clone(),
            }
        };
        let result = run(&mut make, &hop, may_pick, &mut || Ok(())).unwrap();
        let lines = log.borrow().clone();
        (result, lines)
    }

    const CPU: Backend = Backend::Cpu { threads: 4 };

    fn loads(log: &[String]) -> Vec<&str> {
        log.iter()
            .filter(|l| l.starts_with("load"))
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn both_models_are_timed_and_the_cold_window_is_not_scored() {
        let (r, log) = bench_with((2.0, Ok(CPU)), (1.0, Ok(CPU)), true);
        let b = r.unwrap();
        let (best, fast) = (b.report.best.unwrap(), b.report.fast.unwrap());
        assert_eq!(
            (best.model, fast.model),
            (StemModel::Long, StemModel::Short)
        );
        assert!((best.window_s - 2.0).abs() < 1e-5, "{}", best.window_s);
        assert!((fast.window_s - 1.0).abs() < 1e-5, "{}", fast.window_s);
        assert!((best.hop_s - 7.8).abs() < 1e-6 && (fast.hop_s - 3.9).abs() < 1e-6);
        // 1 warm + 3 scored windows each; the Long model comes back for use.
        assert_eq!(
            loads(&log),
            ["load Long", "load Short", "load Long"],
            "one at a time, the one in use loaded again"
        );
        assert_eq!(log.iter().filter(|l| l.starts_with("window")).count(), 8);
        assert_eq!(b.bench.model, StemModel::Long, "2.0 s is under 0.8 x 7.8");
        assert_eq!(b.model.quality, Quality::Long);
    }

    #[test]
    fn the_model_in_use_is_the_long_one_when_it_keeps_up_else_the_short_one() {
        // 0.8 x 7.8 = 6.24: a 6.5 s window is too slow for the Long model.
        let (r, log) = bench_with((6.5, Ok(CPU)), (1.0, Ok(CPU)), true);
        let b = r.unwrap();
        assert_eq!(b.bench.model, StemModel::Short);
        assert!((b.bench.window_s - 1.0).abs() < 1e-5 && (b.bench.hop_s - 3.9).abs() < 1e-6);
        assert_eq!(b.model.quality, Quality::Short);
        assert_eq!(loads(&log), ["load Long", "load Short"], "no reload");
        assert!(b.report.best.is_ok(), "the slow one is still shown");
        // Just under the line it stays Long.
        let (r, _) = bench_with((6.2, Ok(CPU)), (1.0, Ok(CPU)), true);
        assert_eq!(r.unwrap().bench.model, StemModel::Long);
    }

    #[test]
    fn a_validated_graphics_processor_is_used_and_no_processor_time_is_kept() {
        let (r, _) = bench_with((1.0, Ok(Backend::CoreMl)), (0.5, Ok(CPU)), true);
        let b = r.unwrap();
        let best = b.report.best.unwrap();
        assert_eq!(best.backend, BenchBackend::Gpu);
        assert!(best.gpu_valid_db.is_some());
        assert_eq!(
            best.cpu_window_s, None,
            "never recorded when a GPU validated"
        );
        assert_eq!(b.backend, Backend::CoreMl, "the model in use's backend");
        // Each model has its own backend.
        assert_eq!(b.report.fast.unwrap().backend, BenchBackend::Cpu);
    }

    #[test]
    fn with_no_graphics_processor_the_processors_window_is_the_one_kept() {
        let (r, _) = bench_with((3.0, Ok(CPU)), (1.0, Ok(CPU)), true);
        let b = r.unwrap().bench;
        assert_eq!(b.backend, BenchBackend::Cpu);
        assert_eq!(b.gpu_valid_db, None);
        assert!((b.cpu_window_s.unwrap() - 3.0).abs() < 1e-5);
    }

    #[test]
    fn where_only_the_long_model_runs_the_short_one_is_skipped_and_never_loaded() {
        let (r, log) = bench_with((6.5, Ok(CPU)), (1.0, Ok(CPU)), false);
        let b = r.unwrap();
        assert_eq!(b.bench.model, StemModel::Long, "the only one there is");
        assert_eq!(b.report.fast, Err(Skipped::Unsupported));
        assert_eq!(loads(&log), ["load Long"], "and no reload");
    }

    #[test]
    fn a_model_that_will_not_load_is_skipped_and_the_other_is_used() {
        let (r, log) = bench_with((0.0, Err(Skipped::NotEnoughMemory)), (1.0, Ok(CPU)), true);
        let b = r.unwrap();
        assert_eq!(b.bench.model, StemModel::Short);
        assert_eq!(b.report.best, Err(Skipped::NotEnoughMemory));
        assert_eq!(loads(&log), ["load Long", "load Short"]);
        let (r, _) = bench_with((1.0, Ok(CPU)), (0.0, Err(Skipped::NoModel)), true);
        let b = r.unwrap();
        assert_eq!(b.bench.model, StemModel::Long);
        assert_eq!(b.report.fast, Err(Skipped::NoModel));
    }

    #[test]
    fn with_no_model_that_loads_there_are_no_live_stems_and_each_says_why() {
        let (r, _) = bench_with((0.0, Err(Skipped::NoModel)), (1.0, Ok(CPU)), false);
        let report = r.err().unwrap();
        assert_eq!(report.best, Err(Skipped::NoModel));
        assert_eq!(report.fast, Err(Skipped::Unsupported));
        assert_eq!(report.chosen(), None);
        let (r, _) = bench_with(
            (0.0, Err(Skipped::NotEnoughMemory)),
            (0.0, Err(Skipped::NoModel)),
            true,
        );
        let report = r.err().unwrap();
        assert_eq!(
            (report.best, report.fast),
            (Err(Skipped::NotEnoughMemory), Err(Skipped::NoModel))
        );
    }

    #[test]
    fn the_report_rows_come_best_first_and_mark_the_model_in_use() {
        let sample = |model, window_s| StemBench {
            model,
            window_s,
            hop_s: 7.8,
            ..StemBench::default()
        };
        let both = BenchReport {
            best: Ok(sample(StemModel::Long, 7.0)),
            fast: Ok(sample(StemModel::Short, 1.0)),
        };
        assert_eq!(both.chosen(), Some(StemModel::Short));
        let rows = both.rows();
        assert_eq!((rows[0].model, rows[0].in_use), (StemModel::Long, false));
        assert_eq!((rows[1].model, rows[1].in_use), (StemModel::Short, true));
        assert_eq!(both.measured().len(), 2);
        let one = BenchReport {
            best: Err(Skipped::NoModel),
            fast: Ok(sample(StemModel::Short, 9.0)),
        };
        assert_eq!(
            one.chosen(),
            Some(StemModel::Short),
            "slow but the only one"
        );
        assert_eq!(one.measured().len(), 1);
        assert!(one.rows()[0].bench.is_err() && !one.rows()[0].in_use);
    }

    #[test]
    fn an_abort_between_windows_stops_the_bench() {
        let log = std::rc::Rc::new(RefCell::new(Vec::new()));
        let mut make = |q| Fake {
            quality: q,
            window: 1.0,
            load: Ok(CPU),
            log: log.clone(),
        };
        let calls = Cell::new(0);
        let r = run(&mut make, &hop, true, &mut || {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                Err(Abort::Cancelled)
            } else {
                Ok(())
            }
        });
        assert_eq!(r.err(), Some(Abort::Cancelled));
        assert!(
            log.borrow()
                .iter()
                .filter(|l| l.starts_with("window"))
                .count()
                < 3
        );
    }

    #[test]
    fn a_device_short_of_memory_skips_a_model_and_the_long_one_needs_its_memory() {
        let gib = 1u64 << 30;
        let ipad = Machine {
            limited: true,
            physical: 4 * gib,
            available: Some(2 * gib),
        };
        assert_eq!(ipad.may_load(false), Ok(()));
        assert_eq!(ipad.may_load(true), Err(Skipped::NotEnoughMemory));
        let low = Machine {
            available: Some(gib),
            ..ipad
        };
        assert_eq!(low.may_load(false), Err(Skipped::NotEnoughMemory));
        let silent = Machine {
            available: None,
            ..ipad
        };
        assert_eq!(silent.may_load(false), Err(Skipped::NotEnoughMemory));
        let mac = Machine {
            limited: false,
            physical: 64 * gib,
            available: None,
        };
        assert_eq!(mac.may_load(true), Ok(()));
    }
}
