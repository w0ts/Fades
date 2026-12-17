//! DVS in Preferences: its feature switch, the first one of the Features
//! section on the General page (every DVS word finds that row), and the DVS
//! page, shown while the feature is on: the tuning every deck shares, each
//! input's calibration and each DVS deck's settings (also under the deck's
//! DVS button). The Decks page has no DVS rows.

use eframe::egui;

use super::search::Search;
use super::{Page, Prefs, Section, Settings};
use crate::controls::Controls;
use crate::features::Feature;
use crate::kits::KitLibrary;

const DVS: &str = "DVS";

/// What Preferences' search lists for `query`, as the window builds it.
fn found(settings: &Settings, query: &str) -> Vec<(Section, String)> {
    let ctx = egui::Context::default();
    let mut prefs = Prefs::new();
    let mut controls = Controls::detached();
    let mut kits = KitLibrary::none();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let index = prefs.index(ui, &ctx, settings, None, &mut controls, &mut kits);
        prefs.search.index = Some(index);
    });
    output.textures_delta.clear();
    prefs.search.query = query.to_owned();
    prefs.search.results(None, &settings.features)
}

#[test]
fn every_dvs_word_finds_the_feature_row() {
    let s = Settings::default();
    for q in [
        "dvs",
        "digital vinyl",
        "timecode",
        "vinyl",
        "turntable",
        "record",
        "needle",
        "scope",
        "phono",
        "absolute",
        "relative",
        "polarity",
        "rpm",
    ] {
        let found = found(&s, q);
        assert!(
            found.contains(&(Section::Features, DVS.to_owned())),
            "{q}: {found:?}"
        );
    }
}

/// What a page draws, and the settings after a click at `click`.
fn page_titles(page: Page, s: &mut Settings, click: Option<egui::Pos2>) -> Vec<String> {
    let ctx = egui::Context::default();
    let mut prefs = Prefs::new();
    let mut controls = Controls::detached();
    let mut kits = KitLibrary::none();
    let mut titles = Vec::new();
    let frames: Vec<Vec<egui::Event>> = click.map_or_else(Vec::new, |pos| {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        vec![
            vec![egui::Event::PointerMoved(pos)],
            vec![button(true)],
            vec![button(false)],
        ]
    });
    for events in std::iter::once(Vec::new()).chain(frames) {
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 2000.0),
            )),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            titles = Search::collect(ui, |ui| {
                prefs.group_ui(page, ui, &ctx, s, None, &mut controls, &mut kits);
            });
        });
        output.textures_delta.clear();
    }
    titles
}

#[test]
fn dvs_is_the_first_switch_of_the_general_page_and_not_on_the_audio_page() {
    let mut s = Settings::default();
    let features = page_titles(Page::General, &mut s, None);
    let at = |row: &str| features.iter().position(|t| t == row);
    assert!(
        at(DVS) < at("Tint the decks and the mixer strips with their deck colour"),
        "{features:?}"
    );
    assert_eq!(at("Features"), Some(0), "{features:?}");
    assert_eq!(features.iter().filter(|t| *t == DVS).count(), 1);
    let audio = page_titles(Page::Audio, &mut s, None);
    assert!(!audio.iter().any(|t| t.contains("DVS")), "{audio:?}");
    let on = s.features.on(Feature::Timecode);
    page_titles(Page::Audio, &mut s, Some(egui::pos2(14.0, 16.0)));
    assert_eq!(
        s.features.on(Feature::Timecode),
        on,
        "no row there to click"
    );
}

/// No per-deck DVS rows are left in Preferences: the Decks page has none,
/// with a deck's DVS on or off.
#[test]
fn the_decks_page_has_no_dvs_rows() {
    let mut s = Settings::default();
    s.timecode.decks[1].on = true;
    let titles = page_titles(Page::Decks, &mut s, None);
    for row in [
        "DVS (Timecode Control)",
        "Record",
        "Needle Lifted",
        "Polarity",
        "Input Pair",
    ] {
        assert!(!titles.iter().any(|t| t == row), "{row}: {titles:?}");
    }
}

#[test]
fn the_general_page_has_no_screen_or_section_tint_switch_and_is_the_first_page() {
    let mut s = Settings::default();
    let titles = page_titles(Page::General, &mut s, None);
    for gone in ["Keep the screen on", "Tint the waveform by section"] {
        assert!(!titles.iter().any(|t| t == gone), "{gone}: {titles:?}");
    }
    assert!(
        titles
            .iter()
            .any(|t| t == "Tint the decks and the mixer strips with their deck colour"),
        "{titles:?}"
    );
    assert!(!titles.iter().any(|t| t == "Theme"), "{titles:?}");
    let pages = Page::shown(None, &s.features);
    assert_eq!(pages[0], Page::General);
    assert_eq!(Page::of(Section::General), Page::General);
}

#[test]
fn the_library_page_holds_the_bpm_range_and_the_automatic_cues_and_the_decks_page_not() {
    let mut s = Settings::default();
    let titles = page_titles(Page::Library, &mut s, None);
    for row in ["BPM range", "Fill empty hotcues 1–8 with section starts"] {
        assert_eq!(titles.iter().filter(|t| *t == row).count(), 1, "{titles:?}");
    }
    let titles = page_titles(Page::Decks, &mut s, None);
    assert!(!titles.iter().any(|t| t == "BPM range"), "{titles:?}");
    assert!(
        !titles.iter().any(|t| t.starts_with("Fill empty hotcues")),
        "{titles:?}"
    );
    assert!(Page::shown(None, &s.features).contains(&Page::Library));
}

#[test]
fn the_dvs_page_is_listed_only_with_the_feature_on_and_its_words_find_it() {
    let s = Settings::default();
    assert!(Page::shown(None, &s.features).contains(&Page::Dvs));
    let off = s.features.with(Feature::Timecode, false);
    assert!(!Page::shown(None, &off).contains(&Page::Dvs));
    for (q, row) in [
        ("knock", "Knock Tolerance"),
        ("smoothing", "Smoothing"),
        ("lift", "Needle Lift"),
        ("calibration", "Calibration"),
    ] {
        let found = found(&s, q);
        assert!(
            found.contains(&(Section::Dvs, row.to_owned())),
            "{q}: {found:?}"
        );
    }
}

#[test]
fn the_dvs_page_has_its_three_parts() {
    let mut s = Settings::default();
    let titles = page_titles(Page::Dvs, &mut s, None);
    for row in [
        "DVS",
        "Every Deck",
        "Knock Tolerance",
        "Calibration",
        "Decks",
    ] {
        assert!(titles.iter().any(|t| t == row), "{row}: {titles:?}");
    }
}
