//! Bit-for-bit regression harness for the deck's DSP: a synthetic four-stem
//! deck is rendered through scripted scenarios (tempo changes, keylock Light
//! and Fine, reverse, loops, jumps, scratching, 256/512/1024 blocks, files at
//! the device rate and at another one) and every layer's output is hashed.
//!
//! The hashes of `GOLDEN` come from the tree before the resampler's tap cache
//! and the parking of unheard layers; they must never change with a
//! refactor of the DSP (AGENTS.md). They hold for this platform and the
//! release profile (the C++ stretchers' floating point depends on both):
//! `FADES_PRINT_HASHES=1 cargo test --release -p fades-deck --test bit_exact
//! -- --nocapture` prints them again.

use std::sync::Arc;

use fades_deck::{Command, Deck, Keylock, STEMS, Stems, Track};
use fades_mixer::FilterModel;
use fades_mixer::stem_strip::{StemControls, StemStrip};

const RATE: u32 = 48_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Direct,
    Light,
    Fine,
}

/// A deterministic noise source (xorshift), in -1..1.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }
}

/// Four different stems: a sine each, with a little noise and a slow
/// amplitude beat, at `rate`.
fn stems(rate: u32, seconds: usize, bursts: bool) -> Arc<Stems> {
    let make = |k: usize| {
        let mut noise = Noise(0x9E37_79B9_7F4A_7C15 ^ ((k as u64 + 1) * 0x1234_5679));
        let freq = [110.0, 330.0, 880.0, 2500.0][k];
        let samples: Vec<f32> = (0..rate as usize * seconds)
            .flat_map(|i| {
                let t = i as f32 / rate as f32;
                let beat = 0.6 + 0.4 * (t * (1.5 + k as f32)).sin();
                let v = (t * freq * std::f32::consts::TAU).sin() * 0.4 * beat;
                let n = noise.next() * 0.05;
                if bursts && k == 1 {
                    // Short noise bursts: a sharp place to measure alignment by.
                    let b = if i % 6000 < 240 {
                        noise.next() * 0.6
                    } else {
                        0.0
                    };
                    return [b, b];
                }
                [v + n, v * 0.8 - n]
            })
            .collect();
        Track::from_stereo(rate, samples)
    };
    Arc::new(Stems([make(0), make(1), make(2), make(3)]))
}

/// A scripted scenario: commands sent before given blocks.
struct Scenario {
    /// Stem 1 is a train of noise bursts.
    bursts: bool,
    name: String,
    engine: Engine,
    file_rate: u32,
    block: usize,
    blocks: usize,
    /// Commands sent before block `n`.
    events: Vec<(usize, Command)>,
}

const KINDS: [&str; 6] = [
    "tempo_256",
    "44k_512",
    "reverse_1024",
    "loop_256",
    "jump_512",
    "scratch_256",
];
const BLOCKS: [usize; 6] = [256, 512, 1024, 256, 512, 256];

/// The commands of scenario kind `kind` over `blocks` blocks.
fn events(kind: usize, blocks: usize) -> Vec<(usize, Command)> {
    let rate = f64::from(RATE);
    match kind {
        0 => vec![
            (blocks / 3, Command::SetTempo(1.07)),
            (2 * blocks / 3, Command::SetTempo(0.93)),
        ],
        1 => vec![(blocks / 2, Command::SetTempo(1.04))],
        2 => vec![
            (blocks / 3, Command::Reverse(true)),
            (2 * blocks / 3, Command::Reverse(false)),
        ],
        3 => vec![
            (blocks / 6, Command::LoopIn),
            (blocks / 3, Command::LoopOut),
            (2 * blocks / 3, Command::LoopToggle),
        ],
        4 => vec![
            (blocks / 4, Command::Seek { seconds: 6.0 }),
            (blocks / 2, Command::SetTempo(1.03)),
            (3 * blocks / 4, Command::Seek { seconds: 2.0 }),
        ],
        _ => vec![
            (blocks / 4, Command::ScratchStart),
            (blocks / 4 + 1, Command::ScratchMove(2.5 * rate)),
            (blocks / 2, Command::ScratchMove(1.2 * rate)),
            (3 * blocks / 4, Command::ScratchEnd),
        ],
    }
}

fn scenarios() -> Vec<Scenario> {
    scenarios_with(false)
}

