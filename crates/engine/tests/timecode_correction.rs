//! An input's correction that changes while its record plays
//! (`Command::TimecodeSettings`, as Auto does it): the deck keeps its place
//! and its speed, as if the correction had been there from the start.
//!
//! The opt-in run does the same on recordings of a record, every WAV of a
//! folder (read only, never committed):
//!
//!     FADES_TIMECODE_CLIPS=/path/to/folder \
//!         cargo test --release -p fades-engine --test timecode_correction -- --ignored --nocapture
//!
//! `FADES_TIMECODE_PAIR` picks the record's channels (default 0,1);
//! `FADES_TIMECODE_MEASURE_ONLY=1` only prints what each two seconds measure.

#[path = "../../timecode/tests/wav/mod.rs"]
mod wav;

use std::sync::Arc;

use fades_engine::timecode::{
    Correction, DeckTimecode, Detector, Estimator, Format, Generator, Mode, SPEED_33, SPEED_45,
    Signal, Table, TimecodeDeck, decoder_config,
};
use fades_engine::{Command, DeckCommand, Track, channel};

const BLOCK: usize = 256;

/// What the deck did in one block.
#[derive(Debug, Clone, Copy)]
struct Seen {
    position_s: f64,
    tempo: f64,
    jumps: u64,
    playing: bool,
    /// The record's code is read, and its speed.
    read: bool,
    pitch: f64,
}

/// A record on an input.
struct Input<'a> {
    stereo: &'a [[f32; 2]],
    rate: u32,
    table: &'a Arc<Table>,
    format: Format,
    rpm_45: bool,
}

/// `input` through a deck in `mode`: with `first` as its correction, and
/// `then` from frame `at` on.
fn run(input: &Input, mode: Mode, first: Correction, at: usize, then: Correction) -> Vec<Seen> {
    let (mut renderer, mut controller) = channel(input.rate);
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(BLOCK * 2 * 16);
    renderer.set_input(Some(fades_engine::input::InputFeed::new(consumer, 2, 4096)));
    let track = Track::from_stereo(input.rate, vec![0.1; 2 * 900 * input.rate as usize]);
    controller
        .send(Command::Deck(0, DeckCommand::Load(Arc::new(track))))
        .unwrap();
    let with = |correction| DeckTimecode {
        mode,
        correction,
        ..DeckTimecode::default()
    };
    let deck = TimecodeDeck::for_engine(
        Arc::clone(input.table),
        decoder_config(input.format, input.rate, input.rpm_45, false),
        (0, 1),
        with(first),
    );
    controller.send(Command::Timecode(0, Some(deck))).unwrap();
    let mut out = [0.0f32; 2 * BLOCK];
    let mut switched = false;
    let mut seen = Vec::new();
    for (i, block) in input.stereo.as_chunks::<BLOCK>().0.iter().enumerate() {
        if !switched && i * BLOCK >= at {
            switched = true;
            controller
                .send(Command::TimecodeSettings(0, with(then)))
                .unwrap();
        }
        for v in block.iter().flatten() {
            producer.push(*v).expect("the input ring has room");
        }
        renderer.render(&mut out, 2, None);
        controller.collect_garbage();
        let state = controller.state();
        let deck = &state.decks[0];
        let tc = state.timecode[0].expect("the timecode deck runs");
        seen.push(Seen {
            read: tc.signal == Signal::Ok,
            pitch: tc.pitch,
            position_s: deck.position_s,
            tempo: deck.tempo,
            jumps: deck.jumps,
            playing: deck.playing,
        });
    }
    seen
}

/// `stereo` as an input that needs `correction` gives it.
fn needing(stereo: &[[f32; 2]], correction: Correction) -> Vec<[f32; 2]> {
    let undo = correction.matrix().inverse();
    stereo
        .iter()
        .map(|&[l, r]| {
            let (l, r) = undo.frame((l, r));
            [l, r]
        })
        .collect()
}

