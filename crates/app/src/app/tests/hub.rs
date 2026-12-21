//! The compact hub through the hand's paths: the buttons beside the mixer
//! open a deck, the library or the preferences, and tapping an open one
//! again closes it.

use eframe::egui;

use super::Harness;
use super::cues::click;
use super::layout::{frame_with_texts, themed};
use crate::hub::Slide;

/// The hub in a phone held wide, with the frames that settle it.
fn hub(name: &str) -> Harness {
    sized(name, egui::vec2(852.0, 393.0))
}

/// The hub on a tablet.
fn tablet(name: &str) -> Harness {
    sized(name, egui::vec2(1180.0, 820.0))
}

fn sized(name: &str, screen: egui::Vec2) -> Harness {
    let mut h = themed(name);
    h.screen = screen;
    h.app.settings.compact_hub = true;
    h.frame();
    h.frame();
    h
}

/// The centre of the text `label` as the last frame drew it (the topmost,
/// when a pane shows the same text lower down: a deck's letter).
fn button(h: &mut Harness, label: &str) -> egui::Pos2 {
    frame_with_texts(h)
        .into_iter()
        .filter(|(text, _)| text == label)
        .map(|(_, rect)| rect.center())
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap_or_else(|| panic!("no {label} button drawn"))
}

/// Taps the MAIN tab: the way back from any screen.
fn back(h: &mut Harness) {
    tap(h, "Mixer");
}

pub(super) fn tap(h: &mut Harness, label: &str) {
    let at = button(h, label);
    click(h, at, egui::PointerButton::Primary);
    h.frame();
}

#[test]
fn the_hub_shows_the_mixer_and_no_deck_until_one_is_opened() {
    let h = tablet("hub-mixer");
    assert_eq!(h.app.hub_slide, None);
    let drawn = &h.app.drawn_rows;
    assert_eq!(drawn.len(), 1, "one row: the mixer");
    assert!(drawn[0].mixer.is_some(), "the mixer is drawn");
    assert!(drawn[0].decks.is_empty(), "no deck until a button opens it");
    assert_eq!(h.app.browser_top, 0.0, "the library is not under the decks");
}

#[test]
fn the_deck_tabs_sit_on_the_mixer_and_the_other_buttons_right_of_it() {
    let mut h = tablet("hub-buttons");
    let mixer = h.app.drawn_rows[0].mixer.as_ref().expect("the mixer").card;
    for label in ["A", "B"] {
        let at = button(&mut h, label);
        assert!(at.y < mixer.top(), "{label} is on top of the mixer");
        assert!(at.x < mixer.right(), "{label} is over the mixer");
    }
    for label in ["FX", "Library"] {
        let at = button(&mut h, label);
        assert!(at.x > mixer.right(), "{label} is right of the mixer");
    }
    assert!(h.app.hub_gear.left() > mixer.right(), "so is the gear");
}

#[test]
fn a_deck_button_opens_its_deck_on_the_whole_screen_and_back_returns() {
    let mut h = tablet("hub-deck");
    tap(&mut h, "B");
    assert_eq!(h.app.hub_slide, Some(Slide::Deck(1)));
    h.frame();
    let drawn = &h.app.drawn_rows[0];
    assert!(drawn.mixer.is_none(), "the screen replaces the mixer");
    let deck = drawn.decks.iter().find(|(d, ..)| *d == 1);
    let card = deck.and_then(|(_, rect, _)| *rect).expect("deck B drawn");
    assert!(card.width() > h.screen.x * 0.8, "the deck has the screen");
    back(&mut h);
    assert_eq!(h.app.hub_slide, None);
    h.frame();
    assert!(h.app.drawn_rows[0].mixer.is_some());
}

#[test]
fn the_fx_opens_a_row_over_the_mixer_the_library_takes_the_screen_and_the_gear_opens_the_preferences()
 {
    let mut h = tablet("hub-library");
    tap(&mut h, "FX");
    assert_eq!(h.app.hub_slide, None);
    assert!(h.app.hub_fx_row.is_some());
    for _ in 0..8 {
        h.frame();
    }
    let fx = h.app.hub_fx_row.unwrap_or(0.0);
    assert!(fx > 0.0, "the row has a height");
    let mixer = h.app.drawn_rows[0]
        .mixer
        .as_ref()
        .expect("the mixer stays")
        .card;
    assert!(mixer.top() >= fx, "the mixer is under the row");
    tap(&mut h, "FX");
    assert!(h.app.hub_fx_row.is_none());
    tap(&mut h, "Library");
    assert_eq!(h.app.hub_slide, Some(Slide::Library));
    assert!(h.app.drawn_rows[0].mixer.is_none());
    back(&mut h);
    assert!(!h.app.prefs.open);
    let gear = h.app.hub_gear.center();
    click(&mut h, gear, egui::PointerButton::Primary);
    h.frame();
    assert!(h.app.prefs.open);
}

#[test]
fn fewer_decks_close_the_screen_of_a_deck_that_is_gone() {
    let mut h = tablet("hub-gone");
    h.app.settings.deck_count = 4;
    h.frame();
    tap(&mut h, "D");
    assert_eq!(h.app.hub_slide, Some(Slide::Deck(3)));
    h.app.settings.deck_count = 2;
    h.frame();
    assert_eq!(h.app.hub_slide, None);
}

#[test]
fn the_phone_has_the_same_screens() {
    let mut h = hub("hub-phone");
    tap(&mut h, "A");
    assert_eq!(h.app.hub_slide, Some(Slide::Deck(0)));
    back(&mut h);
    assert_eq!(h.app.hub_slide, None);
}

#[test]
fn desktop_layout_leaves_the_hub() {
    let mut h = tablet("hub-out");
    eprintln!(
        "DL at {:?} screen {:?}",
        button(&mut h, "Desktop layout"),
        h.screen
    );
    tap(&mut h, "Desktop layout");
    assert!(!h.app.settings.compact_hub);
}

#[test]
fn the_mixer_and_the_buttons_end_on_the_screen() {
    for screen in [
        egui::vec2(820.0, 1180.0),
        egui::vec2(1180.0, 820.0),
        egui::vec2(852.0, 393.0),
    ] {
        let mut h = if crate::phone::is_phone(screen) {
            phone_of("hub-fits", screen)
        } else {
            sized("hub-fits", screen)
        };
        h.app.settings.deck_count = 4;
        h.frame();
        h.frame();
        let mixer = h.app.drawn_rows[0].mixer.as_ref().expect("the mixer").card;
        assert!(
            mixer.bottom() <= h.screen.y + 0.5,
            "{screen:?}: the mixer ends on screen"
        );
        assert!(
            h.app.hub_gear.bottom() <= h.screen.y + 0.5,
            "{screen:?}: the gear too"
        );
        assert!(
            h.app.hub_gear.right() <= h.screen.x + 0.5,
            "{screen:?}: the buttons end inside the width"
        );
    }
}

