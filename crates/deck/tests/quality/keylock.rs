//! Objective checks of the keylock engines on synthetic signals.

use std::fmt::Write;
use std::sync::Arc;

use fades_deck::{Command, Deck, Keylock, KeylockEngine, STEMS, Stems, Track};

use crate::common::{
    BLOCK, Play, RATE, cents, channel, clicks, correlation, envelope, mid, mono_track, music,
    noise, null, peak_freq, render, sine, stereo, transients, worst_spur,
};

const ENGINES: [(KeylockEngine, &str); 2] = [
    (KeylockEngine::Light, "light"),
    (KeylockEngine::Fine, "fine"),
];
/// Tempo and key cases: faster, slower, transposed.
const CASES: [(f64, f32); 3] = [(1.06, 0.0), (0.92, 0.0), (1.0, 3.0)];

fn play(
    engine: KeylockEngine,
    track: Track,
    start_s: f64,
    frames: usize,
    tempo: f64,
    key: f32,
) -> Vec<f32> {
    render(track, start_s, frames, Play::new(tempo, true, key), |d| {
        use_engine(d, engine);
    })
    .0
}

/// Puts `deck` on `engine`, its Fine engines built here.
fn use_engine(deck: &mut Deck, engine: KeylockEngine) {
    let keylock = match engine {
        KeylockEngine::Light => Keylock::Light,
        KeylockEngine::Fine => Keylock::Fine(deck.fine_keylock()),
    };
    deck.set_keylock_engine(keylock);
}

fn ratio(key: f32) -> f64 {
    2f64.powf(f64::from(key) / 12.0)
}

#[test]
#[ignore = "slow: run in release"]
fn keylock_nulls_at_unity() {
    let source = music(RATE, 10.0);
    let frames = 4 * RATE as usize;
    let start = 3 * RATE as usize;
    let reference = stereo(
        &source[start..start + frames],
        &source[start..start + frames],
    );
    let mut depth = Vec::new();
    for (engine, name) in ENGINES {
        let out = play(engine, mono_track(RATE, &source), 3.0, frames, 1.0, 0.0);
        let n = null(&reference, &out, RATE, 4800);
        println!(
            "{name}: null vs input at tempo 1.0 / key 0: {:.1} dB (low {:.1} / mid {:.1} / high {:.1}), lag {:.2} samples, gain {:+.2} dB",
            n.overall_db, n.bands_db[0], n.bands_db[1], n.bands_db[2], n.lag, n.gain_db
        );
        depth.push(n.overall_db);
    }
    assert!(depth.iter().all(|&d| d < -20.0), "nulls {depth:?} dB");
}

#[test]
#[ignore = "slow: run in release"]
fn keylock_pitch_accuracy() {
    let mut worst = [0.0f64; 2];
    for (e, (engine, name)) in ENGINES.into_iter().enumerate() {
        for (tempo, key) in CASES {
            let mut line = format!("{name} tempo {tempo} key {key:+}:");
            for freq in [220.0, 440.0, 1000.0, 5000.0] {
                let track = mono_track(44_100, &sine(freq, 44_100, 8.0, 0.5));
                let out = play(engine, track, 4.0, 2 * RATE as usize, tempo, key);
                let target = freq * ratio(key);
                let error = cents(peak_freq(&channel(&out, 0), target, RATE), target);
                let _ = write!(line, " {freq} Hz {error:+.2} c;");
                worst[e] = worst[e].max(error.abs());
            }
            println!("{line}");
        }
    }
    println!(
        "worst pitch error: light {:.2} cents, fine {:.2} cents",
        worst[0], worst[1]
    );
    assert!(worst[1] < 2.0, "fine is {:.2} cents off", worst[1]);
    assert!(worst[0] < 8.0, "light is {:.2} cents off", worst[0]);
}

#[test]
#[ignore = "slow: run in release"]
fn keylock_ghost_tone_beside_1khz() {
    let mut worst = [f64::MIN; 2];
    for (e, (engine, name)) in ENGINES.into_iter().enumerate() {
        for (tempo, key) in CASES {
            let track = mono_track(44_100, &sine(1000.0, 44_100, 8.0, 0.5));
            let out = channel(&play(engine, track, 4.0, 1 << 17, tempo, key), 0);
            let heard = peak_freq(&out, 1000.0 * ratio(key), RATE);
            let near = worst_spur(
                &out,
                RATE,
                heard,
                &[heard],
                0.015 * heard,
                0.8 * heard,
                1.2 * heard,
            );
            let any = worst_spur(&out, RATE, heard, &[heard], 0.015 * heard, 20.0, 20_000.0);
            println!(
                "{name} tempo {tempo} key {key:+}: beside the tone {:.1} dB at {:+.1} %, anywhere {:.1} dB at {:.0} Hz",
                near.1,
                100.0 * (near.0 / heard - 1.0),
                any.1,
                any.0
            );
            worst[e] = worst[e].max(near.1);
        }
    }
    assert!(worst.iter().all(|&w| w < -40.0), "ghost tones {worst:?} dB");
}