/// How far apart two runs are from block `from` on: position (s), tempo,
/// jumps more than the other, blocks playing in one only.
fn apart(a: &[Seen], b: &[Seen], from: usize) -> (f64, f64, i64, usize) {
    let pairs = || a[from..].iter().zip(&b[from..]);
    let most = |f: fn(&Seen) -> f64| {
        pairs()
            .map(|(x, y)| (f(x) - f(y)).abs())
            .fold(0.0, f64::max)
    };
    let jumps = |s: &[Seen]| (s[s.len() - 1].jumps - s[from - 1].jumps) as i64;
    (
        most(|s| s.position_s),
        most(|s| s.tempo),
        jumps(a) - jumps(b),
        pairs().filter(|(x, y)| x.playing != y.playing).count(),
    )
}

fn correction(balance_db: f32, phase_deg: f32) -> Correction {
    Correction {
        balance_db,
        phase_deg,
    }
}

/// What each two seconds of the record measure as, read and steady all
/// through or not: how repeatable the measure is.
fn measures(
    name: &str,
    stereo: &[[f32; 2]],
    rate: u32,
    (table, format, rpm_45): (&Arc<Table>, Format, bool),
) {
    let input = Input {
        stereo,
        rate,
        table,
        format,
        rpm_45,
    };
    let seen = run(
        &input,
        Mode::Absolute,
        Correction::NONE,
        usize::MAX,
        Correction::NONE,
    );
    let speed = if rpm_45 { SPEED_45 } else { SPEED_33 };
    let tone = f64::from(format.definition().resolution) * speed / f64::from(rate);
    let window = 2 * rate as usize / BLOCK;
    for (i, seen) in seen.chunks_exact(window).enumerate() {
        let mut estimator = Estimator::default();
        for (block, s) in stereo[i * window * BLOCK..]
            .as_chunks::<BLOCK>()
            .0
            .iter()
            .zip(seen)
        {
            estimator.feed(block.as_flattened(), tone * s.pitch.abs());
        }
        let mean = seen.iter().map(|s| s.pitch).sum::<f64>() / window as f64;
        let spread = seen
            .iter()
            .map(|s| (s.pitch - mean).abs())
            .fold(0.0, f64::max);
        let steady = seen.iter().all(|s| s.read) && mean.abs() > 0.5 && spread < 0.05;
        let found = estimator.estimate().and_then(|e| e.correction());
        let (balance, phase) = found.map_or((f32::NAN, f32::NAN), |c| (c.balance_db, c.phase_deg));
        println!(
            "measure {name} {}s steady {steady} balance {balance:+.2} phase {phase:+.2} speed {mean:.3} spread {spread:.4}",
            2 * i
        );
    }
}