#[test]
fn the_tabs_are_on_every_screen() {
    let mut h = tablet("hub-tabs");
    h.app.settings.deck_count = 4;
    h.frame();
    h.frame();
    for first in ["Library", "A", "D"] {
        tap(&mut h, first);
        assert!(h.app.hub_slide.is_some(), "{first} opens its screen");
        // The tabs stay: another deck, the library, and MAIN back to the mixer.
        tap(&mut h, "B");
        assert_eq!(h.app.hub_slide, Some(Slide::Deck(1)), "B from {first}");
        tap(&mut h, "Library");
        assert_eq!(
            h.app.hub_slide,
            Some(Slide::Library),
            "Library from {first}"
        );
        tap(&mut h, "Mixer");
        assert_eq!(h.app.hub_slide, None, "MAIN from {first}");
    }
}

#[test]
fn the_mixer_tab_toggles_to_the_main_screen_with_stacked_decks() {
    let mut h = tablet("hub-main");
    h.app.settings.deck_count = 4;
    h.frame();
    tap(&mut h, "Mixer");
    assert!(h.app.settings.hub_main, "the tab went to Main");
    h.frame();
    let row = &h.app.drawn_rows[0];
    assert!(row.mixer.is_none(), "no mixer on Main");
    let mut tops: Vec<f32> = row
        .decks
        .iter()
        .filter_map(|(_, rect, _)| rect.map(|r| r.top()))
        .collect();
    assert_eq!(tops.len(), 4, "four decks");
    let sorted = {
        let mut s = tops.clone();
        s.sort_by(f32::total_cmp);
        s
    };
    assert_eq!(tops, sorted, "stacked in deck order");
    tops.dedup();
    assert_eq!(tops.len(), 4, "one under the other");
    tap(&mut h, "4 decks");
    assert!(!h.app.settings.main_four);
    h.frame();
    assert_eq!(h.app.drawn_rows[0].decks.len(), 2, "two decks");
    tap(&mut h, "Main");
    assert!(!h.app.settings.hub_main, "back on the mixer");
    h.frame();
    assert!(h.app.drawn_rows[0].mixer.is_some());
}

#[test]
fn on_main_the_fx_button_opens_the_strip_there_and_a_deck_letter_opens_its_screen() {
    let mut h = tablet("hub-main-fx");
    h.app.settings.deck_count = 4;
    h.frame();
    tap(&mut h, "Mixer");
    h.frame();
    tap(&mut h, "FX");
    assert!(h.app.main_fx.is_some(), "the strip opened on Main");
    assert!(h.app.settings.hub_main, "and Main stayed");
    h.frame();
    h.frame();
    assert_eq!(h.app.drawn_rows[0].decks.len(), 4, "the four decks stay");
    tap(&mut h, "FX");
    assert!(h.app.main_fx.is_none(), "a second tap closes it");
    let spots: Vec<_> = frame_with_texts(&mut h)
        .into_iter()
        .filter(|(text, _)| text == "B")
        .collect();
    // The letter on the deck's header is the right-most "B" (the waves'
    // own is on the left).
    let letter = spots
        .iter()
        .map(|(_, rect)| rect.center())
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .expect("a B drawn");
    click(&mut h, letter, egui::PointerButton::Primary);
    h.frame();
    assert_eq!(
        h.app.hub_slide,
        Some(Slide::Deck(1)),
        "the letter opens deck B"
    );
}

#[test]
fn the_cover_opens_the_library_on_a_deck_screen_too() {
    let mut h = tablet("hub-cover");
    tap(&mut h, "B");
    h.frame();
    let &(_, card, _) = h.app.drawn_rows[0]
        .decks
        .iter()
        .find(|(d, ..)| *d == 1)
        .expect("deck B drawn");
    let card = card.expect("its card");
    click(
        &mut h,
        card.min + egui::vec2(40.0, 40.0),
        egui::PointerButton::Primary,
    );
    h.frame();
    assert_eq!(h.app.hub_slide, Some(Slide::Library));
}

#[test]
fn the_library_from_main_keeps_the_buttons_on_the_right_and_has_no_tabs() {
    let mut h = tablet("hub-main-library");
    h.app.settings.deck_count = 4;
    h.app.settings.hub_main = true;
    h.frame();
    let main_x = button(&mut h, "Library").x;
    tap(&mut h, "Library");
    assert_eq!(h.app.hub_slide, Some(Slide::Library));
    h.frame();
    assert!(
        (button(&mut h, "Library").x - main_x).abs() < 1.0,
        "the column stays where it was"
    );
    let texts = frame_with_texts(&mut h);
    assert!(
        !texts.iter().any(|(text, _)| text == "Mixer"),
        "no tab bar on the way"
    );
    tap(&mut h, "Main");
    assert_eq!(h.app.hub_slide, None, "Main goes back to the main screen");
    assert!(h.app.settings.hub_main, "and stays on the main side");
}

#[test]
fn the_library_button_toggles_between_the_library_and_the_last_screen() {
    let mut h = tablet("hub-library-toggle");
    h.app.settings.deck_count = 4;
    h.frame();
    h.frame();
    tap(&mut h, "C");
    assert_eq!(h.app.hub_slide, Some(Slide::Deck(2)));
    tap(&mut h, "Library");
    assert_eq!(h.app.hub_slide, Some(Slide::Library));
    tap(&mut h, "Library");
    assert_eq!(h.app.hub_slide, Some(Slide::Deck(2)), "back to the deck");
    tap(&mut h, "Library");
    tap(&mut h, "Library");
    assert_eq!(h.app.hub_slide, Some(Slide::Deck(2)), "and again");
}

#[test]
fn the_hub_mixer_runs_c_a_b_d_with_the_tabs_over_their_strips() {
    let mut h = tablet("hub-order");
    h.app.settings.deck_count = 4;
    h.app.settings.hub_main = false;
    h.frame();
    h.frame();
    let at: Vec<f32> = ["C", "A", "B", "D"]
        .iter()
        .map(|label| button(&mut h, label).x)
        .collect();
    assert!(at.is_sorted(), "C, A, B, D from the left: {at:?}");
}

// The hub's screens do not depend on the desktop layout: a deck's size, its
// parts, the saved layouts and the maximized browser (which makes every deck
// Micro) never turn the hub's decks into mini players or take their strips.

use crate::deck_view::heights::Kind;
use crate::deck_view::{BigView, DeckParts, DeckSize, WaveAbove};

/// The desktop's own look is `sizes` and `parts` on every deck.
fn desktop_look(h: &mut Harness, sizes: DeckSize, parts: DeckParts) {
    h.app.settings.deck_sizes = [sizes; fades_engine::DECKS];
    h.app.settings.deck_parts = [parts; fades_engine::DECKS];
    h.app.restore_deck_layouts();
}

fn settle(h: &mut Harness) {
    for _ in 0..4 {
        h.frame();
    }
}