#[test]
#[ignore = "slow: 30 s renders; run in release"]
fn keylock_transients_and_timing() {
    let period = 0.25;
    let source = clicks(RATE, 40.0, period);
    let input = transients(&source[3 * RATE as usize..33 * RATE as usize], RATE, period);
    println!(
        "input: pre-echo {:.1} dB, width {:.2} ms",
        input.pre_echo_db, input.width_ms
    );
    let (mut drift, mut offset) = (0.0f64, 0.0f64);
    for (engine, name) in ENGINES {
        for (tempo, key) in CASES.into_iter().chain([(1.0, 0.0)]) {
            let out = play(
                engine,
                mono_track(RATE, &source),
                3.0,
                30 * RATE as usize,
                tempo,
                key,
            );
            let t = transients(&mid(&out), RATE, period / tempo);
            let offset_ms = 1000.0 * (t.first_s - input.first_s / tempo);
            println!(
                "{name} tempo {tempo} key {key:+}: pre-echo {:.1} dB, width {:.2} ms, drift over 30 s {:+.3} ms, jitter {:.3} ms, offset {offset_ms:+.2} ms ({} clicks)",
                t.pre_echo_db, t.width_ms, t.drift_ms, t.jitter_ms, t.count
            );
            drift = drift.max(t.drift_ms.abs());
            offset = offset.max(offset_ms.abs());
        }
    }
    assert!(drift < 2.0, "timing drifts by {drift:.3} ms over 30 s");
    assert!(
        offset < 2.0,
        "output is {offset:.2} ms away from the deck position"
    );
}

#[test]
#[ignore = "slow: run in release"]
fn keylock_stereo_coherence() {
    let n = 12 * RATE as usize;
    let base = music(RATE, 12.0);
    let (n1, n2) = (noise(11, n), noise(12, n));
    let wide_l: Vec<f32> = base.iter().zip(&n1).map(|(b, x)| b + 0.15 * x).collect();
    let wide_r: Vec<f32> = base.iter().zip(&n2).map(|(b, x)| b + 0.15 * x).collect();
    let start = 4 * RATE as usize;
    let wide_in = correlation(&wide_l[start..], &wide_r[start..]);
    let mut lowest_mono = 1.0f64;
    for (engine, name) in ENGINES {
        for (tempo, key) in CASES {
            let mono = play(
                engine,
                mono_track(RATE, &base),
                4.0,
                4 * RATE as usize,
                tempo,
                key,
            );
            let wide = play(
                engine,
                Track::from_stereo(RATE, stereo(&wide_l, &wide_r)),
                4.0,
                4 * RATE as usize,
                tempo,
                key,
            );
            let mono_c = correlation(&channel(&mono, 0), &channel(&mono, 1));
            let wide_c = correlation(&channel(&wide, 0), &channel(&wide, 1));
            println!(
                "{name} tempo {tempo} key {key:+}: L/R correlation mono in {mono_c:.5} (input 1.0), wide in {wide_c:.4} (input {wide_in:.4})"
            );
            lowest_mono = lowest_mono.min(mono_c);
        }
    }
    assert!(
        lowest_mono > 0.999,
        "mono input comes out at L/R correlation {lowest_mono:.5}"
    );
}

#[test]
#[ignore = "timing: run in release"]
fn keylock_cpu() {
    let source = music(44_100, 20.0);
    let frames = 10 * RATE as usize;
    for (engine, name) in ENGINES {
        for (tempo, key) in CASES {
            let track = Track::from_stereo(44_100, stereo(&source, &source));
            let (_, spent) = render(track, 4.0, frames, Play::new(tempo, true, key), |d| {
                use_engine(d, engine);
            });
            let ms = crate::common::cpu_ms_per_s(spent, frames);
            println!("{name} tempo {tempo} key {key:+}: {ms:.2} ms per s of audio");
            assert!(ms < 250.0, "{name} needs {ms:.1} ms per s");
        }
    }
}

/// Where each click is heard against where the deck says it is, in ms
/// (positive: heard late), for clicks heard from `from_s` of output on: the
/// worst and the mean. `change(deck, block)` runs before every block from
/// 3 s of output on (`block` counts from 0 there).
fn heard_vs_position(
    engine: KeylockEngine,
    change: impl Fn(&mut Deck, usize),
    from_s: f64,
) -> (f64, f64) {
    heard_vs_position_layers(engine, false, 1.0, change, from_s)[0]
}

