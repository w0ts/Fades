//! Reverse on and off while playing: what played fades out under what
//! plays next over a declick time, with no silence and no click, with and
//! without keylock, for a track and for stems, in a loop and with slip.

use super::*;
use crate::tests::keylock;

const RATE: u32 = 48_000;
const BLOCK: usize = 512;
const HZ: f32 = 440.0;
const LEVEL: f32 = 0.5;

/// A tone of `LEVEL` at `HZ`, `parts` layers adding up to it.
fn tone(parts: usize) -> Track {
    let level = LEVEL / parts as f32;
    let samples = (0..RATE as usize * 20)
        .flat_map(|i| {
            let v = (i as f32 * HZ * std::f32::consts::TAU / RATE as f32).sin() * level;
            [v, v]
        })
        .collect();
    Track::from_stereo(RATE, samples)
}

#[derive(Debug, Clone, Copy)]
struct Case {
    engine: Option<KeylockEngine>,
    tempo: f64,
    stems: bool,
    looping: bool,
    slip: bool,
}

fn deck(case: Case) -> Deck {
    let mut deck = if case.stems {
        let mut deck = Deck::with_stems(RATE);
        deck.handle(Command::LoadStems(Arc::new(Stems([
            tone(STEMS),
            tone(STEMS),
            tone(STEMS),
            tone(STEMS),
        ]))));
        deck
    } else {
        let mut deck = Deck::new(RATE);
        deck.handle(Command::Load(Arc::new(tone(1))));
        deck
    };
    if let Some(engine) = case.engine {
        deck.set_keylock_engine(keylock(&deck, engine));
        deck.handle(Command::SetKeylock(true));
    }
    deck.handle(Command::SetTempo(case.tempo));
    deck.handle(Command::SetSlip(case.slip));
    deck.handle(Command::Seek { seconds: 5.0 });
    deck.handle(Command::Play);
    deck
}

/// `blocks` audio blocks: the left channel.
fn render(deck: &mut Deck, blocks: usize) -> Vec<f32> {
    let mut left = Vec::with_capacity(blocks * BLOCK);
    let mut out = vec![0.0; 2 * BLOCK];
    for _ in 0..blocks {
        deck.process(&mut out);
        left.extend(out.chunks(2).map(|f| f[0]));
    }
    left
}

fn max_step(x: &[f32]) -> f32 {
    x.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

/// The largest second difference: a corner (the slope turning at once)
/// clicks even when the samples join.
fn max_bend(x: &[f32]) -> f32 {
    x.windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0, f32::max)
}

/// The peak over each window of one period: the tone's level frame by
/// frame.
fn levels(x: &[f32]) -> impl Iterator<Item = f32> + '_ {
    let period = (RATE as f32 / HZ).ceil() as usize + 1;
    x.windows(period)
        .map(|w| w.iter().fold(0.0f32, |a, b| a.max(b.abs())))
}

/// The longest run of frames whose level stays under 20 % of the tone's,
/// in ms.
fn quiet_ms(x: &[f32]) -> f64 {
    let longest = levels(x)
        .fold((0usize, 0usize), |(run, longest), peak| {
            let run = if peak < 0.2 * LEVEL { run + 1 } else { 0 };
            (run, longest.max(run))
        })
        .1;
    longest as f64 * 1000.0 / f64::from(RATE)
}

/// What a switch sounds like: the longest quiet (ms), the lowest level
/// (share of the tone's), and the largest step and bend over those of the
/// steady tone.
#[derive(Debug, Clone, Copy)]
struct Heard {
    quiet_ms: f64,
    dip: f32,
    step: f32,
    bend: f32,
}

fn heard(steady: &[f32], around: &[f32]) -> Heard {
    Heard {
        quiet_ms: quiet_ms(around),
        dip: levels(around).fold(f32::MAX, f32::min) / LEVEL,
        step: max_step(around) / max_step(steady),
        bend: max_bend(around) / max_bend(steady),
    }
}

/// The deck's sound from 10 ms before reverse goes on to 150 ms after, and
/// from 10 ms before it goes off to 150 ms after (a keylock's latency and
/// the later stems' starts included).
fn around_switches(case: Case) -> (Heard, Heard) {
    let mut deck = deck(case);
    let steady = render(&mut deck, 94);
    let mut before = steady.clone();
    if case.looping {
        deck.handle(Command::AutoLoop { beats: 4.0 });
        before = render(&mut deck, 10);
    }
    deck.handle(Command::Reverse(true));
    let on = render(&mut deck, 30);
    deck.handle(Command::Reverse(false));
    let off = render(&mut deck, 30);
    let window = |before: &[f32], after: &[f32]| {
        let mut around = before[before.len() - 480..].to_vec();
        around.extend(&after[..7_200]);
        around
    };
    let steady_part = &steady[steady.len() / 2..];
    let on_around = window(&before, &on);
    let off_around = window(&on, &off);
    (
        heard(steady_part, &on_around),
        heard(steady_part, &off_around),
    )
}

fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for engine in [None, Some(KeylockEngine::Light), Some(KeylockEngine::Fine)] {
        for tempo in [1.0, 1.03] {
            for stems in [false, true] {
                for (looping, slip) in [(false, false), (true, false), (true, true)] {
                    cases.push(Case {
                        engine,
                        tempo,
                        stems,
                        looping,
                        slip,
                    });
                }
            }
        }
    }
    cases
}