/// Deck `deck` is the full deck (never the mini player), and the first
/// `waves` decks each have their big wave above.
fn assert_full_deck_under_waves(h: &Harness, deck: usize, waves: usize) {
    let kind = h.app.decks[deck].shape().kind;
    assert!(
        matches!(kind, Kind::Standard { small: false, .. }),
        "deck {deck} is the full deck, not {kind:?}"
    );
    for d in 0..waves {
        assert!(
            h.app.decks[d].parallel_strip().is_some(),
            "deck {d} has a big wave above"
        );
        assert!(h.app.decks[d].strip_rect().is_some(), "and it is drawn");
    }
}

/// The two decks and the four, on the deck's screen and on Main.
fn assert_hub_screens(h: &mut Harness) {
    for count in [2, 4] {
        h.app.settings.deck_count = count;
        h.app.settings.hub_main = false;
        h.app.hub_slide = Some(Slide::Deck(1));
        settle(h);
        assert_full_deck_under_waves(h, 1, count);
        h.app.hub_slide = None;
        h.app.settings.hub_main = true;
        h.app.settings.main_four = count == 4;
        settle(h);
        let shown = &h.app.drawn_rows[0].decks;
        assert_eq!(shown.len(), count, "Main shows {count} decks");
        for d in 0..count {
            assert_full_deck_under_waves(h, d, count);
        }
    }
}

#[test]
fn a_deck_screen_shows_the_waves_of_every_deck_over_the_full_deck() {
    let mut h = tablet("hub-spec");
    assert_hub_screens(&mut h);
}

#[test]
fn micro_desktop_decks_do_not_make_the_hub_decks_mini_players() {
    let mut h = tablet("hub-micro");
    desktop_look(&mut h, DeckSize::Micro, DeckParts::default());
    assert_hub_screens(&mut h);
    desktop_look(&mut h, DeckSize::Essential, DeckParts::default());
    assert_hub_screens(&mut h);
}

#[test]
fn a_hidden_big_view_on_the_desktop_does_not_take_the_hub_waves() {
    let mut h = tablet("hub-big-off");
    let hidden = DeckParts {
        big_view: BigView::Off,
        position: WaveAbove::Off,
        ..DeckParts::default()
    };
    desktop_look(&mut h, DeckSize::Full, hidden);
    assert_hub_screens(&mut h);
}

#[test]
fn the_maximized_browser_with_micro_decks_does_not_reach_the_hub() {
    let mut h = tablet("hub-browser");
    desktop_look(&mut h, DeckSize::Essential, DeckParts::default());
    h.app.show_browser_maximized(true);
    assert_eq!(h.app.settings.deck_sizes, [DeckSize::Micro; 4], "Micro now");
    assert_hub_screens(&mut h);
    h.app.show_browser_maximized(false);
    assert_eq!(h.app.settings.deck_sizes, [DeckSize::Essential; 4]);
    assert_eq!(h.app.decks[0].size(), DeckSize::Essential, "theirs again");
}

#[test]
fn a_saved_layout_with_micro_decks_loaded_on_the_hub_does_not_leak_in() {
    let mut h = tablet("hub-layout");
    desktop_look(&mut h, DeckSize::Micro, DeckParts::default());
    let screen = crate::layouts::ScreenLayout::of(&h.app.settings);
    let setup = h.app.deck_setup();
    let micro =
        crate::layouts::add(&mut h.app.settings.layouts, "micro", screen, setup).expect("a name");
    desktop_look(&mut h, DeckSize::Full, DeckParts::default());
    h.app.apply_layout(micro);
    assert_eq!(
        h.app.decks[0].size(),
        DeckSize::Micro,
        "the layout is loaded"
    );
    assert_hub_screens(&mut h);
}

#[test]
fn the_hub_leaves_the_desktop_sizes_and_parts_as_they_were() {
    let mut h = tablet("hub-keeps");
    let parts = DeckParts {
        position: WaveAbove::Small,
        ..DeckParts::default()
    };
    desktop_look(&mut h, DeckSize::Micro, parts);
    assert_hub_screens(&mut h);
    assert_eq!(h.app.settings.deck_sizes, [DeckSize::Micro; 4]);
    assert_eq!(h.app.settings.deck_parts, [parts; 4]);
    for deck in &h.app.decks {
        assert_eq!(deck.size(), DeckSize::Micro);
        assert_eq!(deck.parts().position, WaveAbove::Small);
    }
    // Back on the desktop the decks look as the desktop's layout says.
    h.app.settings.compact_hub = false;
    settle(&mut h);
    for deck in &h.app.decks {
        assert_eq!(
            deck.shape().kind,
            Kind::Micro {
                wave_above: WaveAbove::Small
            },
            "the desktop's own look, its big view in the strip"
        );
    }
}

#[test]
fn on_main_the_fx_strip_shrinks_or_hides_the_waves_and_both_decks_counts_fit() {
    let mut h = tablet("hub-main-fx-room");
    desktop_look(&mut h, DeckSize::Micro, DeckParts::default());
    for count in [2, 4] {
        h.app.settings.deck_count = count;
        h.app.settings.hub_main = true;
        h.app.settings.main_four = count == 4;
        h.app.main_fx = None;
        settle(&mut h);
        let before = h.app.decks[0].parallel_strip().expect("a wave");
        h.app.main_fx = Some(120.0);
        settle(&mut h);
        assert!(h.app.main_fx.is_some(), "the FX strip stays open");
        let after = h.app.decks[0].parallel_strip().expect("a wave height");
        assert!(
            after <= before,
            "{count} decks: {after} is not over {before}"
        );
        let bottom = h.app.drawn_rows[0]
            .decks
            .iter()
            .filter_map(|(_, rect, _)| rect.map(|r| r.bottom()))
            .fold(0.0, f32::max);
        assert!(
            bottom <= h.screen.y + 1.0,
            "{count} decks end on the screen"
        );
    }
}

/// One frame with the iPad's safe area (home indicator 20 pt, status bar 24):
/// how far down a wide painted shape reaches.
fn lowest_wide_shape(h: &mut Harness) -> f32 {
    let mut out = vec![0.0; 2 * 512];
    h.renderer.render(&mut out, 2, None);
    let insets = egui::epaint::MarginF32 {
        left: 0.0,
        right: 0.0,
        top: 24.0,
        bottom: 20.0,
    };
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        safe_area_insets: Some(egui::SafeAreaInsets(insets)),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    let wide = h.screen.x * 0.4;
    output
        .shapes
        .iter()
        .map(|s| s.shape.visual_bounding_rect())
        .filter(|r| r.width() > wide && r.is_finite())
        .map(|r| r.bottom())
        .fold(0.0, f32::max)
}

#[test]
fn every_hub_screen_runs_to_the_bottom_edge_with_no_empty_bar() {
    let mut h = tablet("hub-foot");
    h.app.settings.deck_count = 4;
    let screens: [(&str, bool, Option<Slide>); 5] = [
        ("mixer", false, None),
        ("deck", false, Some(Slide::Deck(1))),
        ("library", false, Some(Slide::Library)),
        ("main", true, None),
        ("main library", true, Some(Slide::Library)),
    ];
    for (name, main, slide) in screens {
        h.app.settings.hub_main = main;
        h.app.hub_slide = slide;
        let mut bottom = 0.0;
        for _ in 0..4 {
            bottom = lowest_wide_shape(&mut h);
        }
        assert!(
            bottom >= h.screen.y - 8.0,
            "{name}: paints down to {bottom} of {}",
            h.screen.y
        );
    }
}

