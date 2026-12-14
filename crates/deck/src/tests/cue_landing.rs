//! A cue press kept as where it landed plays the same on a deck holding
//! other cues.

use super::*;

fn point(start_s: f64, loop_s: Option<f64>) -> HotcuePoint {
    HotcuePoint {
        start_s,
        kind: if loop_s.is_some() {
            CueKind::Loop
        } else {
            CueKind::Cue
        },
        loop_s,
    }
}

/// Two decks alike but for their hotcues: `press` on the first, and the
/// landing it reads carried out on the second, leave both alike.
fn lands_alike(press: &[Command], other: [Option<HotcuePoint>; HOTCUES]) -> Vec<CueMove> {
    let mut hotcues = [None; HOTCUES];
    hotcues[0] = Some(point(2.5, None));
    hotcues[1] = Some(point(4.0, Some(0.5)));
    let mut a = loaded();
    let mut b = loaded();
    a.handle(Command::SetHotcues(hotcues, 0));
    b.handle(Command::SetHotcues(other, 0));
    for d in [&mut a, &mut b] {
        d.handle(Command::Play);
        run(d, 700);
    }
    let mut moves = Vec::new();
    for c in press {
        let landing = a.landing(c).expect("a cue press lands");
        moves.push(landing.what);
        a.handle(c.clone());
        b.handle(Command::Landed(landing));
        let (x, y) = (run(&mut a, 300), run(&mut b, 300));
        assert_eq!(x, y, "after {c:?}");
    }
    let (sa, sb) = (a.state(), b.state());
    assert_eq!(sa.position_s.to_bits(), sb.position_s.to_bits());
    assert_eq!(sa.cue_s.to_bits(), sb.cue_s.to_bits());
    assert_eq!(sa.loop_start_s, sb.loop_start_s);
    assert_eq!(sa.loop_end_s, sb.loop_end_s);
    assert_eq!(sa.playing, sb.playing);
    moves
}

#[test]
fn hotcue_presses_land_alike_whatever_cues_the_deck_holds() {
    let presses = [
        Command::Hotcue(0),
        Command::Hotcue(5),
        Command::Hotcue(1),
        Command::Hotcue(5),
    ];
    let moved = [Some(point(7.0, None)); HOTCUES];
    assert_eq!(
        lands_alike(&presses, moved),
        [
            CueMove::HotcueJump(0),
            CueMove::HotcueSet(5),
            CueMove::HotcueJump(1),
            CueMove::HotcueJump(5),
        ]
    );
    lands_alike(&presses, [None; HOTCUES]);
}

#[test]
fn cue_and_cup_land_alike_whatever_cue_point_the_deck_holds() {
    let presses = [
        Command::CueDown,
        Command::CueUp,
        Command::CueDown,
        Command::CupDown,
        Command::CupUp,
    ];
    let moves = lands_alike(&presses, [None; HOTCUES]);
    assert_eq!(moves[0], CueMove::CueDown);
    assert_eq!(moves[4], CueMove::CupUp);
}

#[test]
fn only_cue_presses_on_a_loaded_deck_land() {
    let deck = loaded();
    assert!(deck.landing(&Command::Play).is_none());
    assert!(deck.landing(&Command::Hotcue(HOTCUES)).is_none());
    assert!(Deck::new(RATE).landing(&Command::Hotcue(0)).is_none());
    let set = deck.landing(&Command::Hotcue(3)).unwrap();
    assert_eq!(set.rate, RATE);
    assert_eq!(set.what, CueMove::HotcueSet(3));
}

#[test]
fn a_landing_at_another_rate_is_the_same_time_in_the_track() {
    let mut deck = loaded();
    deck.handle(Command::Landed(CueLanding {
        what: CueMove::HotcueSet(2),
        frame: 6_000.0,
        rate: 2 * RATE,
        kind: CueKind::Cue,
        loop_frames: None,
    }));
    assert_eq!(deck.state().hotcues[2].unwrap().start_s, 3.0);
}
