use super::*;

fn at(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

/// Presses of SHIFT, each (press, release) in ms; what each release did.
fn presses(times: &[(u64, u64)]) -> Vec<Release> {
    let t0 = Instant::now();
    let mut shift = DoubleShift::default();
    times
        .iter()
        .map(|&(down, up)| {
            shift.press(at(t0, down));
            shift.release(at(t0, up))
        })
        .collect()
}

use Release::{CloseSelector, Flip, Nothing};

#[test]
fn tap_tap_flips_and_a_third_tap_starts_again() {
    assert_eq!(presses(&[(0, 100), (250, 350)]), [Nothing, Flip]);
    assert_eq!(
        presses(&[(0, 100), (250, 350), (500, 600), (700, 800)]),
        [Nothing, Flip, Nothing, Flip]
    );
}

#[test]
fn slow_taps_and_a_held_first_press_do_nothing() {
    assert_eq!(presses(&[(0, 100), (401, 500)]), [Nothing, Nothing], "slow");
    assert_eq!(
        presses(&[(0, 100), (401, 500), (600, 700)]),
        [Nothing, Nothing, Flip],
        "the slow tap and the next make a pair"
    );
    assert_eq!(
        presses(&[(0, 900), (950, 1000)]),
        [Nothing, Nothing],
        "hold"
    );
}

#[test]
fn tap_then_hold_opens_the_selector_until_shift_is_let_go() {
    let t0 = Instant::now();
    let mut shift = DoubleShift::default();
    shift.press(t0);
    assert!(!shift.hold(), "a first press held: SHIFT");
    assert_eq!(shift.release(at(t0, 1100)), Nothing);
    shift.press(at(t0, 2000));
    shift.release(at(t0, 2100));
    shift.press(at(t0, 2200));
    assert!(shift.hold(), "a second press opens at once");
    shift.used();
    assert!(shift.is_open(), "a pad picking keeps it open");
    assert_eq!(shift.release(at(t0, 4000)), CloseSelector);
    assert!(!shift.is_open());
    shift.press(at(t0, 4100));
    assert!(!shift.hold(), "closing starts no pair");
}

#[test]
fn shift_with_a_pad_never_flips_or_opens() {
    let t0 = Instant::now();
    let mut shift = DoubleShift::default();
    shift.press(t0);
    shift.release(at(t0, 100));
    shift.press(at(t0, 200));
    shift.used();
    assert!(!shift.hold(), "SHIFT + pad: no selector");
    assert_eq!(shift.release(at(t0, 950)), Nothing);
    shift.press(at(t0, 1000));
    shift.release(at(t0, 1100));
    shift.press(at(t0, 1200));
    shift.used();
    assert_eq!(shift.release(at(t0, 1250)), Nothing, "a quick SHIFT + pad");
}

#[test]
fn a_flip_goes_between_the_banks_only_with_stems_and_back_from_the_other_modes() {
    use PadMode::*;
    let pads = |mode, upper| DeckPads { mode, upper };
    let stems = pads(HotcuesStems, false);
    assert_eq!(stems.flipped(true), pads(HotcuesStems, true));
    assert_eq!(stems.flipped(true).flipped(true), stems);
    assert_eq!(stems.flipped(false), stems, "no stems: eight cues, no flip");
    let eight = pads(Hotcues, false);
    assert_eq!(eight.flipped(true), eight, "hot cues 1–8: nothing");
    assert_eq!(eight.flipped(false), eight);
    assert_eq!(
        pads(HotcuesStems, true).flipped(false),
        stems,
        "flipped before the stems went: back to 1–4"
    );
    assert_eq!(pads(BeatJump, false).flipped(true), DeckPads::default());
    assert_eq!(pads(Loops, false).flipped(false), DeckPads::default());
    assert_eq!(pads(Freeze, false).flipped(true), DeckPads::default());
    assert_eq!(pads(Move, false).flipped(false), DeckPads::default());
    assert_eq!(pads(Hotcues, true).picked(Freeze), pads(Freeze, false));
    assert_eq!(pads(Hotcues, true).picked(Hotcues), pads(Hotcues, true));
    assert_eq!(pads(Hotcues, true).picked(Loops), pads(Loops, false));
    assert!(pads(Hotcues, true).pulses() && !pads(Hotcues, false).pulses());
}

#[test]
fn each_mode_gives_the_pads_their_jobs() {
    use PadMode::*;
    let pads = |mode, upper, stems| -> [Option<Action>; PADS] {
        std::array::from_fn(|p| DeckPads { mode, upper }.action(1, p, stems))
    };
    let stem = |stem| {
        Some(Action::Stem {
            deck: 1,
            stem,
            part: StemPart::Mute,
        })
    };
    let cue = |slot| Some(Action::Hotcue { deck: 1, slot });
    let low = pads(HotcuesStems, false, true);
    assert_eq!((low[0], low[3], low[4]), (cue(0), cue(3), stem(0)));
    let high = pads(HotcuesStems, true, true);
    assert_eq!((high[0], high[3], high[7]), (cue(4), cue(7), stem(3)));
    assert_eq!(pads(HotcuesStems, false, false)[4], cue(4));
    let swapped = pads(HotcuesStems, true, false);
    assert_eq!(
        (swapped[0], swapped[4], swapped[7]),
        (cue(4), cue(0), cue(3)),
        "without stems pads 5–8 take the four the colour pads do not show"
    );
    let all = pads(Hotcues, false, true);
    assert_eq!(
        (all[0], all[4], all[7]),
        (cue(0), cue(4), cue(7)),
        "no stems"
    );
    let jumps: Vec<f64> = pads(BeatJump, false, false)
        .iter()
        .map(|a| match a {
            Some(Action::BeatJump { deck: 1, beats }) => *beats,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(jumps, [-1.0, -2.0, -4.0, -8.0, 1.0, 2.0, 4.0, 8.0]);
    let loops: Vec<f64> = pads(Loops, false, false)
        .iter()
        .map(|a| match a {
            Some(Action::FastLoopSize { deck: 1, beats }) => *beats,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(loops, LOOP_BEATS);
    let slices = pads(Freeze, false, true);
    assert_eq!(
        slices,
        std::array::from_fn(|slot| Some(Action::Slice { deck: 1, slot })),
        "each pad plays its slice, stems or not"
    );
    let moves: Vec<f64> = pads(Move, false, true)
        .iter()
        .map(|a| match a {
            Some(Action::PadMove { deck: 1, beats }) => *beats,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(moves, crate::pad_modes::MOVE_BEATS);
}

#[test]
fn selector_and_mode_pads_light_in_the_mode_colours() {
    let picker: Vec<_> = (0..PADS)
        .map(|p| selector_light(p, PadMode::Loops))
        .collect();
    assert_eq!(
        picker[..4],
        [
            Some((colour::BLUE, false)),
            Some((colour::PURPLE, false)),
            Some((colour::YELLOW, false)),
            Some((colour::GREEN, true))
        ]
    );
    assert_eq!(picker[4], Some((colour::CYAN, false)), "pad 5: Freeze");
    assert_eq!(picker[5], Some((colour::ORANGE, false)), "pad 6: Move");
    assert!(picker[6..].iter().all(Option::is_none), "pads 7–8 dark");
    assert_eq!(
        selector_light(4, PadMode::Freeze),
        Some((colour::CYAN, true))
    );
    let mut deck = DeckFeedback::default();
    let loops = DeckPads {
        mode: PadMode::Loops,
        upper: false,
    };
    deck.loop_active = true;
    deck.loop_size = loop_size_index(4.0);
    let bright: Vec<bool> = (0..PADS)
        .map(|p| loops.light(p, &deck).expect("lit").1)
        .collect();
    assert_eq!(
        bright,
        [false, false, true, false, false, false, false, false]
    );
    assert_eq!(DeckPads::default().light(0, &deck), None);
    let freeze = DeckPads {
        mode: PadMode::Freeze,
        upper: false,
    };
    deck.freeze_held = 0b0010_0001;
    let held: Vec<bool> = (0..PADS)
        .map(|p| freeze.light(p, &deck).expect("lit").1)
        .collect();
    assert_eq!(held, [true, false, false, false, false, true, false, false]);
    assert_eq!(freeze.light(0, &deck).map(|l| l.0), Some(colour::CYAN));
    let moves = DeckPads {
        mode: PadMode::Move,
        upper: false,
    };
    assert!(
        (0..PADS).all(|p| moves.light(p, &deck) == Some((colour::ORANGE, false))),
        "dim: each press moves, nothing stays on"
    );
}

#[test]
fn the_pulse_swings_slowly_between_its_low_and_full() {
    let level = |ms| pulse(Duration::from_millis(ms));
    assert!((level(0) - 1.0).abs() < 1e-6, "starts full");
    assert!((level(750) - PULSE_LOW).abs() < 1e-6, "dimmest half way");
    assert!((level(1500) - 1.0).abs() < 1e-4, "full again");
    assert!((0..3000).step_by(10).all(|ms| {
        let l = level(ms);
        (PULSE_LOW - 1e-6..=1.0 + 1e-6).contains(&l)
    }));
}

#[test]
fn pad_buttons_go_by_their_names() {
    assert_eq!(pad_of("Pads.1"), Some(0));
    assert_eq!(pad_of("Remix.4"), Some(7));
    assert_eq!(pad_of("Remix.5"), None);
    assert_eq!(pad_of("Play"), None);
    assert!((0..PADS).all(|p| pad_of(&pad_name(p)) == Some(p)));
}