#[test]
fn the_decks_controls_stay_above_the_home_indicator() {
    let mut h = tablet("hub-reach");
    h.app.settings.deck_count = 4;
    h.app.settings.hub_main = true;
    h.app.settings.main_four = true;
    for _ in 0..6 {
        lowest_wide_shape(&mut h);
    }
    let last = h.app.drawn_rows[0]
        .decks
        .iter()
        .filter_map(|(_, rect, _)| rect.map(|r| r.bottom()))
        .fold(0.0, f32::max);
    assert!(
        last <= h.screen.y - 8.0 + 1.0,
        "the last deck ends at {last}"
    );
    h.app.settings.hub_main = false;
    h.app.hub_slide = Some(Slide::Deck(1));
    for _ in 0..6 {
        lowest_wide_shape(&mut h);
    }
    let deck = h.app.drawn_rows[0].decks[0].1.expect("drawn").bottom();
    assert!(deck <= h.screen.y - 20.0 + 1.0, "the deck ends at {deck}");
}

/// A phone held wide, `native` points as the system reports them: the app
/// zooms out to its own zoom (`phone::zoom_for`), so its canvas is larger.
fn phone_of(name: &str, native: egui::Vec2) -> Harness {
    // As on the device: the system reports the native size, the app picks its
    // zoom from it, and the canvas it then draws on is the native size over it.
    let mut h = themed(name);
    h.screen = native;
    h.app.settings.compact_hub = true;
    // The first frames, on the native size, pick the zoom.
    h.frame();
    h.frame();
    h.screen = native / h.ctx.zoom_factor();
    settle(&mut h);
    h
}

/// The iPhone 16 Pro held wide.
fn phone(name: &str) -> Harness {
    phone_of(name, egui::vec2(874.0, 402.0))
}

/// A frame with the phone's safe area (the notch's side and the home
/// indicator, in the app's zoomed points): the texts it drew.
fn frame_with_insets(h: &mut Harness, left: f32, bottom: f32) -> Vec<(String, egui::Rect)> {
    frame_with_input(h, (left, bottom), Vec::new())
}

/// `texts` without the meters' readings: the values beside "Audio load" and "GPU"
/// follow what the machine measures, so they may change between two frames. The
/// labels and every other text stay.
fn without_live_readings(texts: Vec<(String, egui::Rect)>) -> Vec<(String, egui::Rect)> {
    let rows: Vec<egui::Rangef> = texts
        .iter()
        .filter(|(t, _)| ["Audio load", "GPU"].contains(&t.as_str()))
        .map(|(_, r)| r.y_range())
        .collect();
    texts
        .into_iter()
        .filter(|(t, r)| {
            let label = ["Audio load", "GPU"].contains(&t.as_str());
            label || !rows.iter().any(|row| row.contains(r.center().y))
        })
        .collect()
}

/// `frame_with_insets` with `events` (a finger) in the frame.
fn frame_with_input(
    h: &mut Harness,
    (left, bottom): (f32, f32),
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
            egui::Shape::Text(t) => {
                let rect = t.galley.rect.translate(t.pos.to_vec2());
                out.push((t.galley.text().to_owned(), rect));
            }
            _ => {}
        }
    }
    let mut audio = vec![0.0; 2 * 512];
    h.renderer.render(&mut audio, 2, None);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        safe_area_insets: Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
            left,
            right: left,
            top: 0.0,
            bottom,
        })),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    let mut found = Vec::new();
    for clipped in &output.shapes {
        texts(&clipped.shape, &mut found);
    }
    found
}

mod column_buttons;
mod interleaved;
mod jobs;
mod learn;
mod mixer_stems;
mod pair_buttons;
mod pair_meters;
mod pair_progress;
mod pane_rows;
mod phone_edges;
mod phone_four;
mod phone_touch;
mod track_list;
mod trash;

/// The labels of the library's two buttons, which stand in the phone's
/// island strip.
const ISLAND_BUTTONS: [&str; 3] = ["<", ">", "Cards"];

/// The phones to check: an iPhone 16 Pro, the smallest and the biggest, held wide.
const PHONES: [(f32, f32); 3] = [(874.0, 402.0), (812.0, 375.0), (932.0, 430.0)];

#[test]
fn only_a_phone_is_zoomed() {
    for (w, high) in PHONES {
        let native = egui::vec2(w, high);
        let h = phone_of("zoom-phone", native);
        assert!(crate::phone::on(&h.ctx));
        assert_eq!(
            h.ctx.zoom_factor().to_bits(),
            crate::phone::zoom_for(native, true).to_bits()
        );
    }
    for size in [egui::vec2(1180.0, 820.0), egui::vec2(820.0, 1180.0)] {
        let h = sized("zoom-tablet", size);
        assert!(!crate::phone::on(&h.ctx));
        assert_eq!(
            h.ctx.zoom_factor().to_bits(),
            crate::theme::TOUCH_ZOOM.to_bits()
        );
    }
    // A desktop window, even a small one, keeps its size.
    let mut h = themed("zoom-desktop");
    h.screen = egui::vec2(700.0, 400.0);
    settle(&mut h);
    assert!(!crate::phone::on(&h.ctx));
    assert_eq!(
        h.ctx.zoom_factor().to_bits(),
        crate::theme::TOUCH_ZOOM.to_bits()
    );
}

#[test]
fn the_sources_and_cards_buttons_stand_in_the_phones_island() {
    let mut h = phone("sources-phone");
    tap(&mut h, "Library");
    let (left, bottom) = (
        62.0 / crate::phone::PHONE_ZOOM,
        21.0 / crate::phone::PHONE_ZOOM,
    );
    let look = |h: &mut Harness| {
        for _ in 0..3 {
            frame_with_insets(h, left, bottom);
        }
        frame_with_insets(h, left, bottom)
    };
    let find = |texts: &[(String, egui::Rect)], label: &str| {
        texts
            .iter()
            .filter(|(t, _)| t == label)
            .map(|(_, r)| *r)
            .collect::<Vec<_>>()
    };
    let tap_at = |h: &mut Harness, at: egui::Pos2| {
        click(h, at, egui::PointerButton::Primary);
        frame_with_insets(h, left, bottom);
    };
    let texts = look(&mut h);
    // Icons, no text: the island's strip at the screen's left holds the fold
    // button over the Cards button, each in half of its height.
    let high = h.screen.y;
    let strip = |n: f32| egui::pos2(left / 2.0, high * (0.25 + 0.5 * n));
    assert_eq!(find(&texts, "LIBRARY").len(), 1);
    tap_at(&mut h, strip(0.0));
    assert!(h.app.browser.sources_hidden(), "the fold button folds");
    let texts = look(&mut h);
    assert!(texts.iter().all(|(t, _)| t != "LIBRARY"));
    tap_at(&mut h, strip(0.0));
    assert!(!h.app.browser.sources_hidden(), "and unfolds");
    let before = h.app.settings.match_cards;
    tap_at(&mut h, strip(1.0));
    assert_ne!(h.app.settings.match_cards, before, "the cards button");
}