fn scenarios_with(bursts: bool) -> Vec<Scenario> {
    let mut all = Vec::new();
    for (engine, prefix) in [
        (Engine::Direct, "direct"),
        (Engine::Light, "light"),
        (Engine::Fine, "fine"),
    ] {
        for (kind, label) in KINDS.iter().enumerate() {
            let block = BLOCKS[kind];
            // 3 s at each block size.
            let blocks = 3 * RATE as usize / block;
            all.push(Scenario {
                bursts,
                name: format!("{prefix}_{label}"),
                engine,
                file_rate: if kind == 1 { 44_100 } else { RATE },
                block,
                blocks,
                events: events(kind, blocks),
            });
        }
    }
    all
}

/// One layer's FNV-1a hash of the output bits.
fn fnv(hash: u64, x: f32) -> u64 {
    x.to_bits().to_le_bytes().into_iter().fold(hash, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Renders a scenario; returns the four layers' interleaved output.
fn render(scenario: &Scenario) -> [Vec<f32>; STEMS] {
    render_with(scenario, &[])
}

/// A deck of stems for `scenario`, playing from 1 s.
fn started_deck(engine: Engine, file_rate: u32, bursts: bool) -> Deck {
    let mut deck = Deck::with_stems(RATE);
    deck.handle(Command::LoadStems(stems(file_rate, 12, bursts)));
    if engine == Engine::Fine {
        deck.set_keylock_engine(Keylock::Fine(deck.fine_keylock()));
    }
    deck.handle(Command::SetKeylock(engine != Engine::Direct));
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::Play);
    deck
}

/// Four layer buffers of `frames` frames each.
fn buffers(frames: usize) -> [Vec<f32>; STEMS] {
    std::array::from_fn(|_| vec![0.0; 2 * frames])
}

fn views(buffers: &mut [Vec<f32>; STEMS]) -> [&mut [f32]; STEMS] {
    buffers.each_mut().map(Vec::as_mut_slice)
}

/// `render`, telling the deck before block `n` which stems are silent.
fn render_with(scenario: &Scenario, silent: &[(usize, [bool; STEMS])]) -> [Vec<f32>; STEMS] {
    let mut deck = started_deck(scenario.engine, scenario.file_rate, scenario.bursts);
    let mut out: [Vec<f32>; STEMS] = std::array::from_fn(|_| Vec::new());
    let mut layers = buffers(scenario.block);
    for block in 0..scenario.blocks {
        for (_, command) in scenario.events.iter().filter(|(at, _)| *at == block) {
            deck.handle(command.clone());
        }
        for (_, mask) in silent.iter().filter(|(at, _)| *at == block) {
            deck.set_silent_stems(*mask);
        }
        deck.process_layers(&mut views(&mut layers));
        for (all, layer) in out.iter_mut().zip(&layers) {
            all.extend_from_slice(layer);
        }
    }
    out
}

fn hash_of(layers: &[Vec<f32>; STEMS]) -> u64 {
    layers
        .iter()
        .flatten()
        .fold(0xcbf2_9ce4_8422_2325, |h, &x| fnv(h, x))
}

/// Hashes of every scenario from the tree before the DSP changes. The
/// `fine_` ones were taken again when Fine stems stopped starting their
/// later layers by steps (2026-12-10): every layer now starts whole with the
/// first. Checked frame by frame against the old renders: layer 0 is bit
/// for bit as before except after reverse off and the let-go (which started
/// it by steps too); layers 1-3 differ from each start until their old start
/// by steps had caught up (up to 0.56 s), and then play the old bits again,
/// except layer 3 at 512-frame blocks, whose old start left its stretcher
/// in another state. Direct and Light are unchanged.
const GOLDEN: &[(&str, u64)] = &[
    ("direct_tempo_256", 0x9e55_dff8_e688_d259),
    ("direct_44k_512", 0x94c6_316a_38cc_4f8f),
    ("direct_reverse_1024", 0x6d1e_7a93_1ab9_358d),
    ("direct_loop_256", 0xe37c_5503_df13_94ce),
    ("direct_jump_512", 0x8745_8204_c45b_f5de),
    ("direct_scratch_256", 0x13b0_e196_7feb_c226),
    ("light_tempo_256", 0xc9b8_3191_769f_44e1),
    ("light_44k_512", 0xb28d_8ba0_da32_e436),
    ("light_reverse_1024", 0x9926_db75_ebc8_c252),
    ("light_loop_256", 0xa2fa_1bd2_45f7_dd58),
    ("light_jump_512", 0xe90d_ed58_ed43_c1fd),
    ("light_scratch_256", 0x38a1_273b_8347_3b0d),
    ("fine_tempo_256", 0x2d94_bc7d_c902_ae76),
    ("fine_44k_512", 0xb6af_d8d4_cfdd_0a4b),
    ("fine_reverse_1024", 0xf565_b0b1_887a_34ed),
    ("fine_loop_256", 0x9afa_e981_4211_e4bf),
    ("fine_jump_512", 0xc958_5097_5f27_7f93),
    ("fine_scratch_256", 0x50ce_fdd0_8840_1b5a),
];

#[test]
fn the_deck_renders_the_same_bits_as_before() {
    let print = std::env::var_os("FADES_PRINT_HASHES").is_some();
    if !print
        && !cfg!(all(
            target_os = "macos",
            target_arch = "aarch64",
            not(debug_assertions)
        ))
    {
        eprintln!("golden hashes hold for macOS arm64 release only: skipped");
        return;
    }
    let mut wrong = Vec::new();
    for s in scenarios() {
        let hash = hash_of(&render(&s));
        if print {
            println!("    (\"{}\", {hash:#018x}),", s.name);
        } else {
            let want = GOLDEN.iter().find(|(n, _)| *n == s.name).map(|(_, h)| *h);
            if want != Some(hash) {
                wrong.push(format!("{}: {hash:#018x} (golden {want:x?})", s.name));
            }
        }
    }
    assert!(wrong.is_empty(), "output changed:\n{}", wrong.join("\n"));
}

fn scenario(name: &str) -> Scenario {
    scenarios_with(false)
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no scenario {name}"))
}

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|v| v.to_bits()).collect()
}

