//! Processor load of stem decks on Fine keylock (synced at 130, 133, 136
//! and 139 BPM, six effects on), rendered offline.
//!
//! `cargo run --release -p fades-engine --example cpu_fine -- [block]
//! [seconds] [decks=4] [workers=N] [light] [jumps] [together] [loads] [realtime]
//! [verbose] [trace] [scrub]`: `workers` sets the channel worker threads (default:
//! as the engine starts them), `light` uses the Light keylock, `jumps`
//! seeks a deck every second (`together`: two decks in the same block),
//! `loads` loads a new track (stems) on a deck
//! every second, `realtime` renders at real-time priority and at the pace
//! of an audio device's thread (the run then lasts as long as the audio),
//! `trace` prints the blocks around the third jump or load, `scrub` holds
//! deck A on its jog from the second second on and moves it back and forth
//! (up to twice its speed; `scrub=N`: up to N times), `growing` plays stems
//! still being separated (the mix and its stems' blocks) instead of stems,
//! `touch` lets go of the jog and touches it again every half second while
//! scrubbing (each counts as an event), `diagnose` records every callback
//! as the Diagnose switch does, with a reader copying them every 50 ms (the
//! recorder's own cost: compare with and without).
//!
//! The dropout check before a gig: `-- 192 30 realtime jumps loads`; the
//! worst block after a jump or a load should stay well under its budget.

use std::sync::Arc;
use std::time::Instant;

use fades_engine::{
    Band, Command, Controller, DeckCommand, EffectKind, FxCommand, Grid, GrowingStems,
    KeylockEngine, Material, MixerCommand, StemBlock, Stems, SyncCommand, Track, channel,
    channel_with_period, create_effect,
};

/// Blocks after a jump or a load that count as its cost.
const AFTER_EVENT: usize = 8;

/// Turns the Diagnose recording on, and copies the callbacks every 50 ms on
/// a thread of its own, as the app's spike watcher does.
fn read_callbacks(ring: Arc<fades_engine::callback_ring::CallbackRing>) {
    fades_engine::callback_ring::set_enabled(true);
    std::thread::spawn(move || {
        let (mut seen, mut records) = (0, Vec::new());
        loop {
            std::thread::sleep(std::time::Duration::from_millis(50));
            records.clear();
            seen = ring.read_after(seen, &mut records);
        }
    });
}

/// The running hash of the output (FNV-1a over the samples' bits).
fn fold(hash: u64, out: &[f32]) -> u64 {
    out.iter().fold(hash, |hash, x| {
        (hash ^ u64::from(x.to_bits())).wrapping_mul(0x0100_0000_01b3)
    })
}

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
    let stems = material(flag("growing"), rate);
    set_up(&mut controller, decks, &stems, engine, rate);
    if flag("diagnose") {
        read_callbacks(controller.callback_ring());
    }
    let mut out = vec![0.0f32; 4 * block];
    let blocks = rate as usize * seconds / block;
    let budget = block as f64 / f64::from(rate);
    let every = rate as usize / block;
    // `scrub` alone scrubs at up to twice the speed; `scrub=N` at up to N.
    let hand = option("scrub")
        .map(|n| n as f64)
        .or_else(|| flag("scrub").then_some(2.0))
        .map(|peak| Hand {
            every,
            budget,
            peak,
            lifts: flag("touch"),
        });
    let started = Instant::now();
    let mut times = Vec::with_capacity(blocks);
    // Deck A's scrubbing speed asked for in each block (0 when not held).
    let mut speeds = vec![0.0f64; blocks];
    let mut events = Vec::new();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in 0..blocks {
        let second = b / every;
        if flag("jumps") && b % every == every / 2 {
            let jumping = if flag("together") { 2.min(decks) } else { 1 };
            jump(&mut controller, second, jumping, decks);
            events.push(b);
        }
        if flag("loads") && b % every == every / 4 && second > 0 {
            let deck = (second + decks / 2) % decks;
            for command in deck_commands(deck, &stems) {
                controller.send(command).unwrap();
            }
            events.push(b);
        }
        if let Some(hand) = &hand {
            let (commands, speed, touched) = hand.at(b);
            speeds[b] = speed;
            if touched {
                events.push(b);
            }
            for command in commands {
                controller.send(Command::Deck(0, command)).unwrap();
            }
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
        hash = fold(hash, &out);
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
        speeds: &speeds,
        events: &events,
        trace: flag("trace"),
        verbose: flag("verbose"),
    });
}

/// A hand on deck A's jog from the second second on, moving it back and
/// forth up to `peak` times its speed each way. With `lifts` it lets go
/// for a tenth of a second every half second.
struct Hand {
    /// Blocks in a second.
    every: usize,
    /// A block's length, in seconds.
    budget: f64,
    peak: f64,
    lifts: bool,
}

