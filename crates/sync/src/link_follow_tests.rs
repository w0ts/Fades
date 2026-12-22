//! Link on, the session's phase read with the jitter of the audio
//! callback, and only an Overbridge box playing that is not the master
//! (it follows the clock): the clock never steps by more than a box's
//! nudge, so the box never starts its pattern again.

use fades_deck::Deck;

use super::*;

const RATE: u32 = 44_100;
const BLOCK: usize = 320;
/// What a box takes as a nudge within its run (`fades_dn2::follow`).
const NUDGE_BEATS: f64 = 1.0 / 16.0;

/// A small, repeatable noise in −1 … 1.
fn noise(state: &mut u64) -> f64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
}

/// 60 s at 120 BPM with Link on and no master. The session runs at the
/// clock's tempo, the audio clock `drift` faster than the host's; each
/// block reads the session's phase up to `jitter_s` off. Returns the
/// largest step of the clock past its count after the first pass (which
/// lines it up with the session), in beats, and how far the clock ends
/// from the session.
fn run(drift: f64, jitter_s: f64) -> (f64, f64) {
    let mut decks: [Deck; 4] = std::array::from_fn(|_| Deck::new(RATE));
    let box_lead = Lead {
        loaded: true,
        playing: true,
        bpm: DEFAULT_CLOCK_BPM,
        beat: 0.0,
        kind: LeadKind::Box { auto: false },
    };
    let leads = [None, None, None, Some(box_lead)];
    let mut sync = Sync::default();
    sync.handle(Command::SetAutoMaster(false));
    sync.handle(Command::SetLink(true));
    let block_s = BLOCK as f64 / f64::from(RATE);
    let beats_per_s = DEFAULT_CLOCK_BPM / 60.0;
    let mut seed = 7;
    let (mut worst, mut host_s) = (0.0f64, 0.0);
    for pass in 0..(60.0 / block_s) as usize {
        let heard = host_s + noise(&mut seed) * jitter_s;
        let phase = (heard * beats_per_s + 0.3).rem_euclid(1.0);
        let before = sync.state().clock_beat;
        sync.follow_link(phase);
        sync.update_with(&mut decks, &leads, &[true; MAX_DECKS], BLOCK, RATE);
        assert_eq!(sync.state().master, None, "the box is not the master");
        assert!(!sync.state().leading);
        let counted = block_s * sync.state().clock_bpm / 60.0;
        if pass > 0 {
            worst = worst.max((sync.state().clock_beat - before - counted).abs());
        }
        host_s += block_s / (1.0 + drift);
    }
    let session = host_s * beats_per_s + 0.3;
    (worst, wrap_phase(sync.state().clock_beat - session))
}

#[test]
fn with_a_jittery_session_phase_the_clock_never_steps_a_whole_beat() {
    let (worst, gap) = run(0.0, 0.002);
    assert!(worst < NUDGE_BEATS, "a step of {worst} beats");
    assert!(gap.abs() < 0.01, "the clock stays on the session: {gap}");
}

#[test]
fn an_audio_clock_running_fast_is_held_on_the_session_by_nudges() {
    let (worst, gap) = run(0.03, 0.002);
    assert!(worst < NUDGE_BEATS, "a step of {worst} beats");
    assert!(gap.abs() < 0.02, "{gap}");
}