#[test]
#[ignore = "needs recordings: FADES_TIMECODE_CLIPS=/path/to/folder"]
fn recordings_play_on_through_a_new_correction() {
    let Ok(folder) = std::env::var("FADES_TIMECODE_CLIPS") else {
        eprintln!("FADES_TIMECODE_CLIPS is not set");
        return;
    };
    let tables: Vec<Arc<Table>> = Format::ALL
        .into_iter()
        .map(|f| Arc::new(Table::build(f)))
        .collect();
    let mut paths: Vec<_> = std::fs::read_dir(folder)
        .expect("read the folder")
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "wav"))
        .collect();
    paths.sort();
    let pair = wav::channels_from_env("FADES_TIMECODE_PAIR");
    println!(
        "clip | mode | case | position apart ms | tempo apart | extra jumps | blocks playing differs"
    );
    for path in paths {
        let bytes = std::fs::read(&path).expect("read the clip");
        let file = wav::read_wav(&bytes, &pair);
        let clean: Vec<[f32; 2]> = file.channels[0]
            .iter()
            .zip(&file.channels[1])
            .map(|(l, r)| [*l, *r])
            .collect();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let mut detector = Detector::with_tables(&tables, file.rate, false);
        let Some(found) = clean
            .chunks(735)
            .find_map(|c| detector.feed(c.as_flattened()))
        else {
            println!("{name} | not recognised");
            continue;
        };
        let k = Format::ALL.iter().position(|f| *f == found.format).unwrap();
        measures(
            &name,
            &clean,
            file.rate,
            (&tables[k], found.format, found.rpm_45),
        );
        if std::env::var_os("FADES_TIMECODE_MEASURE_ONLY").is_some() {
            continue;
        }
        let cases = [
            ("2 deg found", Correction::NONE, correction(0.0, 1.9)),
            ("3 dB 20 deg", correction(3.0, 20.0), Correction::NONE),
            ("6 dB 45 deg", correction(6.0, 45.0), Correction::NONE),
        ];
        for mode in [Mode::Absolute, Mode::Relative] {
            for (case, needed, first) in cases {
                // The clip made to need `needed`; the first case starts
                // without and gets a small one.
                let stereo = needing(&clean, needed);
                let input = Input {
                    stereo: &stereo,
                    rate: file.rate,
                    table: &tables[k],
                    format: found.format,
                    rpm_45: found.rpm_45,
                };
                let (from, to) = if needed.is_none() {
                    (needed, first)
                } else {
                    (first, needed)
                };
                for at_s in [3.0, 6.0] {
                    let at = (at_s * f64::from(file.rate)) as usize;
                    if at + 2 * BLOCK > stereo.len() {
                        continue;
                    }
                    let kept = run(&input, mode, from, usize::MAX, from);
                    let right = run(&input, mode, to, usize::MAX, to);
                    let switched = run(&input, mode, from, at, to);
                    let b = at.div_ceil(BLOCK);
                    let step = |runs: &[Seen]| {
                        let moved = |i: usize| runs[i].position_s - runs[i - 1].position_s;
                        (b..(b + 60).min(runs.len()))
                            .map(|i| (moved(i) - moved(b - 1)).abs())
                            .fold(0.0, f64::max)
                    };
                    let (ms, tempo, jumps, differs) = apart(&switched, &right, b);
                    println!(
                        "{name} | {mode:?} | {case} at {at_s} | {:.2} | {tempo:.4} | {jumps:+} | {differs} | step {:.2} ms, kept {:.2} ms",
                        ms * 1e3,
                        step(&switched) * 1e3,
                        step(&kept) * 1e3,
                    );
                }
            }
        }
    }
}

/// Ten seconds of a record at normal speed, from cycle 20,000.
fn synthetic(rate: u32) -> Vec<[f32; 2]> {
    let def = Format::TraktorA.definition();
    let generator = Generator::new(Format::TraktorA, 0, def.length - 1);
    let step = f64::from(def.resolution) / f64::from(rate);
    (0..10 * rate)
        .map(|i| {
            let (l, r) = generator.frame(20_000.0 + f64::from(i) * step);
            [l, r]
        })
        .collect()
}

#[test]
fn a_new_correction_moves_neither_the_place_nor_the_speed() {
    let rate = 44_100;
    let table = Arc::new(Table::build(Format::TraktorA));
    let clean = synthetic(rate);
    for needed in [
        correction(0.5, 2.0),
        correction(3.0, 20.0),
        correction(-3.0, -20.0),
    ] {
        let stereo = needing(&clean, needed);
        let input = Input {
            stereo: &stereo,
            rate,
            table: &table,
            format: Format::TraktorA,
            rpm_45: false,
        };
        for mode in [Mode::Absolute, Mode::Relative] {
            let at = 5 * rate as usize;
            let seen = run(&input, mode, Correction::NONE, at, needed);
            let b = at.div_ceil(BLOCK);
            let block_s = BLOCK as f64 / f64::from(rate);
            let moved: Vec<f64> = (b - 1..seen.len())
                .map(|i| seen[i].position_s - seen[i - 1].position_s)
                .collect();
            let worst = moved
                .iter()
                .map(|m| (m - block_s).abs())
                .fold(0.0, f64::max);
            println!("{needed:?} {mode:?}: worst step {:.3} ms", worst * 1e3);
            assert!(seen[b - 1].playing, "{needed:?} {mode:?}: plays before");
            assert!(seen[b..].iter().all(|s| s.playing), "{needed:?} {mode:?}");
            assert_eq!(
                seen[seen.len() - 1].jumps,
                seen[b - 1].jumps,
                "{needed:?} {mode:?}"
            );
            assert!(worst < 0.001, "{needed:?} {mode:?}: {worst} s");
        }
    }
}