impl Hand {
    /// The commands for deck A before block `b`, the speed asked for (0
    /// when not held), and whether the jog is touched or let go there.
    fn at(&self, b: usize) -> (Vec<DeckCommand>, f64, bool) {
        if b < self.every {
            return (Vec::new(), 0.0, false);
        }
        let half = self.every / 2;
        let (touch, lift) = if self.lifts {
            (b.is_multiple_of(half), b % half == half * 4 / 5)
        } else {
            (b == self.every, false)
        };
        if lift {
            return (vec![DeckCommand::ScratchEnd], 0.0, true);
        }
        let held = !self.lifts || b % half < half * 4 / 5;
        if !held {
            return (Vec::new(), 0.0, false);
        }
        let phase = b as f64 * self.budget * std::f64::consts::TAU * 1.5;
        let moved = phase.sin() * self.peak * self.budget;
        let mut commands = Vec::new();
        if touch {
            commands.push(DeckCommand::ScratchStart);
        }
        commands.push(DeckCommand::ScratchMove(moved));
        (commands, moved / self.budget, touch && self.lifts)
    }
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
    /// Deck A's scrubbing speed asked for in each block.
    speeds: &'a [f64],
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
    if run.speeds.iter().any(|&s| s != 0.0) {
        report_scrub(run);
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

/// Block times by deck A's scrubbing speed, and the speed at the slowest
/// blocks.
fn report_scrub(run: &Run<'_>) {
    let bounds = [0.0, 0.5, 1.0, 2.0, 4.0, 8.0, f64::INFINITY];
    for edge in bounds.windows(2) {
        let within = |b: &usize| {
            let speed = run.speeds[*b];
            speed != 0.0 && (edge[0]..edge[1]).contains(&speed.abs())
        };
        let held: Vec<f64> = (1..run.times.len())
            .filter(within)
            .map(|b| run.times[b])
            .collect();
        if held.is_empty() {
            continue;
        }
        println!(
            "scrub speed {}-{}x: {} blocks, average {:.1} %, worst {:.1} %",
            edge[0],
            edge[1],
            held.len(),
            100.0 * held.iter().sum::<f64>() / held.len() as f64,
            100.0 * held.iter().copied().fold(0.0, f64::max)
        );
    }
    let mut slowest: Vec<usize> = (1..run.times.len()).collect();
    slowest.sort_by(|&a, &b| run.times[b].total_cmp(&run.times[a]));
    let at: Vec<(usize, u32, f64)> = slowest
        .iter()
        .take(8)
        .map(|&b| {
            (
                b,
                (100.0 * run.times[b]) as u32,
                (run.speeds[b] * 100.0).round() / 100.0,
            )
        })
        .collect();
    println!("slowest blocks (block, %, speed): {at:?}");
    // Touches scrub at once; a block let go of asks for no speed.
    for (name, touch) in [("touch", true), ("let go", false)] {
        let starts: Vec<usize> = run
            .events
            .iter()
            .copied()
            .filter(|&e| (run.speeds[e] != 0.0) == touch)
            .collect();
        let medians: Vec<u32> = (0..6)
            .map(|k| {
                let mut at: Vec<f64> = starts
                    .iter()
                    .filter_map(|&e| run.times.get(e + k).copied())
                    .collect();
                at.sort_by(f64::total_cmp);
                at.get(at.len() / 2).map_or(0, |t| (100.0 * t) as u32)
            })
            .collect();
        if !starts.is_empty() {
            println!(
                "{name}: {} times, median % of the blocks from it: {medians:?}",
                starts.len()
            );
        }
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

/// The stems the decks play: ready, or (`growing`) still being separated.
fn material(growing: bool, rate: u32) -> Material {
    if growing {
        Material::Growing(growing_stems(rate))
    } else {
        Material::Stems(test_stems(rate))
    }
}

/// Stems still being separated, as on a deck where separation runs: the
/// mix and every block of its stems already there.
fn growing_stems(rate: u32) -> Arc<GrowingStems> {
    let stems = test_stems(rate);
    let growing = GrowingStems::new(Arc::new(stems.0[0].clone()));
    for b in 0..growing.blocks() {
        let frames = growing.block_frames(b);
        let block = StemBlock::new(std::array::from_fn(|s| {
            let samples = &stems.0[s].samples()[2 * frames.start..2 * frames.end];
            samples.to_vec().into_boxed_slice()
        }));
        assert!(growing.publish(b, Arc::new(block)));
    }
    Arc::new(growing)
}

/// Loads `material` on `deck`, synced and playing.
fn deck_commands(deck: usize, material: &Material) -> Vec<Command> {
    let load = match material {
        Material::Growing(growing) => vec![
            Command::Deck(deck, DeckCommand::Load(Arc::clone(growing.mix_arc()))),
            Command::Deck(deck, DeckCommand::Grow(Arc::clone(growing))),
        ],
        Material::Stems(stems) => vec![Command::Deck(
            deck,
            DeckCommand::LoadStems(Arc::clone(stems)),
        )],
        _ => unreachable!("the example loads stems"),
    };
    load.into_iter()
        .chain([
            Command::Deck(
                deck,
                DeckCommand::SetGrid(Some(Grid::new(130.0 + 3.0 * deck as f64, 0.0))),
            ),
            Command::Deck(deck, DeckCommand::SetKeylock(true)),
            Command::Deck(deck, DeckCommand::Play),
            Command::Sync(SyncCommand::SetSync(deck, deck > 0)),
        ])
        .collect()
}

/// Seeks `jumping` decks from the one `second` picks.
fn jump(controller: &mut Controller, second: usize, jumping: usize, decks: usize) {
    for k in 0..jumping {
        let deck = (second + k) % decks;
        let seconds = 5.0 + (second + k) as f64 * 0.37;
        controller
            .send(Command::Deck(deck, DeckCommand::Seek { seconds }))
            .unwrap();
    }
}

/// Loads `stems` on the first `decks` decks with their EQ and filter, the
/// keylock `engine` and the effects.
fn set_up(
    controller: &mut Controller,
    decks: usize,
    stems: &Material,
    engine: KeylockEngine,
    rate: u32,
) {
    for deck in 0..decks {
        for command in deck_commands(deck, stems) {
            controller.send(command).unwrap();
        }
        for command in [
            Command::Mixer(MixerCommand::Eq(deck, Band::Low, 0.3)),
            Command::Mixer(MixerCommand::Filter(deck, -0.4)),
        ] {
            controller.send(command).unwrap();
        }
    }
    set_keylock(controller, decks, engine);
    add_effects(controller, rate);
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
        [EffectKind::Phaser, EffectKind::Gater, EffectKind::LoFi],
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
