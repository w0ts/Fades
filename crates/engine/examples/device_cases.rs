//! The device test's eight audio cases (`crates/app/src/device_test/mod.rs`,
//! `audio.rs`) rendered offline on this machine, and a build-up of what one
//! block costs.
//!
//! `cargo run --release -p fades-engine --example device_cases -- cases
//! [workers=N] [reps=R] [paced]`: the eight cases in the test's order (2
//! decks, 2 + stems, 4, 4 + stems; Light then Fine), settle and window as the
//! test counts them (3 s for two decks, 4 s for four, 256 frames), repeated
//! `reps` times on a fresh engine; prints the test's own number (p99 load as
//! the top of a 2.5 % slice), the exact p99, the mean and the worst block.
//!
//! `... -- steps [workers=N] [seconds=S] [fine]`: the same two decks with one
//! more part switched on each row (nothing loaded, tracks read, tempo,
//! EQ and filter, keylock, effects), mean and p99 per block.

use std::sync::Arc;
use std::time::{Duration, Instant};

use fades_engine::{
    Band, Command, Controller, DeckCommand, EffectKind, FxCommand, Grid, KeylockEngine,
    MixerCommand, Stems, SyncCommand, Track, channel_with_period, create_effect,
};

const RATE: u32 = 48_000;
const PERIOD: usize = 256;
const DECKS: usize = 4;
const SECONDS: u32 = 60;

struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

fn music_like(seconds: u32, seed: u64) -> Track {
    let mut noise = Noise(seed | 1);
    let step = (seed % 7) as f64 * 0.003;
    let frames = RATE as usize * seconds as usize;
    let mut samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / f64::from(RATE);
        let sweep = 1.0 + 0.5 * (t * 0.25).sin();
        let a = (t * std::f64::consts::TAU * (110.0 + step * 1e3) * sweep).sin();
        let b = (t * std::f64::consts::TAU * 440.0 * (1.0 + step)).sin();
        let n = f64::from(noise.next());
        samples.push(((0.25 * a + 0.15 * b + 0.05 * n) as f32).clamp(-1.0, 1.0));
        samples.push(((0.25 * a - 0.15 * b + 0.05 * n) as f32).clamp(-1.0, 1.0));
    }
    Track::from_stereo(RATE, samples)
}

struct Material {
    plain: Vec<Arc<Track>>,
    stems: Vec<Arc<Stems>>,
}

fn material(seconds: u32) -> Material {
    Material {
        plain: (0..DECKS)
            .map(|d| Arc::new(music_like(seconds, 1 + 31 * d as u64)))
            .collect(),
        stems: (0..DECKS)
            .map(|d| {
                Arc::new(Stems(std::array::from_fn(|k| {
                    music_like(seconds, 1 + 31 * d as u64 + 7 * k as u64)
                })))
            })
            .collect(),
    }
}

fn send(c: &mut Controller, command: Command) {
    c.send(command).expect("command queue");
}

fn effects(c: &mut Controller) {
    let units = [
        [EffectKind::Delay, EffectKind::Reverb, EffectKind::Flanger],
        [EffectKind::Phaser, EffectKind::Gater, EffectKind::LoFi],
    ];
    for (unit, kinds) in units.into_iter().enumerate() {
        for (slot, kind) in kinds.into_iter().enumerate() {
            let effects = std::array::from_fn(|_| create_effect(kind, RATE));
            for command in [
                FxCommand::SetEffect {
                    unit,
                    slot,
                    effects,
                },
                FxCommand::SetAmount(unit, slot, 0.6),
                FxCommand::SetSlotOn(unit, slot, true),
            ] {
                send(c, Command::Fx(command));
            }
        }
        send(c, Command::Fx(FxCommand::SetOn(unit, true)));
        for channel in 0..DECKS {
            send(
                c,
                Command::Fx(FxCommand::Assign {
                    channel,
                    unit,
                    on: true,
                }),
            );
        }
    }
}

/// What a deck gets: the test's setup with parts that can be left out.
#[derive(Clone, Copy)]
struct Parts {
    tracks: bool,
    tempo: bool,
    eq: bool,
    keylock: Option<KeylockEngine>,
}

const ALL_LIGHT: Parts = Parts {
    tracks: true,
    tempo: true,
    eq: true,
    keylock: Some(KeylockEngine::Light),
};

