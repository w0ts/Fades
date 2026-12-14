use fades_engine::journal::MaterialKind;
use fades_engine::{DriveMove, MixerCommand};

use super::*;

fn at(frame: u64, event: SetEvent) -> Stamped {
    Stamped {
        frame,
        seq: frame,
        origin: Origin::Gesture,
        event,
        note: 0,
    }
}

fn fader(frame: u64, v: f32) -> Stamped {
    at(frame, SetEvent::Mixer(MixerCommand::Fader(0, v)))
}

fn xfade(frame: u64, v: f32) -> Stamped {
    at(frame, SetEvent::Mixer(MixerCommand::Crossfader(v)))
}

fn shown(stream: &[Stamped]) -> Vec<String> {
    stream
        .iter()
        .map(|m| format!("{} {:?}", m.frame, m.event))
        .collect()
}

fn range(key: Key, from: u64, to: u64, given_back: bool) -> KeyRange {
    KeyRange {
        key,
        from,
        to,
        given_back,
    }
}

#[test]
fn a_take_plays_what_it_holds_first_and_gives_the_sets_value_back() {
    let base = [
        fader(0, 1.0),
        xfade(0, 0.5),
        fader(100, 0.8),
        fader(300, 0.6),
    ];
    let take = Take {
        ranges: vec![range(Key::Fader(0), 100, 200, true)],
        moves: vec![fader(100, 0.2), fader(150, 0.1), xfade(150, 0.0)],
        ..Take::default()
    };
    let merged = overlay(&base, &take, &take.moves);
    assert_eq!(
        shown(&merged),
        [
            "0 Mixer(Fader(0, 1.0))",
            "0 Mixer(Crossfader(0.5))",
            "100 Mixer(Fader(0, 0.2))",
            "150 Mixer(Fader(0, 0.1))",
            // Given back: the set's value at 200 is the one it set at 100.
            "200 Mixer(Fader(0, 0.8))",
            "300 Mixer(Fader(0, 0.6))",
        ],
        "the take's crossfader move is not its own: left out"
    );
}

#[test]
fn the_newest_take_wins_and_a_muted_one_plays_nothing() {
    let base = [fader(0, 1.0), fader(500, 0.9)];
    let old = Take {
        id: 1,
        ranges: vec![range(Key::Fader(0), 100, 400, false)],
        moves: vec![fader(100, 0.3), fader(250, 0.35)],
        ..Take::default()
    };
    let new = Take {
        id: 2,
        ranges: vec![range(Key::Fader(0), 200, 300, false)],
        moves: vec![fader(200, 0.7)],
        ..Take::default()
    };
    let (merged, _) = merge(&base, &[], &[old.clone(), new.clone()]);
    assert_eq!(
        shown(&merged),
        [
            "0 Mixer(Fader(0, 1.0))",
            "100 Mixer(Fader(0, 0.3))",
            "200 Mixer(Fader(0, 0.7))",
            "500 Mixer(Fader(0, 0.9))",
        ]
    );
    let muted = Take { muted: true, ..new };
    let (merged, _) = merge(&base, &[], &[old, muted]);
    assert_eq!(merged.len(), 4);
    assert_eq!(merged[2].frame, 250);
}

#[test]
fn the_crossfader_given_back_gets_its_position_and_its_curve() {
    let base = [
        xfade(0, 0.5),
        at(0, SetEvent::Mixer(MixerCommand::CrossfaderCurve(0.0))),
        fader(10, 0.4),
    ];
    assert_eq!(
        shown(&resend(&base, Key::Crossfader, 50)),
        [
            "50 Mixer(Crossfader(0.5))",
            "50 Mixer(CrossfaderCurve(0.0))"
        ]
    );
}

