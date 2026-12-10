//! Dropouts when the audio restarts with decks playing, measured without a
//! device: threads that mimic a device's callback (a fixed period, absolute
//! deadlines, real-time priority) drive the engine's own render path while
//! the stream is stopped and started again, as `Engine::reopen` (same
//! renderer, new buffer size) and `Engine::start` (new renderer) do.
//!
//! `cargo run --release -p fades-engine --example restart -- [workers=N]`
//!
//! Every stream reports its first blocks apart from the rest: blocks that
//! finished after their deadline (`late`) and the worst block as a share of
//! its period. Compare the first blocks with the `steady` row of the same
//! run: the machine's own load moves every number, the ratio does not.
//! Nothing here opens an audio device.

use std::sync::Arc;
use std::time::{Duration, Instant};

use fades_engine::{
    Command, Controller, DeckCommand, Grid, KeylockEngine, Renderer, Stems, SyncCommand, Track,
    channel_with_period,
};

const RATE: u32 = 48_000;
/// Blocks counted as "the first ones" of a stream.
const FIRST: usize = 60;
/// Blocks of a stream in all.
const BLOCKS: usize = 400;

struct Run {
    late: usize,
    worst: f64,
}

fn main() {
    let workers = std::env::args()
        .find_map(|a| a.strip_prefix("workers=")?.parse::<usize>().ok())
        .unwrap_or(3);
    // `load=N`: N threads burn cores meanwhile, like other programs do.
    let burners: usize = std::env::args()
        .find_map(|a| a.strip_prefix("load=")?.parse().ok())
        .unwrap_or(0);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let burning: Vec<_> = (0..burners)
        .map(|_| {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut x = 1.0f64;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    x = (x * 1.000_001).sin() + 1.5;
                }
                x
            })
        })
        .collect();
    let (mut renderer, mut controller) = channel_with_period(RATE, workers, 256);
    play_four(&mut controller);
    let mut rows = Vec::new();
    // The stream plays; then the same renderer is reopened at other sizes.
    for block in [256, 256, 128, 512, 128, 256] {
        let name = if rows.is_empty() {
            "steady (start)".to_owned()
        } else {
            format!("reopen at {block}")
        };
        // `Engine::reopen` starts the workers again for the new period.
        if !rows.is_empty() {
            renderer.restart_workers(block as u32);
        }
        renderer = stream(
            renderer,
            &mut controller,
            block,
            &name,
            Duration::from_millis(100),
            &mut rows,
        );
    }
    // A new renderer (new workers) while the app sends the decks at once.
    for block in [256, 128] {
        let (fresh, mut fresh_control) = channel_with_period(RATE, workers, block as u32);
        play_four(&mut fresh_control);
        let _ = stream(
            fresh,
            &mut fresh_control,
            block,
            &format!("new engine at {block}"),
            // The device starts calling at once, as `Engine::start` does.
            Duration::ZERO,
            &mut rows,
        );
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for b in burning {
        let _ = b.join();
    }
    println!(
        "{:<18} {:>6}  {:>10} {:>10}  {:>10} {:>10}",
        "stream", "block", "first late", "first worst", "rest late", "rest worst"
    );
    for (name, block, first, rest) in rows {
        println!(
            "{name:<18} {block:>6}  {:>10} {:>9.0}%  {:>10} {:>9.0}%",
            first.late,
            100.0 * first.worst,
            rest.late,
            100.0 * rest.worst
        );
    }
}

/// One stream of `block`-frame callbacks on a thread of its own, starting
/// 100 ms after the last one stopped; gives the renderer back.
fn stream(
    mut renderer: Renderer,
    controller: &mut Controller,
    block: usize,
    name: &str,
    gap: Duration,
    rows: &mut Vec<(String, usize, Run, Run)>,
) -> Renderer {
    std::thread::sleep(gap);
    let thread = std::thread::spawn(move || {
        let _real_time =
            audio_thread_priority::promote_current_thread_to_real_time(block as u32, RATE)
                .inspect_err(|e| eprintln!("no real-time priority: {e}"));
        let period = Duration::from_secs_f64(block as f64 / f64::from(RATE));
        let mut out = vec![0.0f32; 2 * block];
        let mut times = Vec::with_capacity(BLOCKS);
        let start = Instant::now() + period;
        for b in 0..BLOCKS {
            let due = start + period * b as u32;
            // Wake like a device: sleep to the deadline, then run at once.
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            renderer.render(&mut out, 2, None);
            let done = Instant::now();
            // Late: more than a period after its start.
            times.push((done - due).as_secs_f64() / period.as_secs_f64());
        }
        (renderer, times)
    });
    // The app's side: collect what the renderer frees.
    while !thread.is_finished() {
        controller.collect_garbage();
        std::thread::sleep(Duration::from_millis(5));
    }
    let (renderer, times) = thread.join().expect("stream thread");
    let sum = |t: &[f64]| Run {
        late: t.iter().filter(|&&x| x > 1.0).count(),
        worst: t.iter().copied().fold(0.0, f64::max),
    };
    if std::env::args().any(|a| a == "trace") {
        let first: Vec<String> = times[..10]
            .iter()
            .map(|t| format!("{:.0}%", 100.0 * t))
            .collect();
        println!("{name}: {}", first.join(" "));
    }
    rows.push((
        name.to_owned(),
        block,
        sum(&times[..FIRST]),
        sum(&times[FIRST..]),
    ));
    renderer
}

fn track(freq: f32) -> Track {
    let step = freq * std::f32::consts::TAU / RATE as f32;
    let samples = (0..RATE as usize * 20)
        .flat_map(|i| {
            let x = (i as f32 * step).sin() * 0.3;
            [x, -x]
        })
        .collect();
    Track::from_stereo(RATE, samples)
}

/// Four stem decks playing, keylocked and synced.
fn play_four(controller: &mut Controller) {
    for deck in 0..4 {
        let stems = Arc::new(Stems(std::array::from_fn(|k| {
            track(110.0 * (deck + 1) as f32 * (k + 1) as f32)
        })));
        for command in [
            DeckCommand::LoadStems(stems),
            DeckCommand::SetGrid(Some(Grid::new(120.0 + 3.0 * deck as f64, 0.0))),
            DeckCommand::SetKeylock(true),
            DeckCommand::Play,
        ] {
            controller.send(Command::Deck(deck, command)).unwrap();
        }
        controller
            .send(Command::Sync(SyncCommand::SetSync(deck, deck > 0)))
            .unwrap();
        let engine = if deck % 2 == 0 {
            KeylockEngine::Fine
        } else {
            KeylockEngine::Light
        };
        if let Some(command) = controller.keylock_command(deck, engine) {
            controller.send(command).unwrap();
        }
    }
}
