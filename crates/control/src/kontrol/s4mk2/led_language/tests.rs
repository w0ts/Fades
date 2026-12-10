use super::*;

fn deck(loaded: bool, playing: bool) -> DeckFeedback {
    DeckFeedback {
        loaded,
        playing,
        ..DeckFeedback::default()
    }
}

#[test]
fn the_three_levels_have_their_bytes() {
    assert_eq!(Level::Off.byte(), 0);
    assert_eq!(Level::Dim.byte(), DIM);
    assert_eq!(Level::Bright.byte(), BRIGHT);
    const { assert!(0 < DIM && DIM < BRIGHT) };
    assert!((Level::Dim.share() - f32::from(DIM) / f32::from(BRIGHT)).abs() < 1e-6);
    assert!(Level::Off.share() == 0.0 && (Level::Bright.share() - 1.0).abs() < 1e-6);
}

#[test]
fn cue_is_dim_with_a_track_and_never_bright() {
    assert_eq!(cue(&deck(false, false)), Level::Off, "no track");
    assert_eq!(cue(&deck(true, false)), Level::Dim, "stopped");
    assert_eq!(cue(&deck(true, true)), Level::Dim, "playing");
}

#[test]
fn load_is_dim_when_it_loads_and_dark_when_the_app_refuses() {
    assert_eq!(load(&deck(false, false)), Level::Dim, "empty");
    assert_eq!(load(&deck(true, true)), Level::Dim, "playing, allowed");
    let refused = DeckFeedback {
        load_refused: true,
        ..deck(true, true)
    };
    assert_eq!(load(&refused), Level::Off, "refused");
}

#[test]
fn hot_cue_pads_need_a_track_and_are_bright_when_set() {
    assert_eq!(hotcue(&deck(false, false), false), Level::Off, "no track");
    assert_eq!(hotcue(&deck(true, false), false), Level::Dim, "empty slot");
    assert_eq!(hotcue(&deck(true, true), true), Level::Bright, "set");
}

#[test]
fn with_shift_a_hot_cue_pad_is_dim_when_it_has_a_cue_to_delete() {
    assert_eq!(delete_hotcue(&deck(true, false), true), Level::Dim, "set");
    assert_eq!(
        delete_hotcue(&deck(true, false), false),
        Level::Off,
        "empty"
    );
    assert_eq!(
        delete_hotcue(&deck(false, false), true),
        Level::Off,
        "no track"
    );
}

#[test]
fn the_selector_lights_the_six_mode_pads_and_the_current_one_bright() {
    assert_eq!(selector(0, true), Level::Bright);
    for pad in 1..6 {
        assert_eq!(selector(pad, false), Level::Dim, "pad {pad}");
    }
    assert_eq!(selector(4, true), Level::Bright, "pad 5: Freeze");
    assert_eq!(selector(5, true), Level::Bright, "pad 6: Move");
    for pad in 6..8 {
        assert_eq!(selector(pad, false), Level::Off, "pad {pad}");
        assert_eq!(selector(pad, true), Level::Off, "pad {pad}");
    }
}

#[test]
fn beat_jump_and_loop_pads_need_a_track() {
    assert_eq!(mode_pad(&deck(false, false), Some(false)), Level::Off);
    assert_eq!(mode_pad(&deck(true, false), Some(false)), Level::Dim);
    assert_eq!(mode_pad(&deck(true, true), Some(true)), Level::Bright);
    assert_eq!(mode_pad(&deck(true, true), None), Level::Off);
}

#[test]
fn a_channel_cue_is_dim_with_a_track_and_bright_while_on() {
    assert_eq!(channel_cue(false, false), Level::Off);
    assert_eq!(channel_cue(true, false), Level::Dim);
    assert_eq!(channel_cue(true, true), Level::Bright);
    assert_eq!(channel_cue(false, true), Level::Bright, "on: it can go off");
}

#[test]
fn a_channel_cue_in_stem_mode_pulses_and_a_plain_one_stays_steady() {
    for (loaded, on) in [(false, false), (true, false), (true, true), (false, true)] {
        assert_eq!(
            channel_cue_stems(loaded, on, StemPulse::Steady),
            channel_cue(loaded, on),
            "no stem mode: unchanged"
        );
        assert_eq!(
            channel_cue_stems(loaded, on, StemPulse::High),
            Level::Bright
        );
    }
    let low = |loaded, on| channel_cue_stems(loaded, on, StemPulse::Low);
    assert_eq!(
        (low(true, false), low(true, true)),
        (Level::Dim, Level::Dim)
    );
    assert_eq!(low(false, false), Level::Off);
    assert_eq!(StemPulse::of(false, 1.0), StemPulse::Steady);
    assert_eq!(StemPulse::of(true, 1.0), StemPulse::High);
    assert_eq!(StemPulse::of(true, 0.4), StemPulse::Low);
}

#[test]
fn the_loaded_lights_show_a_track() {
    assert_eq!(loaded_light(false), Level::Off);
    assert_eq!(loaded_light(true), Level::Bright);
}

#[test]
fn with_shift_held_a_stem_channel_and_a_mixer_channel_look_different() {
    for loaded in [false, true] {
        assert_eq!(channel_cue_mode(true, loaded), Level::Bright);
    }
    assert_eq!(channel_cue_mode(false, true), Level::Dim);
    assert_eq!(channel_cue_mode(false, false), Level::Off);
}
