//! What each deck event costs the audio thread (`docs/audio/prewarm-plan.md`
//! in Fades-Plus, its table): an engine at 48 kHz / 256, deck A under test
//! at tempo 1.04 with keylock, deck B playing as the sync master. Each event
//! runs on a fresh engine after 160 settled blocks, `runs` times; printed is
//! the median extra over that run's steady block, in us: the event's first
//! block / the worst of it and the 24 after / their sum. Then the starting
//! work the stretchers did on the audio thread over those 25 blocks
//! (primes, resets, warms, seeks: `fades_stretch::work`), and a hash of
//! everything rendered (the same for every `workers` count).
//!
//! `cargo run --release -p fades-engine --example deck_events -- [workers=N]
//! [runs=N] [rows=1,2,4] [prepare=off|inline|thread]`: `workers=0` (the
//! default) renders every channel on the audio thread; `prepare` picks
//! where the keylock starts are prepared (default: a preparer thread, as the
//! app runs).

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fades_engine::{
    Command, Controller, CueKind, DeckCommand, Grid, HOTCUES, HotcuePoint, KeylockEngine, Renderer,
    StemCommand, StemControls, Stems, SyncCommand, Track, channel_with_workers,
};

const RATE: u32 = 48_000;
const PERIOD: usize = 256;
const SECONDS: usize = 40;
const SETTLE: usize = 160;
const AFTER: usize = 25;
const TEMPO: f64 = 1.04;
const CUE_S: f64 = 8.0;

struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

/// A tone with noise, different for every seed.
fn music_like(seed: u64) -> Track {
    let mut noise = Noise(seed | 1);
    let frames = RATE as usize * SECONDS;
    let mut samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / f64::from(RATE);
        let a = (t * std::f64::consts::TAU * (110.0 + seed as f64)).sin();
        let n = f64::from(noise.next());
        samples.push((0.3 * a + 0.05 * n) as f32);
        samples.push((0.3 * a - 0.05 * n) as f32);
    }
    Track::from_stereo(RATE, samples)
}

/// The material of one column, built once.
#[derive(Clone)]
enum Material {
    Track(Arc<Track>),
    Stems(Arc<Stems>),
}

impl Material {
    fn load(&self) -> DeckCommand {
        match self {
            Self::Track(t) => DeckCommand::Load(Arc::clone(t)),
            Self::Stems(s) => DeckCommand::LoadStems(Arc::clone(s)),
        }
    }
}

/// The table's rows: the event and what is set up before it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Event {
    Load,
    Play,
    SyncedPlay,
    Hotcue,
    BeatJump,
    Seek,
    ScratchTouch,
    ScratchLetGo,
    ReverseOff,
    KeylockOn,
    EngineSwitch,
    KeyAdjust,
    StemBack,
}