/// Texts of a screen that are not on it, but in the column's scrolling list.
fn lost_texts(h: &mut Harness, left: f32, bottom: f32) -> Vec<String> {
    for _ in 0..4 {
        frame_with_insets(h, left, bottom);
    }
    let texts = frame_with_insets(h, left, bottom);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen);
    let column = h.screen.x - 150.0;
    texts
        .into_iter()
        .filter(|(t, r)| !t.is_empty() && !screen.contains_rect(*r) && r.min.x < column)
        .map(|(t, r)| format!("{t}@{:.0},{:.0}", r.min.x, r.min.y))
        .collect()
}

#[test]
fn every_phone_screen_fits_with_the_safe_area() {
    let (left, bottom) = (
        59.0 / crate::phone::PHONE_ZOOM,
        21.0 / crate::phone::PHONE_ZOOM,
    );
    for (w, high) in PHONES {
        for (name, main, slide) in [
            ("mixer", false, None),
            ("deck", false, Some(Slide::Deck(0))),
            ("main", true, None),
            ("library", false, Some(Slide::Library)),
        ] {
            let mut h = phone_of("fits", egui::vec2(w, high));
            h.app.settings.deck_count = 4;
            h.app.settings.main_four = true;
            settle(&mut h);
            h.app.settings.hub_main = main;
            h.app.hub_slide = slide;
            let lost = lost_texts(&mut h, left, bottom);
            // The library's own list may run past its foot (it scrolls).
            let lost: Vec<_> = lost
                .into_iter()
                .filter(|t| {
                    // (The smallest screens scroll their controls: `Desktop
                    // layout`, which an iPhone has not, is reached by
                    // scrolling, under the six buttons of four decks.)
                    // (The clock and the meters under the controls are
                    // reached by scrolling when the column is full.)
                    let foot = ["13:37", "Audio load", "GPU"]
                        .iter()
                        .any(|f| t.starts_with(f));
                    let scrolled = high < 450.0 && t.starts_with("Desktop layout");
                    // (The import button stands in the list, under
                    // FOLDERS: where it falls depends on the rows above it,
                    // one fewer without the system's music library, and
                    // without the empty lists, which hide.)
                    let library = name == "library"
                        && (t.starts_with("Tagging")
                            || t.starts_with("Duplicates")
                            || t.starts_with("Import from USB")
                            || t.starts_with("AUTO")
                            || t.starts_with("Desktop layout"));
                    !(foot || scrolled || library)
                })
                .collect();
            assert!(
                lost.is_empty(),
                "{w}x{high} {name}: off the screen: {lost:?}"
            );
            let texts = frame_with_insets(&mut h, left, bottom);
            let leftmost = texts
                .iter()
                // (The library's two buttons stand in the island's strip.)
                .filter(|(t, _)| !t.is_empty() && t != "♪" && !ISLAND_BUTTONS.contains(&t.as_str()))
                .map(|(_, r)| r.min.x)
                .fold(f32::MAX, f32::min);
            // The library's list may come nearer the corner (the screen's
            // corner radius, `phone_margins`), the controls never.
            let floor = if name == "library" {
                crate::phone::test_metrics().corner
            } else {
                left
            };
            assert!(
                leftmost >= floor - 1.0,
                "{w}x{high} {name}: text at {leftmost} under the notch"
            );
            let decks_bottom = h.app.drawn_rows[0]
                .decks
                .iter()
                .filter_map(|(_, rect, _)| rect.map(|r| r.bottom()))
                .fold(0.0, f32::max);
            assert!(
                decks_bottom <= h.screen.y + 1.0,
                "{w}x{high} {name}: a deck ends at {decks_bottom}"
            );
        }
    }
}

#[test]
fn a_phone_shows_two_decks_on_the_main_screen_and_no_button_for_four() {
    let mut h = phone("main-phone");
    h.app.settings.deck_count = 4;
    h.app.settings.hub_main = true;
    h.app.settings.main_four = true;
    settle(&mut h);
    assert_eq!(h.app.drawn_rows[0].decks.len(), 2);
    let texts = frame_with_texts(&mut h);
    assert!(texts.iter().all(|(t, _)| !t.ends_with("decks")));
    // The tablet keeps its four.
    let mut t = tablet("main-tablet");
    t.app.settings.deck_count = 4;
    t.app.settings.hub_main = true;
    t.app.settings.main_four = true;
    settle(&mut t);
    assert_eq!(t.app.drawn_rows[0].decks.len(), 4);
}

#[test]
fn a_phones_deck_screen_stands_one_wave_over_its_deck() {
    let mut h = phone("deck-phone");
    h.app.settings.deck_count = 4;
    settle(&mut h);
    h.app.hub_slide = Some(Slide::Deck(1));
    settle(&mut h);
    let card = h.app.decks[1].card_rect().expect("drawn");
    assert!(card.bottom() <= h.screen.y + 1.0, "{card:?}");
    assert!(
        card.height() >= 200.0,
        "the deck keeps its height: {card:?}"
    );
}

#[test]
fn the_three_column_strips_spread_over_the_card_they_are_given() {
    let mut h = tablet("hub-three");
    h.app.settings.deck_count = 4;
    h.app.settings.hub_main = false;
    settle(&mut h);
    let mixer = h.app.drawn_rows[0].mixer.as_ref().expect("the mixer");
    let spare = mixer.card.width() - mixer.strips.width();
    assert!(
        spare <= crate::mixer_layout::CARD_MARGINS + 2.0,
        "the strips fill the card: {spare} points left over"
    );
}

/// The Library tab and the column's buttons stand over each other: the
/// centres of the tab and of the gear (the column's first button not on a
/// side screen) are on one vertical.
fn library_tab_off_column(h: &mut Harness) -> f32 {
    settle(h);
    let tab = frame_with_texts(h)
        .into_iter()
        .filter(|(text, _)| text == "Library")
        .map(|(_, rect)| rect.center())
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .expect("the Library tab");
    (tab.x - h.app.hub_gear.center().x).abs()
}

#[test]
fn the_library_tab_stands_over_the_buttons_column_in_mixer_mode() {
    for count in [2, 4] {
        for name in ["tablet", "phone", "small hub"] {
            let mut h = match name {
                "tablet" => tablet("tab-tablet"),
                "phone" => phone("tab-phone"),
                _ => hub("tab-hub"),
            };
            h.app.settings.deck_count = count;
            h.app.settings.hub_main = false;
            let off = library_tab_off_column(&mut h);
            // (A phone's column has its gear in the foot row, small.)
            if name != "tablet" {
                continue;
            }
            assert!(off <= 1.0, "{name}, {count} decks: the tab is {off} off");
        }
    }
}

