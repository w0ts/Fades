//! Each deck remembers what it is, whatever the layout and across a
//! restart: its type, its DVS settings and the Overbridge box it plays. A
//! deck whose box is not plugged in at start stays an Overbridge deck and
//! says so. No test touches a real box (`dn2::Runtime::detached_with_ids`).

use fades_dn2::usb::BoxId;

use super::Harness;
use crate::dn2::Runtime;
use crate::status::DeckType;

fn dn2(serial: &str) -> BoxId {
    BoxId {
        serial: serial.into(),
        ..BoxId::digitone_ii()
    }
}

fn syntakt() -> BoxId {
    let model = fades_dn2::usb::devices::DEVICES
        .iter()
        .find(|d| d.name == "Syntakt")
        .expect("a box of the table");
    BoxId {
        usb_pid: model.pid,
        serial: "000000000001".into(),
        name: model.name.into(),
    }
}

/// The app started again with the settings `h` saves, these boxes plugged
/// in.
#[cfg(any(target_os = "macos", windows))]
fn restarted(h: &mut Harness, name: &str, plugged: Vec<BoxId>) -> Harness {
    keep_status(h);
    let text = h.app.settings.to_json().expect("saves");
    let (settings, rejected) = crate::prefs::Settings::from_json(&text);
    assert!(rejected.is_empty(), "{rejected:?}");
    let mut again = Harness::new(name);
    again.app.dn2 = Runtime::detached_with_ids(plugged);
    again.app.settings = settings;
    again.app.restore_status();
    again.frame();
    again
}

/// What the app keeps of the decks every second.
fn keep_status(h: &mut Harness) {
    let state = h.app.engine_state();
    h.app.settings.status = h.app.current_status(&state);
}

fn chosen(h: &Harness, d: usize) -> Option<BoxId> {
    h.app.decks[d].dn2.look.as_ref()?.chosen.clone()
}

/// Deck B plays the Syntakt, deck A is a DVS deck on a 45 rpm record.
fn set_up(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.dn2 = Runtime::detached_with_ids(vec![dn2("000000000001"), syntakt()]);
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Overbridge, &state);
    h.app
        .handle_deck_events(vec![crate::deck_view::DeckEvent::OverbridgeBox {
            deck: 1,
            id: Some(syntakt()),
        }]);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Timecode, &state);
    h.app.settings.timecode.decks[0].rpm_45 = true;
    h.app.settings.input_routing.decks[0] = Some((2, 3));
    h.frame();
    assert_eq!(chosen(&h, 1), Some(syntakt()));
    h
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_layout_switch_and_a_restart_keep_each_deck_s_type_input_and_box() {
    let mut h = set_up("deck-memory");
    // Two layouts; switching leaves the decks as they are.
    for name in ["Two", "Four"] {
        let screen = crate::layouts::ScreenLayout::of(&h.app.settings);
        let setup = h.app.deck_setup();
        crate::layouts::add(&mut h.app.settings.layouts, name, screen, setup).unwrap();
    }
    h.app.switch_layout(1);
    h.frame();
    h.app.switch_layout(0);
    h.frame();
    assert_eq!(h.app.deck_type(1), DeckType::Overbridge);
    assert_eq!(chosen(&h, 1), Some(syntakt()));
    assert_eq!(h.app.deck_type(0), DeckType::Timecode);
    let layouts = serde_json::to_string(&h.app.settings.layouts).unwrap();
    assert!(!layouts.contains("Syntakt"), "not in a layout: {layouts}");

    let again = restarted(
        &mut h,
        "deck-memory-again",
        vec![dn2("000000000001"), syntakt()],
    );
    assert_eq!(again.app.deck_type(1), DeckType::Overbridge);
    assert_eq!(chosen(&again, 1), Some(syntakt()), "the box it played");
    assert_eq!(again.app.deck_type(0), DeckType::Timecode);
    assert!(again.app.settings.timecode.decks[0].rpm_45);
    assert_eq!(again.app.settings.input_routing.decks[0], Some((2, 3)));
    assert_eq!(again.app.deck_type(2), DeckType::Track);
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_box_not_plugged_in_at_start_is_waited_for_and_named() {
    let mut h = set_up("deck-memory-unplugged");
    // Its own name, as a box tells it (`Runtime::set_device_name`).
    h.app.dn2.set_device_name(&syntakt(), "Syntakt mots".into());
    let mut again = restarted(&mut h, "deck-memory-unplugged-again", Vec::new());
    assert_eq!(again.app.deck_type(1), DeckType::Overbridge, "it waits");
    assert_eq!(chosen(&again, 1), Some(syntakt()));
    let look = again.app.decks[1]
        .dn2
        .look
        .clone()
        .expect("an Overbridge deck");
    assert_eq!(
        look.text(),
        "Syntakt mots is not connected: plug it in to play it here",
        "named as it was read in the run before"
    );
    assert_eq!(look.title(), "Syntakt mots");
    // The picker offers it, marked.
    let entries = crate::dn2::remembered::picker_entries(look.chosen.as_ref(), &look.boxes);
    assert_eq!(entries.len(), 1);
    assert!(!entries[0].connected);

    // Plugged in, the message goes.
    again.app.dn2 = {
        let mut rt = Runtime::detached_with_ids(vec![syntakt()]);
        let _ = rt.set(1, true);
        let _ = rt.choose(1, Some(syntakt()));
        rt
    };
    again.frame();
    let look = again.app.decks[1].dn2.look.clone().unwrap();
    assert_eq!(look.text(), "");
}

#[test]
fn the_picker_lists_the_boxes_plugged_in_and_turning_overbridge_again_takes_the_remembered_one() {
    let mut h = set_up("deck-memory-picker");
    let look = h.app.decks[1].dn2.look.clone().unwrap();
    let entries = crate::dn2::remembered::picker_entries(look.chosen.as_ref(), &look.boxes);
    assert_eq!(
        entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
        [dn2("000000000001"), syntakt()]
    );
    assert!(entries.iter().all(|e| e.connected));

    // A track deck for a while: the box is remembered, and taken again.
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Track, &state);
    h.frame();
    keep_status(&mut h);
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Overbridge, &state);
    h.frame();
    assert_eq!(chosen(&h, 1), Some(syntakt()), "not the first free one");
}