const EVENTS: [(usize, Event, &str); 13] = [
    (1, Event::Load, "load + grid + cue, stopped"),
    (2, Event::Play, "play, stopped and cued"),
    (3, Event::SyncedPlay, "play on a synced deck"),
    (4, Event::Hotcue, "hot cue jump, playing"),
    (5, Event::BeatJump, "beat jump, playing"),
    (6, Event::Seek, "seek, playing"),
    (9, Event::ScratchTouch, "scratch touch"),
    (10, Event::ScratchLetGo, "scratch let-go"),
    (11, Event::ReverseOff, "reverse off"),
    (12, Event::KeylockOn, "keylock on, playing"),
    (13, Event::EngineSwitch, "keylock engine switch, playing"),
    (14, Event::KeyAdjust, "key adjust, playing"),
    (15, Event::StemBack, "stem back from silence"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Prepare {
    Off,
    Inline,
    Thread,
}

struct Options {
    workers: usize,
    runs: usize,
    rows: Option<Vec<usize>>,
    prepare: Prepare,
}

fn send(c: &mut Controller, command: Command) {
    c.send(command).expect("room in the queue");
}

fn deck(c: &mut Controller, deck: usize, command: DeckCommand) {
    send(c, Command::Deck(deck, command));
}

/// The app's load sequence for deck `i`: the material, its grid, its cue
/// and a hot cue at 20 s.
fn load(c: &mut Controller, i: usize, material: &Material, tempo: f64, keylock: bool) {
    let mut hotcues = [None; HOTCUES];
    hotcues[0] = Some(HotcuePoint {
        start_s: 20.0,
        kind: CueKind::Cue,
        loop_s: None,
    });
    deck(c, i, material.load());
    deck(c, i, DeckCommand::SetGrid(Some(Grid::new(124.0, 0.0))));
    deck(c, i, DeckCommand::SetTempo(tempo));
    deck(c, i, DeckCommand::SetKeylock(keylock));
    deck(
        c,
        i,
        DeckCommand::RestoreCues {
            cue_s: Some(CUE_S),
            hotcues,
        },
    );
}

/// The engine `o` asks for.
fn engine(o: &Options) -> (Renderer, Controller) {
    let (mut renderer, controller) = channel_with_workers(RATE, o.workers);
    match o.prepare {
        Prepare::Off => {}
        Prepare::Inline => renderer.prepare_inline(),
        Prepare::Thread => renderer.prepare_off_thread().expect("a preparer thread"),
    }
    (renderer, controller)
}

/// The commands before block `b` of one run of `event` (deck A is 0, the
/// master B is 1).
fn script(
    c: &mut Controller,
    b: usize,
    event: Event,
    material: &Material,
    master: &Material,
    engine: KeylockEngine,
) {
    let a = 0;
    let at = SETTLE;
    let other = match engine {
        KeylockEngine::Light => KeylockEngine::Fine,
        KeylockEngine::Fine => KeylockEngine::Light,
    };
    if b == 0 {
        load(c, 1, master, 1.0, true);
        send(c, Command::Sync(SyncCommand::SetMaster(Some(1))));
        deck(c, 1, DeckCommand::Play);
        let first = if event == Event::EngineSwitch {
            other
        } else {
            engine
        };
        if let Some(command) = c.keylock_command(a, first) {
            send(c, command);
        }
        if event == Event::SyncedPlay {
            send(c, Command::Sync(SyncCommand::SetSync(a, true)));
        }
        if event != Event::Load {
            load(c, a, material, TEMPO, event != Event::KeylockOn);
        }
    }
    let playing = !matches!(event, Event::Load | Event::Play | Event::SyncedPlay);
    if b == 10 && playing {
        deck(c, a, DeckCommand::Play);
    }
    match (event, b) {
        (Event::Load, _) if b == at => load(c, a, material, TEMPO, true),
        (Event::Play | Event::SyncedPlay, _) if b == at => deck(c, a, DeckCommand::Play),
        (Event::Hotcue, _) if b == at => deck(c, a, DeckCommand::Hotcue(0)),
        (Event::BeatJump, _) if b == at => deck(
            c,
            a,
            DeckCommand::BeatJump {
                beats: 4.0,
                stay_in_loop: false,
            },
        ),
        (Event::Seek, _) if b == at => deck(c, a, DeckCommand::Seek { seconds: 24.0 }),
        (Event::ScratchTouch, _) if b == at => deck(c, a, DeckCommand::ScratchStart),
        (Event::ScratchLetGo, _) if b == at - 20 => deck(c, a, DeckCommand::ScratchStart),
        (Event::ScratchLetGo, _) if b == at - 19 => deck(c, a, DeckCommand::ScratchMove(0.3)),
        (Event::ScratchLetGo, _) if b == at => deck(c, a, DeckCommand::ScratchEnd),
        (Event::ReverseOff, _) if b == at - 20 => deck(c, a, DeckCommand::Reverse(true)),
        (Event::ReverseOff, _) if b == at => deck(c, a, DeckCommand::Reverse(false)),
        (Event::KeylockOn, _) if b == at => deck(c, a, DeckCommand::SetKeylock(true)),
        (Event::EngineSwitch, _) if b == at => {
            if let Some(command) = c.keylock_command(a, engine) {
                send(c, command);
            }
        }
        (Event::KeyAdjust, _) if b == at => deck(c, a, DeckCommand::SetKeyAdjust(2.0)),
        (Event::StemBack, _) if b == at - 60 || b == at => {
            let mute = b != at;
            let controls = StemControls {
                mute,
                ..StemControls::default()
            };
            send(c, Command::Stem(a, StemCommand::Controls(1, controls)));
        }
        _ => {}
    }
}

/// One run: per-block times, the audio thread's starting work over the
/// event's blocks, and the run's hash folded into `hash`.
fn run(
    o: &Options,
    event: Event,
    material: &Material,
    master: &Material,
    engine_kind: KeylockEngine,
    hash: &mut u64,
) -> (Vec<Duration>, fades_stretch::work::Work) {
    let (mut renderer, mut c) = engine(o);
    let mut out = vec![0.0f32; 2 * PERIOD];
    let mut times = Vec::with_capacity(SETTLE + AFTER);
    let mut work = fades_stretch::work::Work::default();
    for b in 0..SETTLE + AFTER {
        script(&mut c, b, event, material, master, engine_kind);
        if b == SETTLE {
            fades_stretch::work::take();
        }
        let t = Instant::now();
        renderer.render(&mut out, 2, None);
        times.push(t.elapsed());
        if b == SETTLE + AFTER - 1 {
            work = fades_stretch::work::take();
        }
        c.collect_garbage();
        for x in &out {
            *hash = (*hash ^ u64::from(x.to_bits())).wrapping_mul(0x0100_0000_01b3);
        }
        if o.prepare == Prepare::Thread {
            // As a device would: the next block comes a period later.
            std::thread::sleep(Duration::from_micros(
                (PERIOD as u64 * 1_000_000 / u64::from(RATE))
                    .saturating_sub(t.elapsed().as_micros() as u64),
            ));
        }
    }
    (times, work)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// First / worst / sum extra over the steady block, in us.
fn extra(times: &[Duration]) -> (f64, f64, f64) {
    let us = |d: &Duration| d.as_secs_f64() * 1e6;
    let steady = median(times[SETTLE - 40..SETTLE].iter().map(us).collect());
    let after: Vec<f64> = times[SETTLE..].iter().map(|t| us(t) - steady).collect();
    let worst = after.iter().copied().fold(f64::MIN, f64::max);
    (after[0], worst, after.iter().sum())
}

fn options() -> Options {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| args.iter().find_map(|a| a.strip_prefix(name));
    Options {
        workers: value("workers=").and_then(|v| v.parse().ok()).unwrap_or(0),
        runs: value("runs=").and_then(|v| v.parse().ok()).unwrap_or(5),
        rows: value("rows=").map(|v| v.split(',').filter_map(|r| r.parse().ok()).collect()),
        prepare: match value("prepare=") {
            Some("off") => Prepare::Off,
            Some("inline") => Prepare::Inline,
            _ => Prepare::Thread,
        },
    }
}

fn main() {
    let o = options();
    let track = Material::Track(Arc::new(music_like(3)));
    let stems = Material::Stems(Arc::new(Stems(std::array::from_fn(|k| {
        music_like(5 + 7 * k as u64)
    }))));
    let master = Material::Track(Arc::new(music_like(40)));
    let columns = [
        ("track Light", &track, KeylockEngine::Light),
        ("track Fine", &track, KeylockEngine::Fine),
        ("stems Light", &stems, KeylockEngine::Light),
        ("stems Fine", &stems, KeylockEngine::Fine),
    ];
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    println!(
        "workers={} runs={} first/worst/sum us over steady; audio-thread primes/resets/warms/seeks",
        o.workers, o.runs
    );
    for (row, event, label) in EVENTS {
        if o.rows.as_ref().is_some_and(|r| !r.contains(&row)) {
            continue;
        }
        let mut line = format!("{row:2} {label:32}");
        for (_, material, engine) in &columns {
            if event == Event::StemBack && matches!(material, Material::Track(_)) {
                let _ = write!(line, " | {:>28}", "-");
                continue;
            }
            let (mut firsts, mut worsts, mut sums) = (Vec::new(), Vec::new(), Vec::new());
            let mut starts = fades_stretch::work::Work::default();
            for _ in 0..o.runs {
                let (times, work) = run(&o, event, material, &master, *engine, &mut hash);
                let (f, w, s) = extra(&times);
                firsts.push(f);
                worsts.push(w);
                sums.push(s);
                starts = work;
            }
            let _ = write!(
                line,
                " | {:5.0}/{:5.0}/{:6.0} {:2}/{:2}/{:2}/{:2}",
                median(firsts),
                median(worsts),
                median(sums),
                starts.primes,
                starts.resets,
                starts.warms,
                starts.seeks
            );
        }
        println!("{line}");
    }
    println!(
        "columns: {}; hash {hash:016x}",
        columns.map(|c| c.0).join(", ")
    );
}
