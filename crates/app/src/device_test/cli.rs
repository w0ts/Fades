//! The device test from a terminal, with no window: `Fades --device-test`
//! runs it on this computer and prints the result and the limits it gives as
//! JSON, so the scoring can be tuned without the screen. Nothing is saved
//! and no setting is read or changed.
//!
//! Flags: `--offline` (no audio device: the test renders its own engine),
//! `--no-stems` (the plain scenarios only, no stem bench),
//! `--plan` (print the scenarios the test considers and the time it
//! promises, then stop: nothing plays),
//! `--model <file>` (the stem model; the test never downloads it).

use std::path::PathBuf;
use std::time::Duration;

use fades_capability::{Env, limits};
use fades_engine::Engine;

use super::matrix::{self, timing::Timing};
use super::{Config, Mode, Models, Outcome};

#[derive(Debug, Default)]
struct Args {
    offline: bool,
    no_stems: bool,
    plan: bool,
    model: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut out = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--offline" => out.offline = true,
            "--no-stems" => out.no_stems = true,
            "--plan" => out.plan = true,
            "--model" => {
                out.model = Some(PathBuf::from(
                    it.next().ok_or("--model needs the model file")?,
                ));
            }
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok(out)
}

/// The plan, one line a scenario in the order the test starts looking at
/// them, and the time promised.
pub fn plan_lines(with_stems: bool, quality: fades_separate::Quality) -> Vec<String> {
    // The stem bench times both models, one after the other.
    let benches = ["stem bench, Best model", "stem bench, Fast model"];
    let mut lines: Vec<String> = benches
        .into_iter()
        .filter(|_| with_stems)
        .map(str::to_owned)
        .chain(matrix::order(with_stems, with_stems).into_iter().map(|s| {
            let stems = match s.stems {
                fades_capability::StemMode::None => "no stems",
                fades_capability::StemMode::Offline => "stem files",
                fades_capability::StemMode::Realtime => "live stems",
            };
            format!("{} decks, {stems}, {:?} keylock", s.decks, s.keylock)
        }))
        .collect();
    let secs = matrix::lab::promised_secs(&Timing::REAL, with_stems, quality);
    lines.push(format!("about {secs} s"));
    lines
}

/// Runs the test and prints; the exit code.
pub fn run(args: &[String]) -> i32 {
    let args = match parse(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("device test: {e}");
            return 2;
        }
    };
    let quality = fades_separate::resolve(fades_separate::Preference::Auto);
    if args.plan {
        for line in plan_lines(!args.no_stems, quality) {
            println!("{line}");
        }
        return 0;
    }
    let engine = if args.offline {
        None
    } else {
        match Engine::start(&fades_engine::Config::default()) {
            Ok(engine) => Some(engine),
            Err(e) => {
                eprintln!("device test: no audio ({e}); use --offline");
                return 1;
            }
        }
    };
    let models = Models::beside(
        &args
            .model
            .clone()
            .unwrap_or_else(crate::prefs::stem_model_path),
    );
    let (mode, rate, period, running) = match engine {
        Some(mut engine) => {
            let (rate, period) = (
                engine.info().sample_rate,
                super::period_of(engine.info().buffer_frames),
            );
            let mode = Mode::Live {
                sender: engine.controller().command_sender(),
                stats: engine.controller().stats_reader(),
            };
            (mode, rate, period, Some(engine))
        }
        None => (
            Mode::Offline,
            44_100,
            fades_engine::DEFAULT_BUFFER_FRAMES,
            None,
        ),
    };
    let config = Config {
        mode,
        rate,
        period,
        quality,
        models,
        can_pick_model: fades_separate::resolve(fades_separate::Preference::Fast)
            == fades_separate::Quality::Short,
        with_stems: !args.no_stems,
        device: super::this_device(),
        timing: Timing::REAL,
        long: None,
    };
    let mut handle = super::start(config, || {});
    let outcome = loop {
        if let Some(outcome) = handle.poll() {
            break outcome;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    drop(running);
    report(outcome)
}

/// Prints how the run ended; the exit code.
fn report(outcome: Outcome) -> i32 {
    match outcome {
        Outcome::Stopped(why) => {
            eprintln!("device test: {}", why.text());
            1
        }
        // This entry never asks for the long row; were it given, its
        // result is printed as it is.
        Outcome::Long(result) => {
            print_json(&serde_json::json!({ "long_row": result }));
            0
        }
        Outcome::Finished(capability) => {
            let env = Env {
                limited_memory: crate::memory::limited(),
            };
            let given = limits(&capability, env);
            print_json(&serde_json::json!({
                "result": *capability,
                "limits": {
                    "keylock": format!("{:?}", given.keylock),
                    "max_decks": given.max_decks,
                    "live_stems_decks": given.live_stems_decks,
                    "stem_model": format!("{:?}", given.stem_model),
                    "reasons": given.reasons.iter().map(|r| format!("{r:?}")).collect::<Vec<_>>(),
                },
            }));
            0
        }
    }
}

fn print_json(report: &serde_json::Value) {
    println!(
        "{}",
        serde_json::to_string_pretty(report).unwrap_or_default()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn the_flags_are_read_and_an_unknown_one_is_refused() {
        let a = parse(&words("--offline --no-stems --plan --model /m/x.onnx")).unwrap();
        assert!(a.offline && a.no_stems && a.plan);
        assert_eq!(a.model, Some(PathBuf::from("/m/x.onnx")));
        assert!(parse(&words("--model")).is_err());
        assert!(parse(&words("--wat")).is_err());
        assert!(parse(&words("--one-thread")).is_err(), "the flag is gone");
        assert!(parse(&[]).unwrap().model.is_none());
    }

    #[test]
    fn the_plan_lists_the_scenarios_dearest_first_and_the_time_without_playing_anything() {
        let with = plan_lines(true, fades_separate::Quality::Long);
        assert_eq!(with.len(), 2 + 12 + 1, "both benches, the grid, the time");
        assert_eq!(with[0], "stem bench, Best model");
        assert_eq!(with[1], "stem bench, Fast model");
        assert_eq!(with[2], "4 decks, live stems, Fine keylock");
        assert!(with.last().unwrap().starts_with("about "));
        let without = plan_lines(false, fades_separate::Quality::Long);
        assert_eq!(without.len(), 4 + 1, "the plain scenarios only");
        assert!(without.iter().take(4).all(|l| l.contains("no stems")));
        assert!(
            without.iter().all(|l| !l.contains("bench")),
            "no stems, no bench"
        );
    }
}
