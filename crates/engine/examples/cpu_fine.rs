//! Processor load of stem decks on Fine keylock (synced at 130, 133, 136
//! and 139 BPM, six effects on), rendered offline.
//!
//! `cargo run --release -p fades-engine --example cpu_fine -- [block]
//! [seconds] [decks=4] [workers=N] [light] [jumps] [together] [loads] [realtime]
//! [verbose] [trace]`: `workers` sets the channel worker threads (default:
//! as the engine starts them), `light` uses the Light keylock, `jumps`
//! seeks a deck every second (`together`: two decks in the same block),
//! `loads` loads a new track (stems) on a deck
//! every second, `realtime` renders at real-time priority and at the pace
//! of an audio device's thread (the run then lasts as long as the audio),
//! `trace` prints the blocks around the third jump or load.
//!
//! The dropout check before a gig: `-- 192 30 realtime jumps loads`; the
//! worst block after a jump or a load should stay well under its budget.

use std::sync::Arc;
use std::time::Instant;

use fades_engine::{
    Band, Command, Controller, DeckCommand, EffectKind, FxCommand, Grid, KeylockEngine,
    MixerCommand, Stems, SyncCommand, Track, channel, channel_with_period, create_effect,
};

/// Blocks after a jump or a load that count as its cost.
const AFTER_EVENT: usize = 8;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let block: usize = args.first().and_then(|a| a.parse().ok()).unwrap_or(192);
    let seconds: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(30);
    let option = |name: &str| {
        args.iter().find_map(|a| {
            a.strip_prefix(name)?
                .strip_prefix('=')?
                .parse::<usize>()
                .ok()
        })
    };
    let flag = |name: &str| args.iter().any(|a| a == name);
    let decks = option("decks").unwrap_or(4).min(4);
    let engine = if flag("light") {
        KeylockEngine::Light
    } else {
        KeylockEngine::Fine
    };
    let rate = 48_000u32;
    let (mut renderer, mut controller) = match option("workers") {
        Some(workers) => channel_with_period(rate, workers, block as u32),
        None => channel(rate),
    };
    let _real_time = flag("realtime").then(|| {
        audio_thread_priority::promote_current_thread_to_real_time(block as u32, rate)
            .expect("real-time priority")
    });
    let stems = test_stems(rate);
    for deck in 0..decks {
        for command in deck_commands(deck, Arc::clone(&stems)) {
            controller.send(command).unwrap();
        }
        for command in [
            Command::Mixer(MixerCommand::Eq(deck, Band::Low, 0.3)),
            Command::Mixer(MixerCommand::Filter(deck, -0.4)),
        ] {
            controller.send(command).unwrap();
        }
    }
    set_keylock(&mut controller, decks, engine);
    add_effects(&mut controller, rate);
    let mut out = vec![0.0f32; 4 * block];
    let blocks = rate as usize * seconds / block;
    let budget = block as f64 / f64::from(rate);
    let started = Instant::now();
    let mut times = Vec::with_capacity(blocks);
    let mut events = Vec::new();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let every = rate as usize / block;
    for b in 0..blocks {
        let second = b / every;
        if flag("jumps") && b % every == every / 2 {
            let jumping = if flag("together") { 2.min(decks) } else { 1 };
            for k in 0..jumping {
                let deck = (second + k) % decks;
                let seconds = 5.0 + (second + k) as f64 * 0.37;
                controller
                    .send(Command::Deck(deck, DeckCommand::Seek { seconds }))
                    .unwrap();
            }
            events.push(b);
        }
        if flag("loads") && b % every == every / 4 && second > 0 {
            let deck = (second + decks / 2) % decks;
            for command in deck_commands(deck, Arc::clone(&stems)) {
                controller.send(command).unwrap();
            }
            events.push(b);
        }
        let t = Instant::now();
        renderer.render(&mut out, 4, Some((2, 3)));
        times.push(t.elapsed().as_secs_f64() / budget);
        controller.collect_garbage();
        if flag("realtime") {
            // Paced like a device: a real-time thread busy all the time
            // would be taken off real-time priority.
            let next = started + std::time::Duration::from_secs_f64((b + 1) as f64 * budget);
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        for x in &out {
            hash = (hash ^ u64::from(x.to_bits())).wrapping_mul(0x0100_0000_01b3);
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    let state = controller.state();
    let engines: Vec<_> = state.decks.iter().map(|d| d.keylock_engine).collect();
    println!("engines {engines:?}, output hash {hash:016x}");
    report(&Run {
        block,
        decks,
        seconds,
        elapsed,
        budget,
        times: &times,
        events: &events,
        trace: flag("trace"),
        verbose: flag("verbose"),
    });
}

/// What a run measured.
struct Run<'a> {
    block: usize,
    decks: usize,
    seconds: usize,
    elapsed: f64,
    budget: f64,
    /// Each block's time, as a share of its budget.
    times: &'a [f64],
    /// Blocks where a jump or a load was sent.
    events: &'a [usize],
    trace: bool,
    verbose: bool,
}

fn report(run: &Run<'_>) {
    let &Run {
        block,
        decks,
        seconds,
        elapsed,
        budget,
        times,
        events,
        ..
    } = run;
    let blocks = times.len();
    // The first block also takes in the set-up commands.
    let played = &times[1..];
    let over: Vec<usize> = (1..blocks).filter(|&b| times[b] > 1.0).collect();
    let worst = played.iter().copied().fold(0.0, f64::max);
    println!(
        "block {block}, {decks} decks: {seconds} s of audio ({elapsed:.2} s): average load {:.1} %; set-up block {:.1} %; after it worst block {:.1} % of its {:.2} ms budget, {} of {} blocks over budget",
        100.0 * times.iter().sum::<f64>() / blocks as f64,
        100.0 * times[0],
        100.0 * worst,
        budget * 1e3,
        over.len(),
        blocks - 1
    );
    let mut sorted = played.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = |q: f64| 100.0 * sorted[((sorted.len() - 1) as f64 * q) as usize];
    println!(
        "block load percentiles: 50 % {:.1}, 99 % {:.1}, 99.9 % {:.1}, 99.99 % {:.1}",
        at(0.5),
        at(0.99),
        at(0.999),
        at(0.9999)
    );
    if !events.is_empty() {
        let window = |e: usize| e..(e + AFTER_EVENT).min(blocks);
        let worst_event = events
            .iter()
            .flat_map(|&e| window(e))
            .map(|b| times[b])
            .fold(0.0, f64::max);
        println!(
            "jumps and loads: {} events, worst block in the {AFTER_EVENT} blocks from one {:.1} %",
            events.len(),
            100.0 * worst_event
        );
        if run.trace
            && let Some(&e) = events.get(2)
        {
            let around: Vec<u32> = (e.saturating_sub(1)..(e + AFTER_EVENT).min(blocks))
                .map(|b| (100.0 * times[b]) as u32)
                .collect();
            println!("blocks from the one before event 3 (block {e}), %: {around:?}");
        }
    }
    if run.verbose {
        let firsts: Vec<(usize, u32)> = over
            .iter()
            .take(40)
            .map(|&b| (b, (100.0 * times[b]) as u32))
            .collect();
        println!("over budget (block, %): {firsts:?}");
    }
}

fn test_stems(rate: u32) -> Arc<Stems> {
    let samples: Vec<f32> = (0..rate * 60)
        .flat_map(|i| {
            [
                (i as f32 * 0.021).sin() * 0.3,
                (i as f32 * 0.017).sin() * 0.3,
            ]
        })
        .collect();
    let track = Track::from_stereo(rate, samples);
    Arc::new(Stems(std::array::from_fn(|_| track.clone())))
}

/// Loads `stems` on `deck`, synced and playing.
fn deck_commands(deck: usize, stems: Arc<Stems>) -> [Command; 5] {
    [
        Command::Deck(deck, DeckCommand::LoadStems(stems)),
        Command::Deck(
            deck,
            DeckCommand::SetGrid(Some(Grid::new(130.0 + 3.0 * deck as f64, 0.0))),
        ),
        Command::Deck(deck, DeckCommand::SetKeylock(true)),
        Command::Deck(deck, DeckCommand::Play),
        Command::Sync(SyncCommand::SetSync(deck, deck > 0)),
    ]
}

fn set_keylock(controller: &mut Controller, decks: usize, engine: KeylockEngine) {
    for deck in 0..decks {
        if let Some(command) = controller.keylock_command(deck, engine) {
            controller.send(command).unwrap();
        }
    }
}

fn add_effects(controller: &mut Controller, rate: u32) {
    for (unit, kinds) in [
        [EffectKind::Delay, EffectKind::Reverb, EffectKind::Flanger],
        [
            EffectKind::Phaser,
            EffectKind::Gater,
            EffectKind::BeatChopper,
        ],
    ]
    .into_iter()
    .enumerate()
    {
        for (slot, kind) in kinds.into_iter().enumerate() {
            let effects = std::array::from_fn(|_| create_effect(kind, rate));
            for command in [
                FxCommand::SetEffect {
                    unit,
                    slot,
                    effects,
                },
                FxCommand::SetAmount(unit, slot, 0.6),
                FxCommand::SetSlotOn(unit, slot, true),
            ] {
                controller.send(Command::Fx(command)).unwrap();
            }
        }
        controller
            .send(Command::Fx(FxCommand::SetOn(unit, true)))
            .unwrap();
        for deck in 0..4 {
            controller
                .send(Command::Fx(FxCommand::Assign {
                    channel: deck,
                    unit,
                    on: true,
                }))
                .unwrap();
        }
    }
}