fn load(c: &mut Controller, m: &Material, decks: usize, stems: bool, fine: bool, parts: Parts) {
    for deck in 0..decks {
        let load = if stems {
            DeckCommand::LoadStems(Arc::clone(&m.stems[deck]))
        } else {
            DeckCommand::Load(Arc::clone(&m.plain[deck]))
        };
        let mut commands = vec![Command::Deck(deck, load)];
        if parts.tempo {
            commands.push(Command::Deck(
                deck,
                DeckCommand::SetGrid(Some(Grid::new(124.0 + deck as f64, 0.0))),
            ));
            commands.push(Command::Sync(SyncCommand::SetSync(deck, deck > 0)));
        }
        commands.push(Command::Deck(
            deck,
            DeckCommand::SetKeylock(parts.keylock.is_some()),
        ));
        if parts.eq {
            commands.push(Command::Mixer(MixerCommand::Eq(deck, Band::Low, 0.3)));
            commands.push(Command::Mixer(MixerCommand::Filter(deck, -0.4)));
        }
        let engine = if fine {
            KeylockEngine::Fine
        } else {
            parts.keylock.unwrap_or(KeylockEngine::Light)
        };
        commands.extend(c.keylock_command(deck, engine));
        for command in commands {
            send(c, command);
        }
        send(c, Command::Deck(deck, DeckCommand::Play));
    }
}

struct Window {
    loads: Vec<f64>,
}

impl Window {
    fn mean(&self) -> f64 {
        self.loads.iter().sum::<f64>() / self.loads.len().max(1) as f64
    }
    fn percentile(&self, q: f64) -> f64 {
        let mut v = self.loads.clone();
        v.sort_by(f64::total_cmp);
        v[((v.len() as f64 * q).ceil() as usize).clamp(1, v.len()) - 1]
    }
    /// The test's number: the top of the 2.5 % slice the p99 falls in.
    fn test_p99(&self) -> f64 {
        let p = self.percentile(0.99) * 1000.0;
        ((p / 25.0).floor() + 1.0) * 25.0 / 10.0
    }
}

