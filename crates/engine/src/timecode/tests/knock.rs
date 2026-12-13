//! Shocks to the turntable (a knock on the deck or the table) while the
//! record plays, and hands on the record: the deck plays on through the
//! one and follows the other at once.

use super::*;

/// A revolution of the record at 33 rpm, in cycles (1.8 s of code).
const REVOLUTION: f64 = 1.8 * 2000.0;

/// Seconds a block lasts.
const BLOCK_S: f64 = BLOCK as f64 / RATE as f64;

fn blocks(seconds: f64) -> usize {
    (seconds / BLOCK_S).round() as usize
}

/// A repeatable noise in -1..1.
pub(super) struct Noise(pub(super) u32);

impl Noise {
    pub(super) fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1 << 23) as f32 - 1.0
    }
}

/// What the deck did, block by block.
#[derive(Default)]
struct Trace {
    /// The deck's place and whether it was handled, after each block.
    blocks: Vec<(f64, bool)>,
}

impl Trace {
    fn see(&mut self, rig: &mut Rig) {
        let deck = rig.controller.state().decks[0];
        self.blocks.push((deck.position_s, deck.scratching));
    }

    /// The most the deck went back in a block.
    fn back_s(&self) -> f64 {
        self.blocks
            .windows(2)
            .map(|w| w[0].0 - w[1].0)
            .fold(0.0, f64::max)
    }

    fn handled(&self) -> bool {
        self.blocks.iter().any(|b| b.1)
    }

    fn moved_s(&self) -> f64 {
        self.blocks.last().unwrap().0 - self.blocks[0].0
    }

    /// The first block after `from` (an index) where the deck moved less
    /// than `under` (a speed) in a block, as seconds after `from`.
    fn slowed_after(&self, from: usize, under: f64) -> Option<f64> {
        self.blocks[from..]
            .windows(2)
            .position(|w| (w[1].0 - w[0].0) / BLOCK_S < under)
            .map(|i| (i + 1) as f64 * BLOCK_S)
    }
}

fn play(rig: &mut Rig, trace: &mut Trace, seconds: f64, pitch: impl Fn(f64) -> f64) {
    for i in 0..blocks(seconds) {
        rig.block(pitch(i as f64 * BLOCK_S), true);
        trace.see(rig);
    }
}

/// A knock while the platter turns on at normal speed: `shock_s` of loud
/// noise clipping the input (the needle banged), then `skate_s` of the
/// needle skating across grooves (the code read from a place that hops by
/// up to half a revolution every 2 ms, under noise) on its way to a groove
/// `grooves` revolutions on, where it lands.
fn knock(rig: &mut Rig, trace: &mut Trace, shock_s: f64, skate_s: f64, grooves: f64) {
    let mut noise = Noise(7);
    for _ in 0..blocks(shock_s) {
        rig.block_of(1.0, true, |_, _| {
            let l = (noise.next() * 3.0).clamp(-1.0, 1.0);
            (l, (noise.next() * 3.0).clamp(-1.0, 1.0))
        });
        trace.see(rig);
    }
    let skate = blocks(skate_s);
    let (mut sample, mut hop) = (0usize, 0.0);
    for b in 0..skate {
        let base = grooves * REVOLUTION * b as f64 / skate as f64;
        rig.block_of(1.0, true, |generator, cycles| {
            if sample.is_multiple_of(96) {
                hop = f64::from(noise.next()) * REVOLUTION / 2.0;
            }
            sample += 1;
            let (l, r) = generator.frame(cycles + base + hop);
            (l + noise.next() * 0.1, r + noise.next() * 0.1)
        });
        trace.see(rig);
    }
    rig.cycles += grooves * REVOLUTION;
}

#[test]
fn a_knock_on_the_turntable_leaves_a_playing_deck_playing() {
    // The User's recording: knocks shake the needle (the code stops
    // verifying for 0.05 to 0.5 s, the speeds read are noise) and one made
    // it skip five grooves on. The deck plays on at the platter's speed:
    // never handled, never back, no jump, in any mode.
    let mut failures = Vec::new();
    for mode in [Mode::Relative, Mode::Absolute] {
        for synced in [false, true] {
            for (shock_s, skate_s, grooves) in [(0.0, 0.15, 0.0), (0.04, 0.45, 5.0)] {
                let mut rig = Rig::new(DeckTimecode {
                    mode,
                    ..DeckTimecode::default()
                });
                if synced {
                    synced_alone(&mut rig);
                }
                rig.play(2.0, |_| 1.0);
                let jumps = rig.controller.state().decks[0].jumps;
                let mut trace = Trace::default();
                trace.see(&mut rig);
                knock(&mut rig, &mut trace, shock_s, skate_s, grooves);
                play(&mut rig, &mut trace, 1.0, |_| 1.0);
                let elapsed = (trace.blocks.len() - 1) as f64 * BLOCK_S;
                let lag = trace.moved_s() - elapsed;
                let jumped = rig.controller.state().decks[0].jumps - jumps;
                if trace.handled()
                    || trace.back_s() > 0.0
                    || lag.abs() > 0.02
                    || jumped > 0
                    || rig.timecode().mode != mode
                {
                    failures.push(format!(
                        "{mode:?} synced {synced} knock {shock_s}+{skate_s} s, {grooves} grooves: \
                         handled {}, back {:.4} s, lag {lag:.3} s, {jumped} jumps",
                        trace.handled(),
                        trace.back_s()
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_hand_on_a_playing_record_is_followed_at_once() {
    // A hand stopping the record, or pulling it back, within 30 ms: the
    // deck follows within 30 ms of the hand's start, as a knock's hold
    // never delays a hand (the code still reads while it slows).
    for (name, target) in [("stop", 0.0), ("back", -1.0)] {
        let mut rig = Rig::new(DeckTimecode::default());
        rig.play(2.0, |_| 1.0);
        let mut trace = Trace::default();
        trace.see(&mut rig);
        play(&mut rig, &mut trace, 0.3, |t| {
            1.0 + (target - 1.0) * (t / 0.03).min(1.0)
        });
        let slowed = trace.slowed_after(0, 0.5);
        assert!(
            slowed.is_some_and(|s| s <= 0.03),
            "{name}: the deck slowed under half speed after {slowed:?} s"
        );
        assert!(trace.handled(), "{name}: the hand holds the deck");
    }
}
