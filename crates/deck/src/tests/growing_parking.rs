//! A deck whose stems are being separated parks the layers its cross-fade
//! silences (`parking::growing_unheard`): the stems while none is ready,
//! the mix once the stems have taken over. Nothing heard changes: the
//! level holds through the cross-fades both ways, with each keylock.

use super::*;
use crate::tests::keylock;

const RATE: u32 = 48_000;
const HZ: f32 = 440.0;
const LEVEL: f32 = 0.5;
/// Frames per window when the level is measured.
const WINDOW: usize = 256;

/// `frames` of a tone at `level`, interleaved stereo.
fn tone(frames: usize, level: f32) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let v = (i as f32 * HZ * std::f32::consts::TAU / RATE as f32).sin() * level;
            [v, v]
        })
        .collect()
}

/// A mix of `blocks` growing blocks; its four stems, once published, are
/// the same tone at a quarter of the level each, so they add up to the mix.
fn growing(blocks: usize) -> Arc<GrowingStems> {
    let mix = Track::from_stereo(RATE, tone(blocks * growing::BLOCK, LEVEL));
    Arc::new(GrowingStems::new(Arc::new(mix)))
}

fn publish(g: &GrowingStems, b: usize) {
    let frames = g.block_frames(b);
    let whole = tone(frames.end, LEVEL / STEMS as f32);
    let stem = || whole[2 * frames.start..].to_vec().into_boxed_slice();
    assert!(g.publish(b, Arc::new(StemBlock::new(std::array::from_fn(|_| stem())))));
}

fn deck(g: &Arc<GrowingStems>, engine: Option<KeylockEngine>) -> Deck {
    let mut deck = Deck::with_stems(RATE);
    deck.handle(Command::Load(Arc::clone(g.mix_arc())));
    if let Some(engine) = engine {
        deck.set_keylock_engine(keylock(&deck, engine));
        deck.handle(Command::SetKeylock(true));
    }
    assert!(deck.handle(Command::Grow(Arc::clone(g))).is_some());
    deck
}

/// The level (RMS of the left channel) of each window of `frames` frames.
fn levels(deck: &mut Deck, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; 2 * frames];
    let mut done = 0;
    while done < frames {
        let n = WINDOW.min(frames - done);
        deck.process(&mut out[2 * done..2 * (done + n)]);
        done += n;
    }
    out.chunks(2 * WINDOW)
        .map(|w| {
            let sum: f32 = w.iter().step_by(2).map(|s| s * s).sum();
            (sum / (w.len() / 2) as f32).sqrt()
        })
        .collect()
}

const ENGINES: [Option<KeylockEngine>; 3] =
    [None, Some(KeylockEngine::Light), Some(KeylockEngine::Fine)];

/// The level of the tone, give or take what a stretcher makes of it.
fn steady(level: f32, what: &str) {
    let want = LEVEL / std::f32::consts::SQRT_2;
    assert!(
        (level - want).abs() < 0.12 * want,
        "{what}: level {level}, want {want}"
    );
}

#[test]
fn while_no_stem_is_ready_only_the_mix_is_rendered() {
    for engine in ENGINES {
        let g = growing(3);
        let mut deck = deck(&g, engine);
        deck.handle(Command::Play);
        let heard = levels(&mut deck, 24_000);
        assert!(!deck.parked[0], "{engine:?}: the mix plays");
        assert!(deck.parked[1..=STEMS].iter().all(|&p| p), "{engine:?}");
        steady(*heard.last().unwrap(), &format!("{engine:?}"));
    }
}

#[test]
fn once_the_stems_took_over_the_mix_is_not_rendered() {
    for engine in ENGINES {
        let g = growing(3);
        let mut deck = deck(&g, engine);
        deck.handle(Command::Play);
        levels(&mut deck, 4_800);
        publish(&g, 0);
        let heard = levels(&mut deck, 24_000);
        assert!(deck.parked[0], "{engine:?}: the mix is parked");
        assert!(!deck.parked[1..=STEMS].iter().any(|&p| p), "{engine:?}");
        assert!((deck.stem_share - 1.0).abs() < f32::EPSILON);
        steady(*heard.last().unwrap(), &format!("{engine:?}"));
        // Through the cross-fade the tone holds its level: no gap while
        // the stems come back.
        for (i, &level) in heard.iter().enumerate().skip(2) {
            steady(level, &format!("{engine:?}, window {i}"));
        }
    }
}

#[test]
fn the_mix_comes_back_before_the_stems_run_out() {
    for engine in ENGINES {
        let g = growing(3);
        publish(&g, 0);
        let mut deck = deck(&g, engine);
        let lead = 48_000;
        deck.handle(Command::Seek {
            seconds: (growing::BLOCK - lead) as f64 / f64::from(RATE),
        });
        deck.handle(Command::Play);
        let before = levels(&mut deck, lead / 2);
        assert!(
            deck.parked[0],
            "{engine:?}: stems only, well before the edge"
        );
        let heard = levels(&mut deck, lead);
        assert!(
            !deck.parked[0] && deck.parked[1],
            "{engine:?}: the mix only"
        );
        for (i, &level) in before.iter().chain(&heard).enumerate().skip(4) {
            steady(level, &format!("{engine:?}, window {i}"));
        }
    }
}

#[test]
fn a_jump_out_of_the_stems_plays_the_mix_at_the_new_place() {
    for engine in ENGINES {
        let g = growing(3);
        publish(&g, 0);
        let mut deck = deck(&g, engine);
        deck.handle(Command::Play);
        levels(&mut deck, 24_000);
        assert!(deck.parked[0], "{engine:?}");
        deck.handle(Command::Seek {
            seconds: 2.5 * growing::BLOCK as f64 / f64::from(RATE),
        });
        let heard = levels(&mut deck, 24_000);
        assert!(!deck.parked[0] && deck.parked[1], "{engine:?}");
        steady(*heard.last().unwrap(), &format!("{engine:?}"));
    }
}

#[test]
fn stems_arriving_come_back_together_with_the_mix_playing() {
    for engine in [KeylockEngine::Light, KeylockEngine::Fine] {
        let g = growing(3);
        let mut deck = deck(&g, Some(engine));
        deck.handle(Command::Play);
        levels(&mut deck, 4 * WINDOW);
        publish(&g, 0);
        publish(&g, 1);
        let mut heard = Vec::new();
        let mut back = None;
        for window in 0..RATE as usize / WINDOW {
            heard.extend(levels(&mut deck, WINDOW));
            let parked = &deck.parked[1..=STEMS];
            assert!(
                parked.iter().all(|&p| p) || parked.iter().all(|&p| !p),
                "{engine:?}: the four together"
            );
            if back.is_none() && !parked[0] {
                back = Some(window);
            }
        }
        assert_eq!(back, Some(0), "{engine:?}: in place, at once");
        assert!(deck.parked[0], "{engine:?}: the stems took over");
        for (i, &level) in heard.iter().enumerate().skip(16) {
            steady(level, &format!("{engine:?} window {i}"));
        }
    }
}
