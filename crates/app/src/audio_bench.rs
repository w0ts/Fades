//! An audio bench with no taps: with `FADES_AUDIO_BENCH=1` in the
//! environment (`xcrun devicectl device process launch --environment-variables`)
//! the app plays the device test's synthetic decks, 2 and 4, plain and with
//! stems, through a shadow engine in the real callback and logs each case's
//! overruns, load and worst callback. The channel workers' own timing lines
//! (`fades-engine`, `worker_times`) come between them. Nothing plays out loud
//! and nothing is saved. `FADES_BENCH_SECONDS` (default 12) is the length of a
//! case, `FADES_BENCH_FINE=0` leaves keylock on Light.

use std::time::Duration;

use fades_engine::{Command, CommandSender, StatsReader};

use crate::device_test::audio::{self, Material, Snap};

/// The wait after the start, so the window and the log are up first.
const DELAY: Duration = Duration::from_secs(8);
const SETTLE: Duration = Duration::from_millis(1500);
const CASES: [(usize, Material, &str); 4] = [
    (2, Material::Plain, "2 decks plain"),
    (2, Material::Stems, "2 decks stems"),
    (4, Material::Plain, "4 decks plain"),
    (4, Material::Stems, "4 decks stems"),
];

/// What the bench was asked for, from the environment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Options {
    pub case: Duration,
    pub fine: bool,
}

/// `None` when the bench was not asked for.
pub(crate) fn options(
    bench: Option<&str>,
    seconds: Option<&str>,
    fine: Option<&str>,
) -> Option<Options> {
    if bench?.trim() != "1" {
        return None;
    }
    let secs = seconds
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
        .unwrap_or(12);
    Some(Options {
        case: Duration::from_secs(secs),
        fine: fine.is_none_or(|f| f.trim() != "0"),
    })
}

/// Starts the bench on a thread of its own when the environment asks.
pub(crate) fn maybe_start(sender: CommandSender, stats: StatsReader, rate: u32, period: u32) {
    let var = |name: &str| fades_formats::env::var(name);
    let Some(options) = options(
        var("FADES_AUDIO_BENCH").as_deref(),
        var("FADES_BENCH_SECONDS").as_deref(),
        var("FADES_BENCH_FINE").as_deref(),
    ) else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("audio-bench".into())
        .spawn(move || {
            std::thread::sleep(DELAY);
            run(&sender, &stats, rate, period, options);
        });
    if let Err(e) = spawned {
        log::warn!("audio bench: the thread did not start: {e}");
    }
}

fn snap(stats: &StatsReader) -> Snap {
    Snap {
        stats: stats.snapshot(),
        hist: stats.histogram(),
    }
}

fn run(sender: &CommandSender, stats: &StatsReader, rate: u32, period: u32, options: Options) {
    log::info!(
        "audio bench: start, {} s a case, fine keylock {}, rate {rate}, period {period}",
        options.case.as_secs(),
        options.fine
    );
    let (shadow, mut controller) = fades_engine::channel_for_device(rate, period);
    audio::effects(&mut controller, rate);
    if sender
        .send(Command::Shadow(Some(Box::new(shadow))))
        .is_err()
    {
        log::warn!("audio bench: the engine's queue is full");
        return;
    }
    // The workers are counted ready before they are used.
    std::thread::sleep(SETTLE);
    for (decks, material, name) in CASES {
        audio::load_decks(
            &mut controller,
            rate,
            60,
            options.fine,
            (0, decks),
            material,
        );
        audio::play(&mut controller, 0, decks);
        std::thread::sleep(SETTLE);
        let _ = stats.take_worst();
        let before = snap(stats);
        std::thread::sleep(options.case);
        let phase = audio::between(&before, &snap(stats), stats.take_worst());
        log::info!(
            "audio bench: {name}: {} callbacks, {} dropouts ({:.1} per s), worst {:.2} ms, p99 {:?}, mean {:?} permille of the budget",
            phase.calls,
            phase.dropouts,
            f64::from(phase.dropouts) / options.case.as_secs_f64(),
            phase.worst_ms,
            phase.p99_permille,
            phase.mean_permille,
        );
    }
    if sender.send(Command::Shadow(None)).is_err() {
        log::warn!("audio bench: could not take the bench decks away");
    }
    log::info!("audio bench: done");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bench_runs_only_when_asked() {
        assert_eq!(options(None, None, None), None);
        assert_eq!(options(Some("0"), None, None), None);
        let o = options(Some("1"), None, None).unwrap();
        assert_eq!((o.case, o.fine), (Duration::from_secs(12), true));
    }

    #[test]
    fn the_length_and_the_engine_can_be_chosen() {
        let o = options(Some("1"), Some("5"), Some("0")).unwrap();
        assert_eq!((o.case, o.fine), (Duration::from_secs(5), false));
        let o = options(Some("1"), Some("nonsense"), None).unwrap();
        assert_eq!(o.case, Duration::from_secs(12));
    }
}
