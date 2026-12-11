//! A phone's A/B/C/D button: all four decks on the main screen, with no
//! waves and no stem controls, on every phone; and that the phone's choice
//! and the iPad's saved one never move each other.

use eframe::egui;

use super::pair_buttons::{harness, shown, tap};
use super::{PHONES, frame_with_input, phone_of};
use crate::app::PhoneShows;

/// The phone's safe area (left, bottom) in the app's zoomed points.
fn insets() -> (f32, f32) {
    (
        59.0 / crate::phone::PHONE_ZOOM,
        21.0 / crate::phone::PHONE_ZOOM,
    )
}

fn frames(h: &mut super::Harness) -> Vec<(String, egui::Rect)> {
    let mut last = Vec::new();
    for _ in 0..8 {
        last = frame_with_input(h, insets(), Vec::new());
    }
    last
}

/// A phone showing its four decks.
fn four(name: &str, (w, high): (f32, f32)) -> super::Harness {
    let mut h = phone_of(name, egui::vec2(w, high));
    h.app.settings.deck_count = 4;
    h.app.settings.hub_main = true;
    h.app.phone_shows = PhoneShows::All;
    frames(&mut h);
    h
}

fn cards(h: &super::Harness) -> Vec<(usize, egui::Rect)> {
    let mut cards: Vec<_> = h.app.drawn_rows[0]
        .decks
        .iter()
        .map(|(d, r, _)| (*d, r.expect("drawn")))
        .collect();
    cards.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    cards
}

#[test]
fn the_phones_four_decks_stand_one_under_the_other_inside_the_screen_on_every_phone() {
    for phone in PHONES {
        let h = four("four-fit", phone);
        let cards = cards(&h);
        let order: Vec<usize> = cards.iter().map(|c| c.0).collect();
        // The mixer's order, the third deck over the first.
        assert_eq!(order, [2, 0, 1, 3], "{phone:?}");
        for pair in cards.windows(2) {
            assert!(
                // (The cards share their border's line.)
                pair[0].1.bottom() <= pair[1].1.top() + 1.5,
                "{phone:?}: {pair:?} overlap"
            );
        }
        let (first, last) = (cards[0].1, cards[3].1);
        assert!(
            first.top() >= -0.5,
            "{phone:?}: clipped at the top {first:?}"
        );
        // The last deck runs down to the screen's edge, its controls a
        // margin above it (as the two decks' do).
        assert!(
            last.bottom() <= h.screen.y + 1.0 && last.bottom() >= h.screen.y - 8.0,
            "{phone:?}: {last:?} does not end at the foot of {}",
            h.screen.y
        );
        for (deck, rect) in &cards {
            assert!(rect.right() <= h.screen.x, "{phone:?}: {deck} {rect:?}");
            let view = &h.app.decks[*deck];
            // Nothing the deck drew spilled out of the room it was given.
            assert!(view.overflow < 0.5, "{phone:?}: deck {deck} spills");
            // The deck is as tall as its own parts need: nothing squeezed.
            let least = view.perform_height(false, rect.width());
            assert!(
                rect.height() + 0.5 >= least,
                "{phone:?}: deck {deck} {} under its {least}",
                rect.height()
            );
        }
    }
}

#[test]
fn the_phones_four_decks_have_no_wave_and_a_pair_keeps_its_waves() {
    for phone in PHONES {
        let mut h = four("four-lean", phone);
        for d in 0..4 {
            let view = &h.app.decks[d];
            assert!(view.parallel_strip().is_none(), "{phone:?}: wave over {d}");
            assert!(view.strip_rect().is_none(), "{phone:?}: wave drawn for {d}");
        }
        // The pair has them again.
        h.app.phone_shows = PhoneShows::Pair;
        frames(&mut h);
        let waved = (0..2).any(|d| h.app.decks[d].parallel_strip().is_some());
        assert!(waved, "{phone:?}: a pair keeps its waves");
    }
}

#[test]
fn the_phones_four_decks_do_not_move_from_frame_to_frame() {
    let mut h = four("four-steady", PHONES[1]);
    let before = cards(&h);
    frames(&mut h);
    assert_eq!(before, cards(&h));
}

#[test]
fn the_phones_six_buttons_are_a_fingers_height_apart_and_on_the_screen() {
    for phone in PHONES {
        let h = four("four-column", phone);
        let row = crate::phone::Metrics::at(h.ctx.zoom_factor()).row;
        let mut h = h;
        let mut at = frame_with_input(&mut h, insets(), Vec::new());
        at.retain(|(t, _)| {
            ["A/B", "C/D", "A/B/C/D", "Library", "Mixer", "FX"].contains(&t.as_str())
        });
        at.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
        let labels: Vec<&str> = at.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(labels, ["A/B", "C/D", "A/B/C/D", "Mixer", "FX", "Library"]);
        for pair in at.windows(2) {
            assert!(
                pair[1].1.center().y - pair[0].1.center().y >= row,
                "{phone:?}: {pair:?}"
            );
        }
    }
}

#[test]
fn the_phones_choice_is_its_own_and_the_ipads_saved_one_never_touches_it() {
    // The iPad's saved four does not put a phone on four.
    let mut h = harness("phone-own", 4);
    h.app.settings.main_four = true;
    assert_eq!(shown(&h, true), (0, 2));
    assert_eq!(h.app.phone_shows, PhoneShows::Pair);
    // The phone's A/B/C/D shows four and saves nothing of the iPad's.
    h.app.settings.main_four = false;
    tap(&mut h, true, "A/B/C/D");
    assert_eq!(h.app.phone_shows, PhoneShows::All);
    assert_eq!(shown(&h, true), (0, 4));
    assert!(!h.app.settings.main_four, "the iPad's setting is untouched");
    assert_eq!(shown(&h, false), (0, 2), "an iPad is not moved by it");
    // A pair takes the phone back.
    tap(&mut h, true, "C/D");
    assert_eq!(h.app.phone_shows, PhoneShows::Pair);
    assert_eq!(shown(&h, true), (2, 2));
    tap(&mut h, true, "A/B/C/D");
    tap(&mut h, true, "A/B");
    assert_eq!(shown(&h, true), (0, 2));
    // And the iPad's button leaves the phone's choice alone.
    tap(&mut h, true, "A/B/C/D");
    tap(&mut h, false, "C/D");
    assert_eq!(h.app.phone_shows, PhoneShows::All);
    // Two decks: nothing to widen to.
    h.app.settings.deck_count = 2;
    assert_eq!(shown(&h, true), (0, 2));
}

#[test]
fn the_clock_stands_whole_in_the_column_or_not_at_all() {
    use crate::app::hub::status_fits;
    assert!(status_fits(100.0, 70.0, 29.4));
    assert!(!status_fits(100.0, 80.0, 29.4), "half cut: left out");
    assert!(status_fits(100.0, 70.6, 29.4), "to the edge, whole");
    for phone in PHONES {
        let mut h = phone_of("four-clock", egui::vec2(phone.0, phone.1));
        h.app.settings.deck_count = 4;
        frames(&mut h);
        for (t, r) in frames(&mut h) {
            if t == "13:37" {
                assert!(
                    r.bottom() <= h.screen.y,
                    "{phone:?}: the clock is cut {r:?}"
                );
            }
        }
    }
}