/// Stems 1 and 3 are silent for the whole run: the others play the bits they
/// played before, and the silent ones play exact silence.
#[test]
fn silent_stems_leave_the_others_bit_exact_and_play_nothing() {
    for name in [
        "direct_tempo_256",
        "light_tempo_256",
        "fine_tempo_256",
        "fine_44k_512",
    ] {
        let s = scenario(name);
        let whole = render(&s);
        let parked = render_with(&s, &[(0, [false, true, false, true])]);
        // Every layer starts with the first: bit for bit from the start.
        for l in [0, 2] {
            assert_eq!(bits(&whole[l]), bits(&parked[l]), "{name} layer {l}");
        }
        for l in [1, 3] {
            assert!(
                parked[l].iter().all(|v| v.to_bits() == 0),
                "{name} layer {l} is silent"
            );
        }
    }
}

/// How a stem comes back: a layer is silent from block `off` to block `on`
/// and then heard again.
struct Return {
    /// Frames from the call that brings it back until its level is half the
    /// reference's.
    half_after: usize,
    /// The largest step between two frames at the return, against the
    /// reference's largest step.
    click: f32,
    steady: f32,
    /// Lag (frames) of the best match with the reference after the return.
    lag: i32,
    /// Correlation at that lag.
    correlation: f32,
}

/// The RMS of 64 frames of `x` from sample `at`.
fn level(x: &[f32], at: usize) -> f32 {
    let end = (at + 2 * 64).min(x.len());
    (x[at..end].iter().map(|v| v * v).sum::<f32>() / (end - at) as f32).sqrt()
}

/// The largest step between two frames of `x` (left channel) in `from..to`.
fn largest_step(x: &[f32], from: usize, to: usize) -> f32 {
    (from + 2..to)
        .step_by(2)
        .map(|i| (x[i] - x[i - 2]).abs())
        .fold(0.0f32, f32::max)
}

/// The lag (frames, within 600) at which `got` best matches `reference`
/// over `window`, by the bursts' envelopes (|x| over 24 frames), and the
/// correlation there.
fn best_lag(got: &[f32], reference: &[f32], window: std::ops::Range<usize>) -> (i32, f32) {
    let envelope = |x: &[f32], at: usize| -> f32 { (0..24).map(|i| x[at + 2 * i].abs()).sum() };
    let (mut best, mut lag) = (f32::MIN, 0);
    for shift in -600i32..=600 {
        let (mut cross, mut own, mut other) = (0.0f32, 0.0f32, 0.0f32);
        for i in window.clone().step_by(2 * 4) {
            let (mine, theirs) = (
                envelope(got, i),
                envelope(reference, (i as i64 + 2 * i64::from(shift)) as usize),
            );
            cross += mine * theirs;
            own += mine * mine;
            other += theirs * theirs;
        }
        let correlation = cross / (own * other).sqrt().max(1e-12);
        if correlation > best {
            (best, lag) = (correlation, shift);
        }
    }
    (lag, best)
}

