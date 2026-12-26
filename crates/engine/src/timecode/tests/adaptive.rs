//! An adaptive deck: cues, jumps and loops made in the app stay, and the
//! needle put down next counts from where the deck is.

use super::*;

/// The track's length in the rig, in seconds.
const TRACK_S: f64 = 120.0;

fn adaptive() -> DeckTimecode {
    DeckTimecode {
        mode: Mode::Absolute,
        needle: NeedleMap::Adaptive,
        lost: LostSignal::Stop,
        ..DeckTimecode::default()
    }
}

/// The side's playable length, in seconds.
fn side_s() -> f64 {
    let def = FORMAT.definition();
    f64::from(def.safe) / f64::from(def.resolution)
}

/// A rig whose record has its whole side (`Rig`'s own ends at 200 s).
fn whole_side() -> Rig {
    let mut rig = Rig::new(adaptive());
    rig.generator = Generator::new(FORMAT, 0, FORMAT.definition().length - 1);
    rig
}

/// Lifts the needle and puts it down at `record_s` of the side.
fn put_down(rig: &mut Rig, record_s: f64) {
    rig.lift(0.6);
    rig.cycles = record_s * f64::from(FORMAT.definition().resolution);
    rig.play(0.3, |_| 1.0);
}

fn seek(rig: &mut Rig, seconds: f64) {
    rig.controller
        .send(Command::Deck(0, DeckCommand::Seek { seconds }))
        .unwrap();
}

#[test]
fn a_jump_made_in_the_app_stays_on_an_adaptive_deck() {
    for synced in [false, true] {
        let mut rig = Rig::new(adaptive());
        if synced {
            synced_alone(&mut rig);
        }
        rig.play(2.0, |_| 1.0);
        seek(&mut rig, 90.0);
        rig.play(2.0, |_| 1.0);
        // Lining up with the clock may move a synced deck by up to a bar.
        let slack = if synced { 2.0 } else { 0.1 };
        let off = rig.position() - 92.0;
        assert!(off.abs() < slack, "synced {synced}: off by {off:.3} s");
        assert_eq!(rig.timecode().mode, Mode::Absolute);
    }
}

#[test]
fn the_needle_after_a_jump_counts_from_the_playhead_and_reaches_both_ends() {
    let mut rig = whole_side();
    rig.play(2.0, |_| 1.0);
    seek(&mut rig, 90.0);
    rig.play(1.0, |_| 1.0);
    // Back in the groove it left: the deck plays on from where it was.
    let (groove, playhead) = (rig.timecode().record_s.unwrap(), rig.position());
    put_down(&mut rig, groove + 0.2);
    let off = rig.position() - playhead;
    assert!((0.0..0.8).contains(&off), "the same groove: {off:.3} s on");
    // Further in, the deck goes on; further out, back.
    let before = rig.position();
    let in_by = rig.timecode().record_s.unwrap() + 60.0;
    put_down(&mut rig, in_by);
    assert!(rig.position() > before + 1.0, "{} on", rig.position());
    let before = rig.position();
    let out_by = rig.timecode().record_s.unwrap() - 60.0;
    put_down(&mut rig, out_by);
    assert!(rig.position() < before - 10.0, "{} back", rig.position());
    // The side's start and end are the track's.
    seek(&mut rig, 60.0);
    rig.play(0.5, |_| 1.0);
    put_down(&mut rig, 1.0);
    assert!(rig.position() < 1.0, "the start: {}", rig.position());
    seek(&mut rig, 60.0);
    rig.play(0.5, |_| 1.0);
    put_down(&mut rig, side_s() - 5.0);
    assert!(
        rig.position() > TRACK_S - 2.0,
        "the end: {}",
        rig.position()
    );
}

#[test]
fn a_loop_holds_an_adaptive_deck_while_the_record_plays_on() {
    let mut rig = Rig::new(adaptive());
    rig.play(2.0, |_| 1.0);
    let start_s = rig.position() + 0.1;
    let range = fades_deck::LoopRange {
        start_s,
        end_s: start_s + 1.0,
        active: true,
    };
    rig.controller
        .send(Command::Deck(0, DeckCommand::SetLoop(Some(range))))
        .unwrap();
    for _ in 0..8 {
        rig.play(0.5, |_| 1.0);
        let at = rig.position();
        assert!(
            (start_s - 0.2..start_s + 1.1).contains(&at),
            "{at} left the loop at {start_s}"
        );
    }
    assert!(rig.controller.state().decks[0].loop_active);
}

#[test]
fn near_the_label_an_adaptive_deck_is_moved_by_a_lift_only() {
    // The needle runs into the end of the side while the deck is in the
    // middle of the track, and hops back out of it: the deck plays on.
    let mut rig = whole_side();
    let resolution = f64::from(FORMAT.definition().resolution);
    rig.cycles = (side_s() - 3.0) * resolution;
    rig.play(1.0, |_| 1.0);
    seek(&mut rig, 40.0);
    rig.play(4.0, |_| 1.0);
    assert!(rig.timecode().past_safe, "{:?}", rig.timecode());
    rig.cycles = (side_s() - 1.5) * resolution;
    rig.play(1.0, |_| 1.0);
    let off = rig.position() - 45.0;
    assert!(off.abs() < 0.2, "off by {off:.3} s");
    // Lifted and put down at the start: the start of the track.
    put_down(&mut rig, 1.0);
    assert!(rig.position() < 1.0, "{}", rig.position());
}

/// The User, 2026-12-26: a cue touched on a new track before its record has
/// turned is where the deck starts; the needle does not take it back.
#[test]
fn a_cue_touched_before_the_record_first_turns_is_kept() {
    for touched in [false, true] {
        let mut rig = whole_side();
        rig.play(0.5, |_| 0.0);
        if touched {
            seek(&mut rig, 30.0);
        }
        rig.play(0.5, |_| 0.0);
        rig.play(1.0, spin_up);
        let at = rig.position();
        assert_eq!(
            (30.0..31.1).contains(&at),
            touched,
            "touched {touched}: at {at}"
        );
        if touched {
            // The needle lifted and put down further on still moves it.
            let (from, record) = (rig.position(), rig.timecode().record_s.unwrap());
            put_down(&mut rig, record + 120.0);
            let moved = rig.position() - from;
            assert!(moved > 5.0, "moved {moved} s");
        }
    }
    // A track loaded after that starts at the needle again.
    let mut rig = whole_side();
    seek(&mut rig, 30.0);
    rig.play(1.0, spin_up);
    let samples = vec![0.1; 2 * RATE as usize * TRACK_S as usize];
    let track = Arc::new(Track::from_stereo(RATE, samples));
    rig.controller
        .send(Command::Deck(0, DeckCommand::Load(track)))
        .unwrap();
    rig.play(1.0, |_| 1.0);
    let (at, record) = (rig.position(), rig.timecode().record_s.unwrap());
    let want = TRACK_S * record / side_s();
    assert!(
        (at - want).abs() < 1.5,
        "at {at}, the needle's place {want}"
    );
}