/// Renders for `time`, paced like a device or flat out, returning each
/// block's load (share of its period).
fn run(r: &mut fades_engine::Renderer, c: &mut Controller, time: Duration, paced: bool) -> Window {
    let period = PERIOD as f64 / f64::from(RATE);
    let blocks = (time.as_secs_f64() / period) as usize;
    let mut out = vec![0.0f32; PERIOD * 2];
    let mut loads = Vec::with_capacity(blocks);
    let started = Instant::now();
    for b in 0..blocks {
        let t = Instant::now();
        r.render(&mut out, 2, None);
        loads.push(t.elapsed().as_secs_f64() / period);
        c.collect_garbage();
        if paced {
            let next = started + Duration::from_secs_f64((b + 1) as f64 * period);
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
    }
    Window { loads }
}

fn engine_of(fine: bool) -> KeylockEngine {
    if fine {
        KeylockEngine::Fine
    } else {
        KeylockEngine::Light
    }
}

/// The number in a `name=number` argument.
fn option(args: &[String], name: &str) -> Option<usize> {
    args.iter().find_map(|a| {
        a.strip_prefix(name)?
            .strip_prefix('=')?
            .parse::<usize>()
            .ok()
    })
}

fn cases(args: &[String], m: &Material) {
    let opt = |name: &str| option(args, name);
    let workers = opt("workers").unwrap_or(1);
    let reps = opt("reps").unwrap_or(3);
    let paced = args.iter().any(|a| a == "paced");
    let spec = [
        (2, false, false, 3),
        (2, false, true, 3),
        (2, true, false, 3),
        (2, true, true, 3),
        (4, false, false, 4),
        (4, false, true, 4),
        (4, true, false, 4),
        (4, true, true, 4),
    ];
    let skip = |fine: bool| {
        (fine && args.iter().any(|a| a == "light")) || (!fine && args.iter().any(|a| a == "fine"))
    };
    let mut table: Vec<Vec<(f64, f64, f64, f64)>> = vec![Vec::new(); spec.len()];
    for _ in 0..reps {
        let (mut r, mut c) = channel_with_period(RATE, workers, PERIOD as u32);
        effects(&mut c);
        for (i, &(decks, stems, fine, secs)) in spec.iter().enumerate() {
            if skip(fine) {
                table[i].push((0.0, 0.0, 0.0, 0.0));
                continue;
            }
            load(&mut c, m, decks, stems, fine, ALL_LIGHT);
            let settle = if i == 0 { 1000 } else { 500 };
            run(&mut r, &mut c, Duration::from_millis(settle), paced);
            let w = run(&mut r, &mut c, Duration::from_secs(secs), paced);
            if let Some(dir) = std::env::var_os("DUMP_DIR") {
                let text: Vec<String> = w.loads.iter().map(|l| format!("{l:.5}")).collect();
                drop(std::fs::write(
                    std::path::Path::new(&dir).join(format!("case{i}.txt")),
                    text.join("\n"),
                ));
            }
            if w.percentile(1.0) > 0.6 {
                let at: Vec<String> = w
                    .loads
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| **l > 0.6)
                    .map(|(b, l)| format!("#{b}:{:.0}%", l * 100.0))
                    .collect();
                println!("  case {i}: blocks over 60 %: {}", at.join(" "));
            }
            table[i].push((
                w.test_p99(),
                w.percentile(0.99) * 100.0,
                w.mean() * 100.0,
                w.percentile(1.0) * 100.0,
            ));
        }
    }
    println!(
        "workers={workers} reps={reps} paced={paced}; per case: test p99 % (min..max over reps) | exact p99 | mean | worst"
    );
    for (i, &(decks, stems, fine, _)) in spec.iter().enumerate() {
        let t = &table[i];
        let med = |f: fn(&(f64, f64, f64, f64)) -> f64| {
            let mut v: Vec<f64> = t.iter().map(f).collect();
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let lo = t.iter().map(|x| x.0).fold(f64::MAX, f64::min);
        let hi = t.iter().map(|x| x.0).fold(0.0, f64::max);
        println!(
            "{decks} decks{} {:5}: test p99 {:5.1} ({lo:.1}..{hi:.1}) | p99 {:5.1} | mean {:5.1} | worst {:5.1}",
            if stems { " + stems" } else { "" },
            if fine { "Fine" } else { "Light" },
            med(|x| x.0),
            med(|x| x.1),
            med(|x| x.2),
            med(|x| x.3),
        );
    }
}

fn steps(args: &[String], m: &Material) {
    let opt = |name: &str| option(args, name);
    let workers = opt("workers").unwrap_or(0);
    let seconds = opt("seconds").unwrap_or(10) as u64;
    let fine = args.iter().any(|a| a == "fine");
    let engine = engine_of(fine);
    let off = Parts {
        tracks: false,
        tempo: false,
        eq: false,
        keylock: None,
    };
    let rows: [(&str, Parts, bool); 7] = [
        ("empty engine, nothing loaded", off, false),
        (
            "2 decks read, no tempo, no EQ, no keylock, no fx",
            Parts {
                tracks: true,
                ..off
            },
            false,
        ),
        (
            "+ grid/sync (tempo != 1: direct resampler)",
            Parts {
                tracks: true,
                tempo: true,
                ..off
            },
            false,
        ),
        (
            "+ EQ low and filter",
            Parts {
                tracks: true,
                tempo: true,
                eq: true,
                keylock: None,
            },
            false,
        ),
        (
            "+ keylock",
            Parts {
                tracks: true,
                tempo: true,
                eq: true,
                keylock: Some(engine),
            },
            false,
        ),
        (
            "+ 6 effects on 2 units (the device test)",
            Parts {
                tracks: true,
                tempo: true,
                eq: true,
                keylock: Some(engine),
            },
            true,
        ),
        (
            "same without keylock, with fx",
            Parts {
                tracks: true,
                tempo: true,
                eq: true,
                keylock: None,
            },
            true,
        ),
    ];
    println!(
        "workers={workers}, {} keylock, 2 plain decks, {seconds} s per row, flat out",
        if fine { "Fine" } else { "Light" }
    );
    for (i, (name, parts, fx)) in rows.into_iter().enumerate() {
        if opt("row").is_some_and(|only| only != i) {
            continue;
        }
        let (mut r, mut c) = channel_with_period(RATE, workers, PERIOD as u32);
        if fx {
            effects(&mut c);
        }
        if parts.tracks {
            load(&mut c, m, 2, false, fine, parts);
        }
        run(&mut r, &mut c, Duration::from_millis(1000), false);
        let w = run(&mut r, &mut c, Duration::from_secs(seconds), false);
        println!(
            "{name:55} mean {:5.2} % p50 {:5.2} p99 {:5.2} worst {:5.2}  ({:.1} us/block)",
            w.mean() * 100.0,
            w.percentile(0.5) * 100.0,
            w.percentile(0.99) * 100.0,
            w.percentile(1.0) * 100.0,
            w.mean() * 5333.3,
        );
    }
}

/// 4 stem decks: Light, then Fine, then Light again (with or without a
/// reload), to see what the engine switch does to the Light spikes.
fn switch(args: &[String], m: &Material) {
    let reload = args.iter().any(|a| a == "reload");
    let (mut r, mut c) = channel_with_period(RATE, 1, PERIOD as u32);
    effects(&mut c);
    let report = |name: &str, r: &mut fades_engine::Renderer, c: &mut Controller| {
        run(r, c, Duration::from_millis(1000), false);
        let w = run(r, c, Duration::from_secs(4), false);
        if let Some(dir) = std::env::var_os("DUMP_DIR") {
            let text: Vec<String> = w.loads.iter().map(|l| format!("{l:.5}")).collect();
            drop(std::fs::write(
                std::path::Path::new(&dir).join(format!("{}.txt", name.replace(' ', "_"))),
                text.join("\n"),
            ));
        }
        println!(
            "{name:28} mean {:5.1} p50 {:5.1} p90 {:5.1} p99 {:5.1} worst {:5.1}",
            w.mean() * 100.0,
            w.percentile(0.5) * 100.0,
            w.percentile(0.9) * 100.0,
            w.percentile(0.99) * 100.0,
            w.percentile(1.0) * 100.0
        );
    };
    for (name, fine) in [
        ("Light", false),
        ("Fine", true),
        ("Light after Fine", false),
        ("Fine again", true),
        ("Light after Fine again", false),
    ] {
        if name == "Light" || reload {
            load(&mut c, m, 4, true, fine, ALL_LIGHT);
        } else {
            for deck in 0..4 {
                if let Some(command) = c.keylock_command(deck, engine_of(fine)) {
                    send(&mut c, command);
                }
            }
        }
        report(name, &mut r, &mut c);
    }
}

/// What a deck of the `live` rows plays.
#[derive(Clone, Copy, Debug)]
enum Kind {
    /// The plain mix.
    Plain,
    /// Stem files.
    Stems,
    /// The mix with stems being separated, every block already there.
    GrowingReady,
    /// The mix with stems being separated, no block there yet.
    GrowingEmpty,
    /// As in the app: the separation starts while the deck plays with its
    /// keylock on, and every block arrives a second later.
    GrowingLate,
    /// The mix with only its first block of stems: each deck plays across
    /// the edge where the stems run out.
    GrowingEdge,
}

/// Growing stems on `mix` whose blocks are all published from `stems`.
fn ready_growing(mix: &Arc<Track>, stems: &Stems) -> Arc<fades_engine::GrowingStems> {
    let growing = Arc::new(fades_engine::GrowingStems::new(Arc::clone(mix)));
    publish_all(&growing, stems);
    growing
}

/// Publishes every block of `growing` from `stems`.
fn publish_all(growing: &fades_engine::GrowingStems, stems: &Stems) {
    for b in 0..growing.blocks() {
        let frames = growing.block_frames(b);
        let block = fades_engine::StemBlock::new(std::array::from_fn(|k| {
            stems.0[k].samples()[2 * frames.start..2 * frames.end]
                .to_vec()
                .into_boxed_slice()
        }));
        assert!(growing.publish(b, Arc::new(block)));
    }
}

/// `live [decks=N] [workers=N] [seconds=S] [nokeylock] [edges]`: what a deck
/// whose stems are separated live costs the audio against stem files and the
/// plain mix (no effects; mean and p99 per block, in us and % of the period).
/// `edges`: only the moments the stems come and go (measured from the
/// moment the stems arrive, and across the edge where they run out).
fn live(args: &[String], m: &Material) {
    let opt = |name: &str| option(args, name);
    let decks = opt("decks").unwrap_or(1).min(DECKS);
    let workers = opt("workers").unwrap_or(0);
    let seconds = opt("seconds").unwrap_or(6) as u64;
    let parts = ALL_LIGHT;
    println!("live: {decks} deck(s), workers={workers}, {seconds} s per row");
    let keylock = !args.iter().any(|a| a == "nokeylock");
    let edges = args.iter().any(|a| a == "edges");
    let kinds: &[Kind] = if edges {
        &[Kind::GrowingLate, Kind::GrowingEdge]
    } else {
        &[
            Kind::Plain,
            Kind::Stems,
            Kind::GrowingEmpty,
            Kind::GrowingReady,
            Kind::GrowingLate,
        ]
    };
    for fine in [false, true] {
        if !keylock && fine {
            continue;
        }
        for &kind in kinds {
            let (mut r, mut c) = channel_with_period(RATE, workers, PERIOD as u32);
            let mut late = Vec::new();
            for deck in 0..decks {
                let mix = Arc::clone(&m.plain[deck]);
                let mut commands = load_commands(m, deck, kind, &mix);
                commands.push(Command::Deck(
                    deck,
                    DeckCommand::SetGrid(Some(Grid::new(124.0 + deck as f64, 0.0))),
                ));
                commands.push(Command::Sync(SyncCommand::SetSync(deck, deck > 0)));
                commands.push(Command::Deck(deck, DeckCommand::SetKeylock(keylock)));
                if parts.eq {
                    commands.push(Command::Mixer(MixerCommand::Eq(deck, Band::Low, 0.3)));
                    commands.push(Command::Mixer(MixerCommand::Filter(deck, -0.4)));
                }
                commands.extend(c.keylock_command(deck, engine_of(fine)));
                commands.push(Command::Deck(deck, DeckCommand::Play));
                for command in commands {
                    send(&mut c, command);
                }
                if matches!(kind, Kind::GrowingLate) {
                    late.push((deck, Arc::new(fades_engine::GrowingStems::new(mix))));
                }
            }
            if !late.is_empty() {
                run(&mut r, &mut c, Duration::from_millis(500), false);
                for (deck, growing) in &late {
                    send(
                        &mut c,
                        Command::Deck(*deck, DeckCommand::Grow(Arc::clone(growing))),
                    );
                }
                run(&mut r, &mut c, Duration::from_millis(1000), false);
                for (deck, growing) in &late {
                    publish_all(growing, &m.stems[*deck]);
                }
            }
            let settle = match kind {
                _ if !edges => 1000,
                Kind::GrowingEdge => 300,
                _ => 0,
            };
            run(&mut r, &mut c, Duration::from_millis(settle), false);
            let w = run(&mut r, &mut c, Duration::from_secs(seconds), false);
            print_row(fine, kind, &w);
        }
    }
}

/// What loads deck `deck` for a `live` row of `kind`.
fn load_commands(m: &Material, deck: usize, kind: Kind, mix: &Arc<Track>) -> Vec<Command> {
    let load = match kind {
        Kind::Stems => DeckCommand::LoadStems(Arc::clone(&m.stems[deck])),
        _ => DeckCommand::Load(Arc::clone(mix)),
    };
    let mut commands = vec![Command::Deck(deck, load)];
    let empty = || Arc::new(fades_engine::GrowingStems::new(Arc::clone(mix)));
    match kind {
        Kind::GrowingReady => commands.push(Command::Deck(
            deck,
            DeckCommand::Grow(ready_growing(mix, &m.stems[deck])),
        )),
        Kind::GrowingEmpty => commands.push(Command::Deck(deck, DeckCommand::Grow(empty()))),
        Kind::GrowingEdge => {
            let growing = empty();
            let frames = growing.block_frames(0);
            let block = fades_engine::StemBlock::new(std::array::from_fn(|k| {
                m.stems[deck].0[k].samples()[2 * frames.start..2 * frames.end]
                    .to_vec()
                    .into_boxed_slice()
            }));
            assert!(growing.publish(0, Arc::new(block)));
            commands.push(Command::Deck(deck, DeckCommand::Grow(growing)));
            let edge = frames.end as f64 / f64::from(RATE);
            commands.push(Command::Deck(
                deck,
                DeckCommand::Seek {
                    seconds: edge - 1.5 - 0.4 * deck as f64,
                },
            ));
        }
        Kind::Plain | Kind::Stems | Kind::GrowingLate => {}
    }
    commands
}

/// One `live` row: mean, p99 and worst per block, and how many blocks went
/// over half and over the whole period.
fn print_row(fine: bool, kind: Kind, w: &Window) {
    let over = |f: f64| w.loads.iter().filter(|&&l| l > f).count();
    println!(
        "{:5} {:13}: mean {:6.0} us ({:4.1} %) p99 {:6.0} us ({:4.1} %) worst {:5.1} %, blocks over 50 % {} over 100 % {}",
        if fine { "Fine" } else { "Light" },
        format!("{kind:?}"),
        w.mean() * 5333.3,
        w.mean() * 100.0,
        w.percentile(0.99) * 5333.3,
        w.percentile(0.99) * 100.0,
        w.percentile(1.0) * 100.0,
        over(0.5),
        over(1.0),
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let m = material(SECONDS);
    match args.first().map(String::as_str) {
        Some("live") => live(&args, &m),
        Some("switch") => switch(&args, &m),
        Some("steps") => steps(&args, &m),
        _ => cases(&args, &m),
    }
}