#[test]
fn the_deck_tabs_are_as_wide_as_the_mixer_card_so_the_buttons_after_them_line_up() {
    let mut h = tablet("tabs-width");
    h.app.settings.deck_count = 4;
    settle(&mut h);
    let card = h.app.drawn_rows[0].mixer.as_ref().expect("the mixer").card;
    let texts = frame_with_texts(&mut h);
    let main = texts
        .iter()
        .filter(|(t, _)| t == "Mixer")
        .map(|(_, r)| r.center().x)
        .fold(f32::MAX, f32::min);
    // The Main tab stands over the master strip, right of the card.
    assert!(main > card.right(), "{main} over {card:?}");
}

/// A button's top is this far over the top of its text (the way-out button's).
const BUTTON_TEXT_INSET: f32 = 20.0;

/// How far down the column's controls reach on a phone with the safe area:
/// the lowest shape of the column above its foot (the clock, the meters and
/// a desktop's way-out button, which a scroll reaches).
fn column_bottom(h: &mut Harness, (left, bottom): (f32, f32)) -> f32 {
    fn rects(shape: &egui::Shape, out: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| rects(s, out)),
            other => out.push(other.visual_bounding_rect()),
        }
    }
    for _ in 0..4 {
        frame_with_insets(h, left, bottom);
    }
    let texts = frame_with_insets(h, left, bottom);
    let way_out = texts
        .iter()
        .filter(|(t, _)| ["Desktop layout", "13:37", "Audio load"].contains(&t.as_str()))
        .map(|(_, r)| r.top())
        .fold(f32::MAX, f32::min);
    let mut audio = vec![0.0; 2 * 512];
    h.renderer.render(&mut audio, 2, None);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        safe_area_insets: Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
            left,
            right: left,
            top: 0.0,
            bottom,
        })),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let output = h.ctx.run_ui(input, |ui| app.frame(ui));
    let mut found = Vec::new();
    output
        .shapes
        .iter()
        .for_each(|c| rects(&c.shape, &mut found));
    found
        .into_iter()
        .filter(|r| {
            r.is_finite()
                && r.min.x >= h.screen.x - 150.0
                && r.width() < 150.0
                && r.height() < 400.0
        })
        .filter(|r| r.top() < way_out - BUTTON_TEXT_INSET)
        .map(|r| r.bottom())
        .fold(0.0, f32::max)
}

#[test]
fn the_columns_controls_fit_on_a_phone_without_a_scroll() {
    let insets = (
        59.0 / crate::phone::PHONE_ZOOM,
        21.0 / crate::phone::PHONE_ZOOM,
    );
    for (w, high) in PHONES {
        for (name, main) in [("mixer", false), ("main", true)] {
            let mut h = phone_of("column-fits", egui::vec2(w, high));
            // The tools are on the column's other side.
            h.app.phone_column = crate::app::PhoneColumn::Tools;
            h.app.settings.deck_count = 4;
            h.app.settings.hub_main = main;
            settle(&mut h);
            if high < 390.0 {
                // (The smallest screen scrolls its controls.)
                continue;
            }
            let bottom = column_bottom(&mut h, insets);
            assert!(
                bottom <= h.screen.y - crate::phone::test_metrics().edge + 1.0,
                "{w}x{high} {name}: the controls reach {bottom} of {}",
                h.screen.y - crate::phone::test_metrics().edge
            );
            // AUTO and MASTER are both on the screen, on one row.
            let texts = frame_with_insets(&mut h, insets.0, insets.1);
            let find = |label: &str| {
                texts
                    .iter()
                    .find(|(t, r)| t == label && r.min.x > h.screen.x - 190.0 - insets.0)
                    .map(|(_, r)| *r)
            };
            let (auto, master) = (find("AUTO").expect("AUTO"), find("MASTER").expect("MASTER"));
            assert!(auto.right() < master.left(), "AUTO beside MASTER");
            assert!((auto.center().y - master.center().y).abs() < 1.0);
            assert!(master.right() <= h.screen.x - insets.0, "{master:?}");
        }
    }
}

#[test]
fn a_phones_tempo_box_shares_the_gears_row_and_its_meters_stand_under_master() {
    use crate::features::Feature;
    let insets = (
        59.0 / crate::phone::PHONE_ZOOM,
        21.0 / crate::phone::PHONE_ZOOM,
    );
    // Link and REC in the column: the gear starts a row with two cells free.
    let mut h = phone_of("tempo-row", egui::vec2(874.0, 402.0));
    // The tools are on the column's other side.
    h.app.phone_column = crate::app::PhoneColumn::Tools;
    h.app.settings.features = h
        .app
        .settings
        .features
        .with(Feature::ExternalSync, true)
        .with(Feature::MixRecorder, true);
    h.app.settings.clock_source_link = true;
    settle(&mut h);
    let texts = frame_with_insets(&mut h, insets.0, insets.1);
    let column = |t: &(String, egui::Rect)| t.1.min.x > h.screen.x - 190.0 - insets.0;
    let find = |label: &str| {
        texts
            .iter()
            .find(|t| t.0.contains(label) && column(t))
            .map(|t| t.1)
    };
    let tempo = find(".00").expect("the tempo box's number");
    let auto = find("AUTO").expect("AUTO");
    assert!(
        tempo.top() > auto.bottom(),
        "the tempo stands at the column's foot, under AUTO"
    );
    assert!(
        find("GPU").is_none(),
        "the meters are on the pages side only"
    );
}

#[test]
fn a_phones_mixer_has_no_crossfader_and_a_tablets_keeps_it() {
    let mut p = phone("xf-phone");
    p.app.settings.show_crossfader = true;
    p.app.settings.deck_count = 4;
    settle(&mut p);
    let room = (788.0, 400.0);
    let (_, on_phone, _, least_phone) = p.app.hub_mixer(room, true);
    let (_, on_tablet, _, least_tablet) = p.app.hub_mixer(room, false);
    assert!(!on_phone.crossfader, "no crossfader row on a phone");
    assert!(on_tablet.crossfader, "the tablet keeps it");
    assert!(
        least_phone < least_tablet,
        "{least_phone} is not under {least_tablet}"
    );
    // The setting itself is untouched.
    assert!(p.app.settings.show_crossfader);
    // Drawn: the phone's frame has the mixer without the row.
    let mixer = p.app.drawn_rows[0].mixer.as_ref().expect("the mixer").card;
    let mut t = tablet("xf-tablet");
    t.app.settings.show_crossfader = true;
    t.app.settings.deck_count = 4;
    settle(&mut t);
    assert!(t.app.drawn_rows[0].mixer.is_some());
    assert!(mixer.height() > 0.0);
}

