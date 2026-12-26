//! The Big View position action (M on the stock keyboard) and the panel's
//! sizes and places: the decks' one big view in the deck or above the
//! decks, a choice of its own that no size changes.

use eframe::egui;
use fades_control::{Action, Input, MappingSet};

use super::Harness;
use crate::deck_view::{BigWave, DeckSize};
use crate::prefs::Settings;

fn waves(h: &Harness) -> Vec<BigWave> {
    h.app.decks.iter().map(|d| d.parts().big_wave).collect()
}

fn sizes(h: &Harness) -> Vec<DeckSize> {
    h.app
        .decks
        .iter()
        .map(crate::deck_view::DeckView::size)
        .collect()
}

/// A click on the big waveform `wave` in deck `d`'s panel, carried to the
/// decks.
fn pick_big_wave(h: &mut Harness, d: usize, wave: BigWave) {
    h.app.decks[d].pick_big_wave(wave);
    h.app.share_deck_layout();
}

/// A click on the size `size` in deck `d`'s panel, carried to the decks.
fn pick_size(h: &mut Harness, d: usize, size: DeckSize) {
    h.app.decks[d].pick_size(size);
    h.app.share_deck_layout();
}

fn with_sizes(name: &str, all: [DeckSize; fades_engine::DECKS]) -> Harness {
    let mut h = Harness::new(name);
    h.app.settings.deck_sizes = all;
    h.app.restore_deck_layouts();
    h
}

#[test]
fn m_takes_the_big_view_in_and_out_of_the_deck_and_keeps_the_sizes() {
    let mut h = with_sizes("big-view-key", [DeckSize::Full; fades_engine::DECKS]);
    assert!(
        MappingSet::default_keyboard()
            .iter()
            .any(|m| m.input == Input::Key("M".into()) && m.action == Action::BigViewPosition),
        "M is mapped"
    );
    assert_eq!(waves(&h), [BigWave::Interleaved; 4], "above at first");
    h.press(Action::BigViewPosition);
    assert_eq!(waves(&h), [BigWave::InDeck; 4], "in the deck");
    h.press(Action::BigViewPosition);
    assert_eq!(waves(&h), [BigWave::Interleaved; 4], "out again");
    assert_eq!(h.app.settings.deck_sizes, [DeckSize::Full; 4], "sizes stay");
    h.press(Action::BigViewPosition);
    assert_eq!(waves(&h), [BigWave::InDeck; 4], "back in the deck");
    assert_eq!(sizes(&h), [DeckSize::Full; 4]);
}

#[test]
fn m_comes_back_from_the_deck_and_from_hidden_as_last_picked() {
    use BigWave::{Above, InDeck, Interleaved, Off};
    let mut h = with_sizes("big-view-key-out", [DeckSize::Full; fades_engine::DECKS]);
    // Each row keeps its own.
    pick_big_wave(&mut h, 0, Above);
    pick_big_wave(&mut h, 2, Interleaved);
    assert_eq!(waves(&h), [Above, Above, Interleaved, Interleaved]);
    h.press(Action::BigViewPosition);
    assert_eq!(waves(&h), [InDeck; 4]);
    h.press(Action::BigViewPosition);
    assert_eq!(waves(&h), [Above, Above, Interleaved, Interleaved]);
    pick_big_wave(&mut h, 0, Off);
    pick_big_wave(&mut h, 2, Off);
    h.press(Action::BigViewPosition);
    assert_eq!(waves(&h), [Above, Above, Interleaved, Interleaved]);
    assert_eq!(
        h.app.settings.deck_parts[3].last_above, Interleaved,
        "saved"
    );
}

#[test]
fn slash_switches_the_interleaving_and_period_is_free() {
    let mut h = with_sizes("interleave-key", [DeckSize::Full; fades_engine::DECKS]);
    let set = MappingSet {
        mappings: MappingSet::default_keyboard(),
        ..MappingSet::default()
    };
    h.app.controls = Some(crate::controls::Controls::detached_with(set));
    h.frame();
    assert_eq!(waves(&h), [BigWave::Interleaved; 4], "at first");
    h.tap_key(egui::Key::Slash);
    assert_eq!(waves(&h), [BigWave::Above; 4], "a strip per deck");
    h.tap_key(egui::Key::Period);
    assert_eq!(waves(&h), [BigWave::Above; 4], "no switch for the stems");
    h.tap_key(egui::Key::Slash);
    assert_eq!(waves(&h), [BigWave::Interleaved; 4]);
}

#[test]
fn a_size_and_the_big_waveform_leave_each_other_alone() {
    let mut h = with_sizes("big-view-sizes", [DeckSize::Full; fades_engine::DECKS]);
    for wave in BigWave::ALL {
        pick_big_wave(&mut h, 0, wave);
        assert_eq!(waves(&h)[..2], [wave; 2], "A's row");
        assert_eq!(waves(&h)[2..], [BigWave::Interleaved; 2], "C's row");
        for size in [DeckSize::Essential, DeckSize::Micro, DeckSize::Full] {
            pick_size(&mut h, 0, size);
            assert_eq!(sizes(&h)[..2], [size; 2], "{size:?}: A's row");
            assert_eq!(sizes(&h)[2..], [DeckSize::Full; 2], "{size:?}: C's row");
            assert_eq!(waves(&h)[..2], [wave; 2], "{size:?}: still {wave:?}");
        }
    }
}

#[test]
fn settings_saved_with_a_parallel_size_load_as_its_size_and_position() {
    let json = r#"{"deck_sizes": ["ParallelFull", "ParallelFull", "Micro", "Micro"]}"#;
    let (settings, rejected) = Settings::from_json(json);
    assert!(rejected.is_empty(), "{rejected:?}");
    let mut h = Harness::new("big-view-old-settings");
    h.app.settings.deck_sizes = settings.deck_sizes;
    h.app.settings.deck_parts = settings.deck_parts;
    h.app.restore_deck_layouts();
    assert_eq!(
        h.app.settings.deck_sizes,
        [
            DeckSize::Full,
            DeckSize::Full,
            DeckSize::Micro,
            DeckSize::Micro
        ]
    );
    assert_eq!(waves(&h), [BigWave::Interleaved; 4]);
    // Saved again, it reads the same.
    let saved = serde_json::to_string(&h.app.settings).unwrap();
    let (again, _) = Settings::from_json(&saved);
    assert_eq!(again.deck_sizes, h.app.settings.deck_sizes);
    assert_eq!(again.deck_parts, h.app.settings.deck_parts);
}