fn returns(name: &str, off: usize, on: usize) -> Return {
    let sc = scenario(name);
    let masks = [(off, [false, true, false, false]), (on, [false; STEMS])];
    let (whole, back) = (render(&sc), render_with(&sc, &masks));
    let (reference, got) = (&whole[1], &back[1]);
    let start = 2 * sc.block * on;
    let half_after = (0..8000)
        .find(|frame| level(got, start + 2 * frame) >= 0.5 * level(reference, start + 2 * frame))
        .unwrap_or(usize::MAX);
    let around = start.saturating_sub(2 * 256)..start + 2 * 4096;
    // Alignment is measured on noise bursts, which have a sharp envelope.
    let mut bursts = scenario(name);
    bursts.bursts = true;
    let (whole, back) = (render(&bursts), render_with(&bursts, &masks));
    let (lag, correlation) = best_lag(&back[1], &whole[1], start + 2 * 8192..start + 2 * 24_576);
    Return {
        half_after,
        click: largest_step(got, around.start, around.end),
        steady: largest_step(reference, around.start, around.end),
        lag,
        correlation,
    }
}

/// Printed with `--nocapture`: how each engine brings a stem back, at unity
/// tempo, at another tempo, with a file at another rate, after a jump while
/// it was away, and inside a loop.
#[test]
fn a_returning_stem_is_back_at_once_aligned_and_without_a_click() {
    let cases = [
        ("direct_tempo_256", 20, 60),
        ("light_tempo_256", 20, 60),
        ("fine_tempo_256", 20, 60),
        ("light_tempo_256", 200, 240),
        ("fine_tempo_256", 200, 240),
        ("fine_44k_512", 10, 60),
        ("light_44k_512", 10, 60),
        ("fine_jump_512", 50, 100),
        ("light_jump_512", 50, 100),
        ("fine_loop_256", 120, 150),
        ("light_loop_256", 120, 150),
    ];
    for (name, off, on) in cases {
        let r = returns(name, off, on);
        println!(
            "{name} ({off}..{on}): half after {} frames, click {:.4} vs steady {:.4}, lag {} (corr {:.4})",
            r.half_after, r.click, r.steady, r.lag, r.correlation
        );
        assert!(
            r.click <= 1.5 * r.steady || name.starts_with("direct"),
            "{name}: a click"
        );
        // A stretcher's delay is not exact at another tempo (it moves with
        // the hop): a few tenths of a millisecond, run to run.
        let allowed = if name.starts_with("direct") { 0 } else { 20 };
        assert!(r.lag.abs() <= allowed, "{name}: lag {}", r.lag);
        assert!(
            r.half_after <= 256,
            "{name}: back after {} frames",
            r.half_after
        );
    }
}

/// Without keylock a stem comes back with exactly the bits it would have had.
#[test]
fn a_stem_returns_bit_exact_without_keylock() {
    let s = scenario("direct_tempo_256");
    let whole = render(&s);
    let masks = [(20, [true, true, false, true]), (60, [false; STEMS])];
    let back = render_with(&s, &masks);
    for l in 0..STEMS {
        let from = 2 * 256 * 60;
        assert_eq!(bits(&whole[l][from..]), bits(&back[l][from..]), "layer {l}");
    }
}

/// The sums the strip makes (the insert and the bypass path), with stems 1
/// and 3 muted at the strip from block `mute` on until block `unmute`. With
/// `hints` the deck is told what the strip silenced, as the engine does
/// before every block; the number of blocks with a parked stem comes back.
fn strip_sums(
    scenario: &Scenario,
    hints: bool,
    mute: usize,
    unmute: usize,
) -> (Vec<f32>, Vec<f32>, usize) {
    let mut deck = started_deck(scenario.engine, scenario.file_rate, false);
    let mut strip = StemStrip::new(f64::from(RATE));
    let muted = StemControls {
        mute: true,
        ..StemControls::default()
    };
    let (mut insert, mut bypass, mut silent_blocks) = (Vec::new(), Vec::new(), 0);
    let mut layers = buffers(scenario.block);
    for block in 0..unmute {
        for (_, command) in scenario.events.iter().filter(|(at, _)| *at == block) {
            deck.handle(command.clone());
        }
        if block == mute {
            strip.set(1, muted);
            strip.set(3, muted);
        }
        if hints {
            let silent = strip.silent_stems();
            silent_blocks += usize::from(silent.contains(&true));
            deck.set_silent_stems(silent);
        }
        let mut views = views(&mut layers);
        deck.process_layers(&mut views);
        let samples = 2 * scenario.block;
        let (mut ins, mut byp) = (vec![0.0f32; samples], vec![0.0f32; samples]);
        strip.process(&mut views, &mut ins, &mut byp, (FilterModel::Standard, 0.0));
        insert.extend(ins);
        bypass.extend(byp);
    }
    (insert, bypass, silent_blocks)
}