/// `heard_vs_position` at `tempo`, for each stem of a deck playing the
/// clicks as four stems (`stems`) or for the one layer of a track deck.
fn heard_vs_position_layers(
    engine: KeylockEngine,
    stems: bool,
    tempo: f64,
    change: impl Fn(&mut Deck, usize),
    from_s: f64,
) -> Vec<(f64, f64)> {
    const PERIOD: f64 = 0.25;
    const CHANGE_S: f64 = 3.0;
    const OUT_S: f64 = 16.0;
    let source = clicks(RATE, 30.0, PERIOD);
    // The envelope peak of a click, after its onset (s).
    let peak = transients(&source, RATE, PERIOD).first_s - PERIOD / 2.0;
    let track = || mono_track(RATE, &source);
    let mut deck = if stems {
        let mut deck = Deck::with_stems(RATE);
        deck.handle(Command::LoadStems(Arc::new(Stems([
            track(),
            track(),
            track(),
            track(),
        ]))));
        deck
    } else {
        let mut deck = Deck::new(RATE);
        deck.handle(Command::Load(Arc::new(track())));
        deck
    };
    use_engine(&mut deck, engine);
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::SetTempo(tempo));
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::Play);
    let layers = if stems { STEMS } else { 1 };
    let mut outs = vec![Vec::new(); layers];
    let mut positions = vec![1.0];
    let mut blocks = [[0.0f32; 2 * BLOCK]; STEMS];
    let first = (CHANGE_S * f64::from(RATE)) as usize / BLOCK;
    for b in 0..(OUT_S * f64::from(RATE)) as usize / BLOCK {
        if b >= first {
            change(&mut deck, b - first);
        }
        if stems {
            let [a, b, c, d] = &mut blocks;
            deck.process_layers(&mut [a, b, c, d]);
        } else {
            deck.process(&mut blocks[0]);
        }
        for (out, block) in outs.iter_mut().zip(&blocks) {
            out.extend_from_slice(block);
        }
        positions.push(deck.state().position_s);
    }
    outs.iter()
        .map(|out| heard_errors(out, &positions, peak, PERIOD, from_s))
        .collect()
}

/// The worst and the mean of where clicks (every `period` s, the first at
/// `period / 2`, peaking `peak` s after their onset) are heard in `out`
/// against `positions` (the deck position after each block), from `from_s`.
fn heard_errors(out: &[f32], positions: &[f64], peak: f64, period: f64, from_s: f64) -> (f64, f64) {
    let env = envelope(&mid(out), RATE);
    let reach = (0.02 * f64::from(RATE)) as usize;
    let (mut worst, mut sum, mut count) = (0.0f64, 0.0, 0.0);
    for k in 0.. {
        let click = period / 2.0 + f64::from(k) * period + peak;
        if click > positions[positions.len() - 1] {
            break;
        }
        let Some(b) = positions
            .windows(2)
            .position(|w| w[0] <= click && click < w[1])
        else {
            continue;
        };
        let (p0, p1) = (positions[b], positions[b + 1]);
        let at = (b as f64 + (click - p0) / (p1 - p0)) * BLOCK as f64;
        if at < from_s * f64::from(RATE) || at as usize + reach >= env.len() {
            continue;
        }
        let at = at.round() as usize;
        let heard = (at - reach..at + reach)
            .max_by(|&x, &y| env[x].total_cmp(&env[y]))
            .unwrap_or(at);
        let error = 1000.0 * (heard as f64 - at as f64) / f64::from(RATE);
        if error.abs() > worst.abs() {
            worst = error;
        }
        sum += error;
        count += 1.0;
    }
    (worst, sum / count)
}

/// A change made to a playing deck, before each block from its moment on.
type Change = Box<dyn Fn(&mut Deck, usize)>;

fn once(command: Command) -> impl Fn(&mut Deck, usize) {
    move |deck, block| {
        if block == 0 {
            deck.handle(command.clone());
        }
    }
}