#[test]
fn an_fx_unit_given_back_gets_each_of_its_parts_back_in_order() {
    use fades_engine::EffectKind;
    let base = [
        at(
            0,
            SetEvent::Fx(FxEvent::SetEffect {
                unit: 1,
                slot: 0,
                kind: EffectKind::Delay,
            }),
        ),
        at(10, SetEvent::Fx(FxEvent::SetAmount(1, 0, 0.3))),
        at(20, SetEvent::Fx(FxEvent::SetAmount(1, 0, 0.4))),
        at(30, SetEvent::Fx(FxEvent::SetOn(1, true))),
        at(40, SetEvent::Fx(FxEvent::SetOn(2, true))),
    ];
    let back = resend(&base, Key::FxUnit(1), 100);
    assert_eq!(
        shown(&back),
        [
            "100 Fx(SetEffect { unit: 1, slot: 0, kind: Delay })",
            "100 Fx(SetAmount(1, 0, 0.4))",
            "100 Fx(SetOn(1, true))",
        ]
    );
    assert!(
        resend(&base, Key::Deck(0), 100).is_empty(),
        "a deck waits for its load"
    );
}

fn load(frame: u64, deck: usize) -> Timed {
    Timed {
        frame,
        step: Step::Load {
            deck,
            index: 0,
            stems: false,
        },
    }
}

#[test]
fn an_overdub_becomes_a_take_its_deck_ending_at_the_next_load() {
    let steps = [load(0, 0), load(5_000, 0)];
    // The recorder started 1000 frames into the set.
    let moves = [
        at(100, SetEvent::Take(Key::Fader(1))),
        at(100, SetEvent::Mixer(MixerCommand::Fader(1, 0.5))),
        at(200, SetEvent::Take(Key::Deck(0))),
        at(200, SetEvent::Deck(0, fades_engine::DeckCommand::Play)),
        at(300, SetEvent::Mixer(MixerCommand::Crossfader(0.2))),
        at(800, SetEvent::GiveBack(Key::Fader(1))),
        at(800, SetEvent::Mixer(MixerCommand::Fader(1, 0.9))),
        at(4_500, SetEvent::Deck(0, fades_engine::DeckCommand::Pause)),
    ];
    let take = take_from(&moves, &[], 1_000, &steps, 9_000).unwrap();
    assert_eq!(
        take.ranges,
        [
            range(Key::Fader(1), 1_100, 1_800, true),
            range(Key::Deck(0), 1_200, 5_000, false),
        ]
    );
    assert_eq!(
        shown(&take.moves),
        ["1100 Mixer(Fader(1, 0.5))", "1200 Deck(0, Play)",],
        "the crossfader was never taken; the resend is not the take's; the pause came after the load"
    );
    assert!(
        take_from(&moves[4..5], &[], 0, &steps, 9_000).is_none(),
        "nothing taken"
    );
}

#[test]
fn a_deck_taken_by_its_record_starts_at_its_first_drive() {
    let steps = [load(0, 2)];
    let drive = |frame| at(frame, SetEvent::Drive(2, DriveMove::default()));
    let outside = [drive(512), drive(768)];
    let take = take_from(&[], &outside, 0, &steps, 2_000).unwrap();
    assert_eq!(take.ranges, [range(Key::Deck(2), 512, 2_000, false)]);
    assert_eq!(take.outside.len(), 2);
}

#[test]
fn a_take_reads_back_from_its_events_file() {
    let take = Take {
        id: 3,
        ranges: vec![range(Key::Eq(1, fades_engine::Band::High), 10, 20, true)],
        moves: vec![at(
            10,
            SetEvent::Mixer(MixerCommand::Eq(1, fades_engine::Band::High, 0.2)),
        )],
        outside: vec![at(12, SetEvent::Material(0, MaterialKind::Load))],
        ..Take::default()
    };
    let back = Take::decode(3, &take.encode());
    assert_eq!(back.ranges, take.ranges);
    assert_eq!(shown(&back.moves), shown(&take.moves));
    assert_eq!(shown(&back.outside), shown(&take.outside));
}
