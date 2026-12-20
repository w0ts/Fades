use super::*;

fn on() -> DeckTimecode {
    DeckTimecode {
        on: true,
        ..DeckTimecode::default()
    }
}

#[test]
fn a_deck_needs_the_feature_its_switch_an_input_pair_and_an_engine() {
    let deck = on();
    let pair = Some((2, 3));
    let rate = Some(48_000);
    let key = wanted(&deck, true, false, pair, rate).expect("a decoder");
    assert_eq!(key.routing, (2, 3));
    assert_eq!(key.sample_rate, 48_000);
    assert_eq!(wanted(&deck, false, false, pair, rate), None, "feature off");
    assert_eq!(wanted(&deck, true, true, pair, rate), None, "live input");
    assert_eq!(wanted(&deck, true, false, None, rate), None, "no input");
    assert_eq!(wanted(&deck, true, false, pair, None), None, "no engine");
    let off = DeckTimecode::default();
    assert_eq!(wanted(&off, true, false, pair, rate), None, "switched off");
}

#[test]
fn a_detected_record_reads_the_last_one_found_and_an_unknown_one_nothing() {
    let mut deck = on();
    assert_eq!(deck.record(), Record::Detect);
    assert_eq!(deck.reading(), Some((Format::TraktorA, false)));
    deck.detected = "serato_2b".into();
    deck.detected_45 = true;
    assert_eq!(deck.reading(), Some((Format::Serato2B, true)));
    deck.record = "pioneer_a".into();
    deck.rpm_45 = false;
    assert_eq!(deck.reading(), Some((Format::PioneerA, false)));
    deck.record = "a record from the future".into();
    assert_eq!(deck.record(), Record::Unknown);
    assert_eq!(wanted(&deck, true, false, Some((0, 1)), Some(44_100)), None);
}

#[test]
fn the_mode_cycles_and_a_value_picks_one() {
    assert_eq!(Mode::Absolute.next(), Mode::Relative);
    assert_eq!(Mode::Relative.next(), Mode::Internal);
    assert_eq!(Mode::Internal.next(), Mode::Absolute);
    assert_eq!(Mode::of_value(0.0), Mode::Absolute);
    assert_eq!(Mode::of_value(0.5), Mode::Relative);
    assert_eq!(Mode::of_value(1.0), Mode::Internal);
    for mode in Mode::ALL {
        assert_eq!(Mode::of_engine(mode.engine()), mode);
    }
}

#[test]
fn settings_read_field_by_field() {
    let text = r#"{"decks": [
        {"on": true, "record": "traktor_b", "mode": "Absolute", "lost": "Explode"},
        {"rpm_45": "yes", "phono": true},
        {}
    ]}"#;
    let s: TimecodeSettings = serde_json::from_str(text).expect("reads");
    assert!(s.decks[0].on);
    assert_eq!(s.decks[0].record, "traktor_b");
    assert_eq!(s.decks[0].mode, Mode::Absolute);
    assert_eq!(s.lost, Lost::Stop, "an unknown value: default");
    assert!(!s.decks[1].rpm_45, "a broken field: default");
    assert!(s.decks[1].phono, "the field next to it is kept");
    assert_eq!(s.decks[3], DeckTimecode::default(), "a missing deck");
    let empty: TimecodeSettings = serde_json::from_str("{}").expect("reads");
    assert_eq!(empty, TimecodeSettings::default());
    let back: TimecodeSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back, s, "round trip");
}

#[test]
fn the_record_list_names_every_record_after_detect() {
    let choices = record_choices();
    assert_eq!(choices.len(), Format::ALL.len() + 1);
    assert_eq!(choices[0].0, "");
    assert!(
        choices
            .iter()
            .any(|(n, l)| n == "traktor_a" && l.contains("Traktor"))
    );
    assert!(record_label("nonsense").contains("nonsense"));
}

#[test]
fn the_decoder_takes_the_polarity_and_speed() {
    let key = Key {
        format: Format::TraktorA,
        rpm_45: true,
        phono: true,
        invert: Some(true),
        routing: (0, 1),
        sample_rate: 44_100,
    };
    let config = decoder_config(&key);
    assert_eq!(config.invert, Some(true));
    assert!(config.phono);
    assert!((config.speed - engine::SPEED_45).abs() < 1e-9);
}

#[test]
fn a_timecode_deck_whose_record_stands_still_is_not_playing() {
    let state = |pitch: f64, coasting: bool| engine::TimecodeState {
        pitch,
        coasting,
        ..engine::TimecodeState::default()
    };
    assert!(
        counts_as_playing(true, None),
        "a track deck follows the flag"
    );
    assert!(!counts_as_playing(false, None));
    assert!(
        counts_as_playing(true, Some(&state(1.0, false))),
        "record turns"
    );
    assert!(
        counts_as_playing(true, Some(&state(-0.5, false))),
        "backwards"
    );
    assert!(
        counts_as_playing(true, Some(&state(0.0, true))),
        "needle lifted, plays on"
    );
    assert!(
        !counts_as_playing(true, Some(&state(0.0, false))),
        "record stopped"
    );
    assert!(
        !counts_as_playing(false, Some(&state(1.0, false))),
        "engine stopped"
    );
}

#[test]
fn the_end_mark_says_near_the_label_or_past_the_tracks_end() {
    let state = |past_safe, past_end| engine::TimecodeState {
        past_safe,
        past_end,
        ..engine::TimecodeState::default()
    };
    assert_eq!(super::end_note(&state(false, false)), None);
    assert!(super::end_note(&state(false, true)).is_some_and(|n| n.contains("past the end")));
    // The label wins: there the needle's place is not followed at all.
    assert!(super::end_note(&state(true, true)).is_some_and(|n| n.contains("label")));
}