#[test]
#[ignore = "slow: run in release"]
fn keylock_timing_after_changes() {
    let changes: [(&str, Change); 9] = [
        ("tempo 1.0 -> 1.06", Box::new(once(Command::SetTempo(1.06)))),
        ("tempo 1.0 -> 0.92", Box::new(once(Command::SetTempo(0.92)))),
        (
            "tempo fader 1.0 -> 1.06 over 2 s",
            Box::new(|deck, block| {
                let t = (block * BLOCK) as f64 / (2.0 * f64::from(RATE));
                deck.handle(Command::SetTempo(1.0 + 0.06 * t.min(1.0)));
            }),
        ),
        ("key 0 -> +3", Box::new(once(Command::SetKeyAdjust(3.0)))),
        ("key 0 -> -3", Box::new(once(Command::SetKeyAdjust(-3.0)))),
        ("key 0 -> +6", Box::new(once(Command::SetKeyAdjust(6.0)))),
        ("nudge +20 ms", Box::new(once(Command::Nudge(0.02)))),
        ("nudge -20 ms", Box::new(once(Command::Nudge(-0.02)))),
        ("seek", Box::new(once(Command::Seek { seconds: 9.0 }))),
    ];
    let mut worst = [0.0f64; 2];
    for (e, (engine, name)) in ENGINES.into_iter().enumerate() {
        let (steady, _) = heard_vs_position(engine, |_, _| {}, 1.0);
        println!("{name}: steady {steady:+.2} ms");
        worst[e] = steady.abs();
        for (label, change) in &changes {
            // From 2 s after the change: a key change catches up within that.
            let (after, mean) = heard_vs_position(engine, change, 5.0);
            println!("{name}: after {label}: worst {after:+.2} ms, mean {mean:+.2} ms");
            worst[e] = worst[e].max(after.abs());
        }
    }
    println!("worst: light {:.2} ms, fine {:.2} ms", worst[0], worst[1]);
    assert!(
        worst[1] < 2.0,
        "fine is {:.2} ms off the deck position",
        worst[1]
    );
}

#[test]
#[ignore = "slow: run in release"]
fn keylock_stems_timing_after_a_jump() {
    let mut worst = [0.0f64; 2];
    for (e, (engine, name)) in ENGINES.into_iter().enumerate() {
        for tempo in [1.0, 1.03, 0.92] {
            let seek = once(Command::Seek { seconds: 9.0 });
            // From the first click after the jump.
            let layers = heard_vs_position_layers(engine, true, tempo, seek, 3.05);
            let mut line = format!("{name}, 4 stems, tempo {tempo}, after a jump:");
            for (l, (after, mean)) in layers.iter().enumerate() {
                let _ = write!(line, " stem {l} worst {after:+.2} ms mean {mean:+.2} ms;");
                worst[e] = worst[e].max(after.abs());
            }
            println!("{line}");
        }
    }
    println!("worst: light {:.2} ms, fine {:.2} ms", worst[0], worst[1]);
    assert!(
        worst[1] < 2.0,
        "a fine stem is {:.2} ms off the deck position",
        worst[1]
    );
}

/// Blocks timed after each jump.
const AFTER_JUMP: usize = 8;

/// Block times (ms) around jumps while playing, as (worst, mean, worst
/// typical): a keylocked jump primes the engine, and the first output of a
/// Fine engine costs more than a usual block. The worst typical is the worst
/// over the `AFTER_JUMP` blocks after a jump of their median over the jumps,
/// which a busy machine does not move.
fn jump_block_ms(engine: KeylockEngine, stems: bool) -> (f64, f64, f64) {
    let source = music(44_100, 30.0);
    let track = || Track::from_stereo(44_100, stereo(&source, &source));
    let mut deck = if stems {
        let mut deck = Deck::with_stems(RATE);
        deck.handle(Command::LoadStems(Arc::new(Stems([
            track(),
            track(),
            track(),
            track(),
        ]))));
        deck
    } else {
        let mut deck = Deck::new(RATE);
        deck.handle(Command::Load(Arc::new(track())));
        deck
    };
    use_engine(&mut deck, engine);
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::SetTempo(1.03));
    deck.handle(Command::Play);
    let mut block = [0.0f32; 2 * BLOCK];
    let (mut worst, mut total, mut blocks) = (0.0f64, 0.0, 0.0);
    let mut after_jump = vec![Vec::new(); AFTER_JUMP];
    for b in 0..2000 {
        if b % 200 == 100 {
            deck.handle(Command::Seek {
                seconds: f64::from(b % 7) * 3.0 + 1.0,
            });
        }
        let t = std::time::Instant::now();
        deck.process(&mut block);
        let ms = 1000.0 * t.elapsed().as_secs_f64();
        let since_jump = usize::try_from((b + 100) % 200).unwrap_or(usize::MAX);
        if let Some(times) = after_jump.get_mut(since_jump) {
            times.push(ms);
        }
        worst = worst.max(ms);
        total += ms;
        blocks += 1.0;
    }
    let typical = after_jump
        .iter_mut()
        .map(|times| {
            times.sort_by(f64::total_cmp);
            times[times.len() / 2]
        })
        .fold(0.0, f64::max);
    (worst, total / blocks, typical)
}

#[test]
#[ignore = "timing: run in release"]
fn keylock_jump_cost() {
    let budget = 1000.0 * BLOCK as f64 / f64::from(RATE);
    for (engine, name) in ENGINES {
        for stems in [false, true] {
            let (worst, mean, typical) = jump_block_ms(engine, stems);
            println!(
                "{name}{}: block of {BLOCK} frames ({budget:.1} ms): mean {mean:.3} ms, worst (a jump) {worst:.2} ms, worst typical after a jump {typical:.2} ms",
                if stems { ", 4 stems" } else { "" }
            );
        }
    }
}