/// Before the fade: without keylock the direction turned at one sample (a
/// corner, bends of 8 to 17 times the tone's); leaving reverse with keylock
/// faded twice (dips to a third), and on Fine stems went silent for 8 ms
/// while the later stems waited for their start.
#[test]
fn reverse_on_and_off_neither_clicks_nor_drops_out() {
    for case in cases() {
        let (on, off) = around_switches(case);
        for (switch, heard) in [("on", on), ("off", off)] {
            let what = format!("{case:?} {switch}: {heard:?}");
            assert!(heard.quiet_ms < 1.0, "{what}: silent");
            // Out of phase (the other direction, a stretch restarted), the
            // two sounds partly cancel mid-fade.
            assert!(heard.dip > 0.5, "{what}: drops out");
            assert!(heard.step < 1.4, "{what}: steps");
            assert!(heard.bend < 4.0, "{what}: clicks");
        }
    }
}

/// The fade lasts a declick time, and leaving reverse lands where the
/// track would be under that one fade, in the first block after the
/// command.
#[test]
fn the_reverse_fade_is_one_declick_time() {
    for engine in [None, Some(KeylockEngine::Fine)] {
        let mut deck = deck(Case {
            engine,
            tempo: 1.0,
            stems: true,
            looping: false,
            slip: false,
        });
        render(&mut deck, 20);
        let fade = deck.tail[0].len();
        assert!(fade as f64 / f64::from(RATE) <= DECLICK_S + 1e-3);
        for on in [true, false] {
            deck.handle(Command::Reverse(on));
            assert_eq!(deck.tail_left, 0, "nothing rendered while handled");
            let mut out = vec![0.0; 2 * 64];
            deck.process(&mut out);
            let what = format!("{engine:?} reverse {on}");
            assert_eq!(deck.tail_left, fade - 64, "{what}: fades");
            assert!(deck.pending.is_none(), "{what}: landed under the fade");
            render(&mut deck, 20);
        }
        assert!(!deck.state().reverse);
    }
}

/// A hash of every sample's bits.
fn bits_hash(x: &[f32]) -> u64 {
    x.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, s| {
        (h ^ u64::from(s.to_bits())).wrapping_mul(0x0100_0000_01b3)
    })
}

/// What a deck that never reverses played before reverse learned to fade, on
/// macOS arm64. Light's arithmetic is optimised in every build (the
/// workspace's profile), so it rounds the same in debug. Fine stems start
/// every layer together, as the track does: four quarters of the tone sound
/// as the tone (they started by steps after a jump or a let-go before).
const NEVER_REVERSES_MACOS_ARM64: [u64; 6] = [
    0x156b_5525_34e6_55c8,
    0x156b_5525_34e6_55c8,
    0xb361_3e98_8ade_aae3,
    0x36cd_7f02_437a_20f4,
    0x64c3_1df3_c74e_b72d,
    0x64c3_1df3_c74e_b72d,
];

/// The same on Windows `x86_64` (its compiler and maths library round
/// differently).
const NEVER_REVERSES_WINDOWS_X86_64: [u64; 6] = [
    0xf374_1a08_5218_b490,
    0xf374_1a08_5218_b490,
    0x0764_5125_b014_63f1,
    0x8794_e86e_4723_8619,
    0x1251_80e5_91cf_ec81,
    0x1251_80e5_91cf_ec81,
];

/// The hashes this platform keeps. Linux has none: it gives other bits on
/// other machines, so there a second render must give the same bits.
fn never_reverses_golden() -> Option<[u64; 6]> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some(NEVER_REVERSES_MACOS_ARM64)
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some(NEVER_REVERSES_WINDOWS_X86_64)
    } else {
        None
    }
}

/// A deck that never reverses plays exactly what it played before reverse
/// learned to fade: jumps, loops, a scratch, keylock on both engines.
#[test]
fn a_deck_that_never_reverses_sounds_as_before() {
    let hashes = never_reverses();
    match never_reverses_golden() {
        Some(golden) => assert_eq!(hashes, golden),
        None => assert_eq!(hashes, never_reverses(), "a second render gives other bits"),
    }
}

/// The hash of each case of `a_deck_that_never_reverses_sounds_as_before`.
fn never_reverses() -> Vec<u64> {
    let mut hashes = Vec::new();
    for engine in [None, Some(KeylockEngine::Light), Some(KeylockEngine::Fine)] {
        for stems in [false, true] {
            let mut deck = deck(Case {
                engine,
                tempo: 1.03,
                stems,
                looping: false,
                slip: true,
            });
            let mut out = render(&mut deck, 20);
            let script = [
                Command::BeatJump {
                    beats: 1.0,
                    stay_in_loop: false,
                },
                Command::AutoLoop { beats: 0.5 },
                Command::LoopToggle,
                Command::ScratchStart,
                Command::ScratchMove(-0.05),
                Command::ScratchEnd,
                Command::Nudge(0.01),
                Command::SetTempo(0.97),
                Command::Pause,
                Command::Play,
            ];
            for command in script {
                deck.handle(command);
                out.extend(render(&mut deck, 6));
            }
            hashes.push(bits_hash(&out));
        }
    }
    hashes
}