/// What is heard with a stem muted at the strip is exactly what was heard
/// before, with the deck skipping the muted stem or not.
#[test]
fn muting_stems_changes_nothing_that_is_heard() {
    for name in [
        "direct_tempo_256",
        "light_tempo_256",
        "fine_tempo_256",
        "fine_44k_512",
        "light_loop_256",
    ] {
        let sc = scenario(name);
        let (mute, unmute) = (100, sc.blocks.min(300));
        let (whole_i, whole_b, none) = strip_sums(&sc, false, mute, unmute);
        let (skip_i, skip_b, parked) = strip_sums(&sc, true, mute, unmute);
        assert_eq!(none, 0);
        assert!(
            parked > unmute / 2,
            "{name}: stems were parked in {parked} blocks"
        );
        assert_eq!(bits(&whole_i), bits(&skip_i), "{name}: insert sum");
        assert_eq!(bits(&whole_b), bits(&skip_b), "{name}: bypass sum");
    }
}

/// Cost of rendering four stem decks (nothing else) in blocks of 256 with
/// `muted` stems silent on each: `cargo test --release -p fades-deck --test
/// bit_exact -- --ignored --nocapture bench` (run it alone, niced).
#[test]
#[ignore = "a measurement, not a check"]
fn bench_four_stem_decks() {
    const BLOCK: usize = 256;
    let budget_ns = BLOCK as f64 / f64::from(RATE) * 1e9;
    for engine in [Engine::Light, Engine::Fine] {
        for muted in 0..=3usize {
            let mut decks: Vec<Deck> = (0..4)
                .map(|_| {
                    let mut deck = started_deck(engine, RATE, false);
                    deck.set_silent_stems(std::array::from_fn(|k| k < muted));
                    deck
                })
                .collect();
            let mut layers = buffers(BLOCK);
            let mut times = Vec::new();
            for b in 0..1800 {
                let t = std::time::Instant::now();
                for deck in &mut decks {
                    deck.process_layers(&mut views(&mut layers));
                }
                if b >= 300 {
                    times.push(t.elapsed().as_nanos() as f64);
                }
            }
            times.sort_by(f64::total_cmp);
            let mean = times.iter().sum::<f64>() / times.len() as f64;
            println!(
                "{engine:?} muted {muted}: mean {:.1} us per block of 4 decks = {:.1} % of {:.2} ms (median {:.1} us, p99 {:.1} us)",
                mean / 1e3,
                100.0 * mean / budget_ns,
                budget_ns / 1e6,
                times[times.len() / 2] / 1e3,
                times[times.len() * 99 / 100] / 1e3
            );
        }
    }
}

/// What bringing a stem back costs the block that does it (256 frames,
/// one deck): the block's time against a block of the same deck without it.
#[test]
#[ignore = "a measurement, not a check"]
fn bench_a_stem_returning() {
    const BLOCK: usize = 256;
    for engine in [Engine::Light, Engine::Fine] {
        let mut deck = started_deck(engine, RATE, false);
        let mut layers = buffers(BLOCK);
        let (mut normal, mut returning) = (Vec::new(), Vec::new());
        for round in 0..40 {
            for b in 0..40 {
                let mask = [false, b < 20, false, false];
                deck.set_silent_stems(mask);
                let t = std::time::Instant::now();
                deck.process_layers(&mut views(&mut layers));
                let ns = t.elapsed().as_nanos() as f64;
                if round >= 5 && b == 20 {
                    returning.push(ns);
                } else if round >= 5 && b > 22 {
                    normal.push(ns);
                }
            }
        }
        let median = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2] / 1e3
        };
        let max = returning.iter().copied().fold(0.0, f64::max) / 1e3;
        println!(
            "{engine:?}: the block that brings a stem back takes {:.0} us (max {max:.0}), a normal one {:.0} us (budget 5333 us)",
            median(&mut returning),
            median(&mut normal)
        );
    }
}