#[test]
fn a_phones_preferences_stop_at_the_column_whose_gear_closes_them() {
    let mut h = phone("hub-prefs-done");
    // The tools are on the column's other side.
    h.app.phone_column = crate::app::PhoneColumn::Tools;
    h.app.prefs.open = true;
    h.frame();
    let texts = frame_with_texts(&mut h);
    assert!(texts.iter().all(|(t, _)| t != "Done" && t != "Preferences"));
    // Preferences open on Audio: its heading, left of the column.
    let heading = texts
        .iter()
        .filter(|(t, _)| t == "Audio")
        .map(|(_, r)| *r)
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("the page heading is drawn");
    let gear = h.app.hub_gear;
    assert!(gear.is_positive(), "the column's gear is drawn");
    assert!(heading.right() < gear.left());
    assert!(
        h.app.hub_back == egui::Rect::NOTHING,
        "no back button drawn"
    );
    click(&mut h, gear.center(), egui::PointerButton::Primary);
    h.frame();
    assert!(!h.app.prefs.open, "the gear closes the screen");
}

#[test]
fn a_tablets_preferences_have_no_done_and_the_column_goes_back() {
    let mut h = tablet("hub-prefs-column");
    h.app.settings.hub_main = true;
    settle(&mut h);
    h.app.prefs.open = true;
    settle(&mut h);
    let texts = frame_with_texts(&mut h);
    assert!(texts.iter().all(|(t, _)| t != "Done"), "no Done button");
    let library = button(&mut h, "Library");
    click(&mut h, library, egui::PointerButton::Primary);
    h.frame();
    assert!(!h.app.prefs.open, "the column leaves the preferences");
    assert_eq!(h.app.hub_slide, Some(Slide::Library));
    // The shown screen's own button goes back to it, not past it.
    h.app.prefs.open = true;
    settle(&mut h);
    let library = button(&mut h, "Library");
    click(&mut h, library, egui::PointerButton::Primary);
    h.frame();
    assert!(!h.app.prefs.open);
    assert_eq!(h.app.hub_slide, Some(Slide::Library));
}

#[test]
fn the_touch_fx_page_has_mode_and_deck_buttons_for_each_unit() {
    use fades_engine::FxMode;
    let mut h = phone("fx-page-buttons");
    h.app.settings.deck_count = 4;
    h.app.settings.fx_units = 2;
    settle(&mut h);
    h.app.hub_slide = Some(Slide::Fx);
    settle(&mut h);
    let texts = frame_with_texts(&mut h);
    let first = |label: &str, below: f32| {
        texts
            .iter()
            .filter(|(t, r)| t == label && r.top() > below - 1.0)
            .map(|(_, r)| r.center())
            .min_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)))
            .unwrap_or_else(|| panic!("no {label} button"))
    };
    let top = texts
        .iter()
        .find(|(t, _)| t == "FX1")
        .map(|(_, r)| r.top())
        .expect("FX1");
    for label in ["Group", "Single", "A", "B", "C", "D"] {
        first(label, top);
    }
    assert_eq!(h.app.fx.modes()[0], FxMode::Group);
    let single = first("Single", top);
    click(&mut h, single, egui::PointerButton::Primary);
    h.frame();
    assert_eq!(
        h.app.fx.modes()[0],
        FxMode::Single,
        "the mode button sets it"
    );
    assert!(!h.app.fx.assigned(0, 2));
    let texts = frame_with_texts(&mut h);
    let c = texts
        .iter()
        .filter(|(t, r)| t == "C" && r.top() > top - 1.0)
        .map(|(_, r)| r.center())
        .min_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)))
        .expect("C");
    click(&mut h, c, egui::PointerButton::Primary);
    h.frame();
    assert!(
        h.app.fx.assigned(0, 2),
        "the deck button sends deck C to FX 1"
    );
}

#[test]
fn the_fx_page_comes_up_for_the_hardware_and_goes_back_after_one_second() {
    use fades_control::Action;
    let mut h = phone("fx-page");
    h.app.settings.hub_main = true;
    settle(&mut h);
    h.press(Action::FxKnob { unit: 0, knob: 0 });
    assert_eq!(h.app.hub_slide, Some(Slide::Fx));
    h.frame();
    assert_eq!(h.app.hub_slide, Some(Slide::Fx), "it stays a moment");
    h.app.fx_back = h
        .app
        .fx_back
        .map(|(from, _)| (from, std::time::Instant::now()));
    h.frame();
    assert_eq!(h.app.hub_slide, None, "and goes back to where it was");
}

#[test]
fn an_fx_page_opened_by_hand_does_not_go_back_by_itself() {
    use fades_control::Action;
    let mut h = phone("fx-page-hand");
    settle(&mut h);
    h.app.hub_slide = Some(Slide::Fx);
    h.press(Action::FxKnob { unit: 0, knob: 0 });
    assert!(h.app.fx_back.is_none());
    h.frame();
    assert_eq!(h.app.hub_slide, Some(Slide::Fx));
}

#[test]
fn a_load_goes_back_to_the_view_the_library_came_from_or_to_the_one_with_the_deck() {
    let mut h = phone("load-return");
    h.app.settings.deck_count = 4;
    h.app.settings.hub_main = true;
    h.app.settings.main_cd = false;
    settle(&mut h);
    h.app.hub_slide = Some(Slide::Library);
    h.app.hub_before_library = None;
    h.app.show_deck_after_load(1);
    assert_eq!(h.app.hub_slide, None, "back to the decks screen");
    assert!(!h.app.settings.main_cd, "B is on the A/B pair");
    h.app.hub_slide = Some(Slide::Library);
    h.app.show_deck_after_load(3);
    assert_eq!(h.app.hub_slide, None);
    assert!(h.app.settings.main_cd, "D is on the other pair: C/D shows");
    h.app.settings.hub_main = false;
    h.app.hub_slide = Some(Slide::Library);
    h.app.hub_before_library = Some(Slide::Deck(0));
    h.app.show_deck_after_load(2);
    assert_eq!(
        h.app.hub_slide,
        Some(Slide::Deck(2)),
        "the deck's own screen"
    );
    h.app.hub_slide = Some(Slide::Library);
    h.app.hub_before_library = None;
    h.app.show_deck_after_load(2);
    assert_eq!(
        h.app.hub_slide, None,
        "back to the mixer, which shows every deck"
    );
}

#[test]
fn the_cue_buttons_load_while_the_library_shows() {
    use fades_control::Action;
    let mut h = phone("cue-loads");
    settle(&mut h);
    assert!(!h.app.browsing());
    h.app.hub_slide = Some(Slide::Library);
    assert!(h.app.browsing());
    h.press(Action::Cue { deck: 0 });
    assert!(
        h.app.decks[0].track_id().is_none(),
        "nothing selected, nothing loads; and no cue was played"
    );
}

