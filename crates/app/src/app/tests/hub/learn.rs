//! Learn mode on an iPad and an iPhone, under a finger: Done glows where the
//! settings button stands and leaves, the buttons that change the page still
//! do, and the rest of the screen stays put.

use eframe::egui;
use fades_control::{Action, MappingSet};

use super::super::learn_mode::controls;
use super::Harness;
use super::column_buttons::{ipad, window};
use super::phone_touch::{place, tap_text, touched};
use crate::app::{PhoneColumn, PhoneShows};
use crate::controls::Controls;
use crate::hub::Slide;

const IPHONE: egui::Vec2 = egui::vec2(874.0, 402.0);

/// Learn mode on, as Preferences starts it.
fn learn(mut h: Harness) -> Harness {
    h.app.controls = Some(Controls::detached_with(MappingSet::default()));
    h.app.settings.deck_count = 4;
    controls(&mut h).set_learning(true);
    place(&mut h, "Done");
    h
}

fn learning(h: &mut Harness) -> bool {
    controls(h).learning()
}

#[test]
fn done_stands_in_the_gears_place_and_a_tap_leaves_learn_mode() {
    let phone = |side| {
        let mut h = touched("learn-done-phone", IPHONE);
        h.app.phone_column = side;
        h
    };
    for h in [
        ipad("learn-done-ipad"),
        phone(PhoneColumn::Tools),
        phone(PhoneColumn::Pages),
    ] {
        let mut h = learn(h);
        let done = place(&mut h, "Done").expect("Done is drawn");
        assert!(h.app.hub_gear.contains_rect(done), "in the gear's place");
        assert!(place(&mut h, "DONE").is_none(), "one way out, not two");
        tap_text(&mut h, "Done");
        assert!(!learning(&mut h), "a tap on Done leaves");
        assert!(!h.app.prefs.open, "and does not open the preferences");
        assert!(place(&mut h, "Done").is_none(), "the gear is back");
    }
}

#[test]
fn the_page_buttons_change_the_page_in_learn_mode() {
    for h in [
        ipad("learn-pages-ipad"),
        touched("learn-pages-phone", IPHONE),
    ] {
        let mut h = learn(h);
        for (label, slide, main) in [
            ("Mixer", None, false),
            ("Library", Some(Slide::Library), false),
            ("FX", Some(Slide::Fx), false),
            ("C/D", None, true),
            ("A/B", None, true),
        ] {
            tap_text(&mut h, label);
            assert_eq!(h.app.hub_slide, slide, "{label}");
            assert_eq!(h.app.settings.hub_main, main, "{label}");
            assert!(learning(&mut h), "{label}: still learning");
            assert!(place(&mut h, "Done").is_some(), "{label}: a way out");
        }
        assert!(!h.app.settings.main_cd);
    }
}

#[test]
fn the_phones_other_side_and_its_four_decks_open_in_learn_mode() {
    let mut h = learn(touched("learn-sides", IPHONE));
    tap_text(&mut h, "A/B/C/D");
    assert_eq!(h.app.phone_shows, PhoneShows::All);
    for (label, side) in [("Tools", PhoneColumn::Tools), ("Pages", PhoneColumn::Pages)] {
        tap_text(&mut h, label);
        assert_eq!(h.app.phone_column, side, "one tap, one change");
    }
}

#[test]
fn a_tap_on_a_control_arms_it_and_does_not_play() {
    let mut h = learn(ipad("learn-arm-ipad"));
    h.app.settings.hub_main = true;
    place(&mut h, "Done");
    let play = Action::PlayPause { deck: 0 };
    let at = super::super::learn_mode::target(&h, play).center();
    super::phone_touch::finger(&mut h, at, &[at]);
    let armed = controls(&mut h)
        .learn_session()
        .and_then(fades_control::screen_learn::Session::armed);
    assert_eq!(armed, Some(play));
    tap_text(&mut h, "Mixer");
    assert!(!h.app.settings.hub_main, "the page changes");
    let armed = controls(&mut h)
        .learn_session()
        .and_then(fades_control::screen_learn::Session::armed);
    assert_eq!(armed, Some(play), "and the control still waits");
}

#[test]
fn on_the_phones_mixer_the_bar_covers_no_control_and_takes_its_own_taps() {
    let mut h = learn(touched("learn-bar-phone", IPHONE));
    tap_text(&mut h, "Mixer");
    let word = place(&mut h, "LEARN").expect("the bar is drawn");
    let row = word.y_range();
    let under: Vec<Action> = h
        .app
        .learn_view
        .targets
        .iter()
        .filter(|t| t.rect.y_range().intersects(row))
        .map(|t| t.action)
        .collect();
    assert!(under.is_empty(), "{under:?}");
    // The deck tabs are under it: a tap on the bar opens none.
    super::phone_touch::finger(&mut h, word.center(), &[word.center()]);
    place(&mut h, "Done");
    assert_eq!(h.app.hub_slide, None);
    assert!(learning(&mut h));
}

#[test]
fn the_screens_edges_are_learn_modes_too() {
    let mut h = learn(touched("learn-edges", IPHONE));
    tap_text(&mut h, "Mixer");
    // The switch reaches under the safe area: its lowest part works.
    let switch = place(&mut h, "Tools").expect("the switch").center();
    let floor = h.ctx.content_rect().bottom();
    let low = egui::pos2(switch.x, floor + 2.0);
    assert!(floor + 2.0 < h.screen.y, "the safe area has a foot");
    super::phone_touch::finger(&mut h, low, &[low]);
    place(&mut h, "Done");
    assert_eq!(h.app.phone_column, PhoneColumn::Tools);
    // The main fader stands beside the safe area: it stays put.
    let before = h.app.mixer.status().master_volume;
    let from = egui::pos2(h.ctx.content_rect().left() / 2.0, h.screen.y * 0.3);
    let to = from + egui::vec2(0.0, h.screen.y * 0.4);
    super::phone_touch::finger(&mut h, from, &[from, to]);
    assert!((h.app.mixer.status().master_volume - before).abs() < f32::EPSILON);
}

#[test]
#[ignore = "writes pictures; set FADES_LEARN_SHOTS=<dir>"]
fn pictures_of_learn_mode_on_the_touch_screens() {
    let dir = std::path::PathBuf::from(
        fades_formats::env::var_os("FADES_LEARN_SHOTS").expect("FADES_LEARN_SHOTS=<dir>"),
    );
    let phone = |side| {
        let mut h = touched("learn-shot-phone", IPHONE);
        h.app.phone_column = side;
        h
    };
    for (name, h, pixels) in [
        ("ipad", ipad("learn-shot-ipad"), 2.0),
        ("iphone-tools", phone(PhoneColumn::Tools), 3.0),
        ("iphone-pages", phone(PhoneColumn::Pages), 3.0),
        ("iphone-main", phone(PhoneColumn::Pages), 3.0),
    ] {
        let mut h = learn(h);
        h.app.settings.hub_main = name == "iphone-main";
        h.textures = Some(crate::test_pictures::Textures::default());
        window(&mut h, pixels, 4)
            .save(dir.join(format!("learn-{name}.png")))
            .expect("the picture is written");
    }
}