/// A deck whose Light stretchers are staggered (a group of its own, so the
/// claims do not depend on other tests) renders the same bits every time and
/// keeps the time of the unstaggered deck: the two differ by far less than the
/// music, and a missing or doubled stretch would be a much larger difference.
#[test]
fn a_staggered_light_deck_is_repeatable_and_keeps_its_time() {
    let run = |staggered: bool| {
        let group = staggered.then(fades_stretch::StaggerGroup::new);
        let mut deck = started_deck(Engine::Light, RATE, false);
        deck.stagger_keylock(group.as_ref());
        deck.handle(Command::Seek { seconds: 2.0 });
        let mut layers = buffers(256);
        let mut heard = Vec::new();
        for b in 0..400 {
            deck.advance_keylock_clock(256);
            deck.process_layers(&mut views(&mut layers));
            if b >= 40 {
                heard.extend_from_slice(&layers[0]);
            }
        }
        heard
    };
    let (a, b, plain) = (run(true), run(true), run(false));
    assert_eq!(bits(&a), bits(&b), "staggering is repeatable");
    assert!(a.iter().any(|v| v.abs() > 0.05), "the layer is heard");
    let (mut signal, mut error) = (0.0f64, 0.0f64);
    for (x, y) in plain.iter().zip(&a) {
        signal += f64::from(*x).powi(2);
        error += f64::from(x - y).powi(2);
    }
    let snr = 10.0 * (signal / error.max(1e-30)).log10();
    assert!(
        snr > 20.0,
        "the staggered deck drifted in time: {snr:.1} dB"
    );
}

/// Per-block time of stem decks on Light, as a share of the 5.33 ms budget
/// (mean / p50 / p99 / p999 / max): `decks` decks started all at once (the
/// worst alignment) or `spread` blocks apart, without and with
/// `stagger_keylock`. Run alone, niced: `cargo test --release -p fades-deck
/// --test bit_exact -- --ignored --nocapture bench_light_spikes`.
#[test]
#[ignore = "a measurement, not a check"]
fn bench_light_spikes() {
    const BLOCK: usize = 256;
    let budget_ns = BLOCK as f64 / f64::from(RATE) * 1e9;
    for (decks_n, spread, jumps) in [
        (4usize, 0usize, false),
        (4, 53, false),
        (3, 53, false),
        (2, 53, false),
        (4, 53, true),
    ] {
        for stagger in [false, true] {
            let group = stagger.then(fades_stretch::StaggerGroup::new);
            let mut decks: Vec<Deck> = (0..decks_n)
                .map(|_| {
                    let mut deck = Deck::with_stems(RATE);
                    deck.stagger_keylock(group.as_ref());
                    deck.handle(Command::LoadStems(stems(RATE, 12, false)));
                    deck.handle(Command::SetKeylock(true));
                    deck.handle(Command::Seek { seconds: 1.0 });
                    deck
                })
                .collect();
            let mut layers = buffers(BLOCK);
            let mut times = Vec::new();
            for b in 0..1800 {
                decks[0].advance_keylock_clock(BLOCK);
                for (d, deck) in decks.iter_mut().enumerate() {
                    if b == 7 + d * spread {
                        deck.handle(Command::Play);
                    }
                    // A jump of one deck every 41 blocks, once all play.
                    if jumps && b > 300 && b % 41 == 0 && b / 41 % decks_n == d {
                        deck.handle(Command::Seek {
                            seconds: 2.0 + (b % 7) as f64,
                        });
                    }
                }
                let t = std::time::Instant::now();
                for deck in &mut decks {
                    deck.process_layers(&mut views(&mut layers));
                }
                if b >= 300 {
                    times.push(t.elapsed().as_nanos() as f64);
                }
            }
            times.sort_by(f64::total_cmp);
            let at = |q: f64| {
                100.0 * times[((times.len() as f64 * q) as usize).min(times.len() - 1)] / budget_ns
            };
            let mean = 100.0 * times.iter().sum::<f64>() / times.len() as f64 / budget_ns;
            println!(
                "Light, {decks_n} stem decks, starts {spread} blocks apart, jumps {jumps}, stagger {stagger}: mean {mean:.1} p50 {:.1} p99 {:.1} p999 {:.1} max {:.1} % of {:.2} ms",
                at(0.5),
                at(0.99),
                at(0.999),
                at(1.0),
                budget_ns / 1e6
            );
        }
    }
}