#[test]
fn the_fx_page_ignores_the_browser_encoders_company_and_a_knobs_jitter() {
    use fades_control::{Action, Trigger};
    use std::time::{Duration, Instant};
    let mut g = crate::app::FxPageGuard::default();
    let t = Instant::now();
    let fx = Action::FxKnob { unit: 0, knob: 0 };
    assert!(g.deliberate(Action::FxOn { unit: 0 }, Trigger::Press, t));
    assert!(
        !g.deliberate(Action::FxOn { unit: 0 }, Trigger::Release, t),
        "a release"
    );
    assert!(
        !g.deliberate(fx, Trigger::Set(0.50), t),
        "the first value is a baseline"
    );
    assert!(!g.deliberate(fx, Trigger::Set(0.51), t), "jitter");
    assert!(g.deliberate(fx, Trigger::Set(0.60), t), "a real move");
    g.deliberate(Action::BrowserExpand, Trigger::Press, t);
    assert!(
        !g.deliberate(
            Action::FxOn { unit: 0 },
            Trigger::Press,
            t + Duration::from_millis(100)
        ),
        "right after the encoder"
    );
    assert!(g.deliberate(
        Action::FxOn { unit: 0 },
        Trigger::Press,
        t + Duration::from_secs(2)
    ));
}

#[test]
fn the_fx_page_takes_an_arriving_controllers_knobs_as_they_stand() {
    use fades_control::{Action, Trigger};
    use std::time::{Duration, Instant};
    let mut g = crate::app::FxPageGuard::default();
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let knob = |knob| Action::FxKnob { unit: 0, knob };
    g.controllers(["S4"].into_iter());
    assert!(!g.deliberate(knob(0), Trigger::Set(0.2), at(0)));
    assert!(g.deliberate(knob(0), Trigger::Set(0.4), at(2000)), "turned");
    // Still there: nothing is forgotten.
    g.controllers(["S4"].into_iter());
    assert!(g.deliberate(knob(0), Trigger::Set(0.6), at(2100)));
    // Gone and back, its first values late and settling.
    g.controllers(std::iter::empty());
    g.controllers(["S4"].into_iter());
    assert!(!g.deliberate(knob(0), Trigger::Set(0.0), at(9000)), "first");
    assert!(!g.deliberate(knob(0), Trigger::Set(0.9), at(9050)), "real");
    assert!(!g.deliberate(knob(1), Trigger::Set(0.5), at(9060)));
    assert!(!g.deliberate(knob(0), Trigger::Set(0.9), at(10_000)));
    assert!(
        g.deliberate(knob(0), Trigger::Set(0.8), at(10_100)),
        "turned"
    );
    // A press is a press, however new the controller is.
    g.controllers(["S4", "X1"].into_iter());
    assert!(g.deliberate(Action::FxOn { unit: 0 }, Trigger::Press, at(10_200)));
}

#[test]
fn the_phones_main_screen_does_not_change_from_frame_to_frame() {
    for (w, high) in PHONES {
        for (count, cd) in [(2, false), (4, false), (4, true)] {
            let mut h = phone_of("steady-main", egui::vec2(w, high));
            h.app.settings.deck_count = count;
            h.app.settings.main_cd = cd;
            let (left, bottom) = (
                62.0 / crate::phone::PHONE_ZOOM,
                21.0 / crate::phone::PHONE_ZOOM,
            );
            for _ in 0..8 {
                frame_with_insets(&mut h, left, bottom);
            }
            let mut last = without_live_readings(frame_with_insets(&mut h, left, bottom));
            for n in 0..12 {
                let now = without_live_readings(frame_with_insets(&mut h, left, bottom));
                assert_eq!(now, last, "{w}x{high} {count} {cd}: frame {n} differs");
                last = now;
            }
        }
    }
}

#[test]
fn two_decks_on_main_reach_down_to_the_home_indicators_bar() {
    // The iPad's home indicator inset is 20 pt: the last deck leaves only the
    // bar (8 pt), whatever the count of decks, not the whole inset.
    let mut h = tablet("hub-two-foot");
    h.app.settings.deck_count = 2;
    h.app.settings.hub_main = true;
    for _ in 0..8 {
        lowest_wide_shape(&mut h);
    }
    let last = h.app.drawn_rows[0]
        .decks
        .iter()
        .filter_map(|(_, rect, _)| rect.map(|r| r.bottom()))
        .fold(0.0, f32::max);
    assert!(
        last >= h.screen.y - 8.0 - 1.0 && last <= h.screen.y - 8.0 + 1.0,
        "the last deck ends at {last} of {}",
        h.screen.y
    );
}

#[test]
fn the_preferences_screen_stops_at_the_column_and_keeps_its_pages_in_the_safe_area() {
    let mut h = phone("hub-prefs-full");
    h.app.prefs.open = true;
    let (left, bottom) = (44.0, 20.0);
    frame_with_insets(&mut h, left, bottom);
    let texts = frame_with_insets(&mut h, left, bottom);
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen);
    let inner = crate::prefs::screen_inner(
        full,
        egui::epaint::MarginF32 {
            left,
            right: left,
            top: 0.0,
            bottom,
        },
    );
    assert_eq!(inner.min.x, left);
    assert_eq!(inner.max.y, full.max.y - bottom);
    let heading = texts
        .iter()
        .find(|(t, _)| t == "Audio")
        .expect("the page heading is drawn")
        .1;
    assert!(
        inner.contains_rect(heading),
        "{heading:?} is inside {inner:?}"
    );
    assert!(
        heading.right() < h.app.hub_gear.left(),
        "it stops at the column"
    );
}

#[test]
fn the_phones_clock_and_battery_stand_in_the_pages_column_over_the_tempo_and_in_the_safe_area() {
    for (w, high) in PHONES {
        let mut h = phone_of("hub-status", egui::vec2(w, high));
        h.app.status_source = || crate::status_bar::Status {
            battery: Some(crate::status_bar::Battery {
                percent: 82,
                charging: false,
            }),
            ..crate::status_bar::fixed()
        };
        let (left, bottom) = (
            62.0 / crate::phone::PHONE_ZOOM,
            21.0 / crate::phone::PHONE_ZOOM,
        );
        for _ in 0..4 {
            frame_with_insets(&mut h, left, bottom);
        }
        let texts = frame_with_insets(&mut h, left, bottom);
        let find = |label: &str| {
            texts
                .iter()
                .find(|(t, _)| t == label)
                .map_or_else(|| panic!("{w}x{high}: no {label} drawn"), |(_, r)| *r)
        };
        let (library, clock, battery) = (find("Library"), find("13:37"), find("82%"));
        let tempo = texts
            .iter()
            .find(|(t, _)| t.ends_with(".00"))
            .map(|(_, r)| *r)
            .expect("the tempo");
        for r in [clock, battery] {
            assert!(
                r.top() >= library.bottom(),
                "{w}x{high}: {r:?} over the pages"
            );
            assert!(
                r.bottom() <= tempo.top(),
                "{w}x{high}: {r:?} under the tempo"
            );
        }
        let top = h.screen.y - bottom;
        let right = h.screen.x - left;
        for r in [clock, battery] {
            assert!(r.bottom() <= top, "{w}x{high}: {r:?} below the safe area");
            assert!(r.right() <= right, "{w}x{high}: {r:?} past the right edge");
            assert!(
                r.left() >= right - 150.0 && library.left() > right - 150.0,
                "{w}x{high}: {r:?} out of the column"
            );
        }
        assert!(clock.right() <= battery.left(), "{w}x{high}: overlap");
    }
}