/// "None" in the picker: the box is free, the deck takes none by itself,
/// after a restart either, until one is picked or it turns Overbridge again.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_deck_told_to_have_no_box_takes_none_by_itself() {
    let pick = |h: &mut Harness, id: Option<BoxId>| {
        let picked = crate::deck_view::DeckEvent::OverbridgeBox { deck: 1, id };
        h.app.handle_deck_events(vec![picked]);
        h.frame();
    };
    let boxes = || vec![dn2("000000000001"), syntakt()];
    let mut h = set_up("deck-memory-none");
    pick(&mut h, None);
    assert_eq!(chosen(&h, 1), None);
    assert_eq!(h.app.deck_type(1), DeckType::Overbridge, "still one");
    let look = h.app.decks[1].dn2.look.clone().unwrap();
    assert_eq!(look.text(), "", "it waits for nothing");
    assert_eq!(look.boxes.len(), 2, "both can be picked");

    let mut again = restarted(&mut h, "deck-memory-none-again", boxes());
    assert_eq!(again.app.deck_type(1), DeckType::Overbridge);
    assert_eq!(chosen(&again, 1), None, "after a restart too");
    pick(&mut again, Some(syntakt()));
    assert_eq!(chosen(&again, 1), Some(syntakt()));
    let again = restarted(&mut again, "deck-memory-none-picked", boxes());
    assert_eq!(chosen(&again, 1), Some(syntakt()), "picked: it stays");

    for kind in [DeckType::Track, DeckType::Overbridge] {
        let state = h.app.engine_state();
        h.app.set_deck_type(1, kind, &state);
        h.frame();
    }
    assert_eq!(chosen(&h, 1), Some(syntakt()), "turned Overbridge again");
}

#[test]
fn settings_from_before_read_every_deck_as_no_overbridge_deck() {
    let (s, rejected) = crate::prefs::Settings::from_json(
        r#"{"status": {"decks": [{"live": true}, {}, {}, {}], "clock_bpm": 124.0}}"#,
    );
    assert!(rejected.is_empty(), "{rejected:?}");
    assert!(s.status.decks[0].live);
    assert!(
        s.status
            .overbridge
            .iter()
            .all(|o| !o.on && o.saved.is_none())
    );
    // A broken entry costs that deck alone, not the status.
    let (s, rejected) = crate::prefs::Settings::from_json(
        r#"{"status": {"clock_bpm": 124.0, "overbridge": [{"on": 3}, {"on": true}]}}"#,
    );
    assert!(rejected.is_empty(), "{rejected:?}");
    assert!((s.status.clock_bpm - 124.0).abs() < 1e-9);
    assert!(!s.status.overbridge[0].on);
    assert!(s.status.overbridge[1].on);
}

/// A DN2's own name, as its session reads it from the box, shows on the
/// deck's title, its picker and its message, and after a restart.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_box_s_own_name_shows_on_the_deck_and_after_a_restart() {
    let mut h = Harness::new("deck-memory-own-name");
    h.app.dn2 = Runtime::detached_with_ids(vec![dn2("000000000001")]);
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Overbridge, &state);
    h.frame();
    assert_eq!(chosen(&h, 0), Some(dn2("000000000001")));
    // Told the model's name only: the model's shows.
    h.app.dn2.told_device_name(0, "Digitone II");
    h.frame();
    assert_eq!(
        h.app.decks[0].dn2.look.clone().unwrap().title(),
        "Digitone II"
    );

    h.app.dn2.told_device_name(0, "  Digitone II mots ");
    h.frame();
    let look = h.app.decks[0].dn2.look.clone().unwrap();
    assert_eq!(look.title(), "Digitone II mots");
    let id = look.chosen.clone().unwrap();
    let hover = crate::dn2::box_label(
        &id,
        &look.boxes,
        crate::dn2::remembered::known(&look.device_names, &id),
    );
    assert!(hover.contains("Digitone II mots"), "{hover}");
    let entries = crate::dn2::remembered::picker_entries(look.chosen.as_ref(), &look.boxes);
    let listed = crate::dn2::remembered::picker_label(&entries[0], &look.boxes, &look.device_names);
    assert_eq!(listed, "Digitone II mots");

    let again = restarted(&mut h, "deck-memory-own-name-again", Vec::new());
    let look = again.app.decks[0].dn2.look.clone().expect("it waits");
    assert_eq!(look.title(), "Digitone II mots", "saved");
    assert_eq!(
        look.text(),
        "Digitone II mots is not connected: plug it in to play it here"
    );
}
