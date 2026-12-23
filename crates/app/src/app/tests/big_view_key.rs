//! The Big View position action (M on the stock keyboard) and the panel's
//! sizes and positions: the decks' one big view in the deck or above the
//! decks, a choice of its own that no size changes.

use eframe::egui;
use fades_control::{Action, Input, MappingSet};

use super::Harness;
use crate::deck_view::{BigView, DeckSize, WaveAbove};
use crate::prefs::Settings;

fn positions(h: &Harness) -> Vec<WaveAbove> {
    h.app.decks.iter().map(|d| d.parts().position).collect()
}

fn sizes(h: &Harness) -> Vec<DeckSize> {
    h.app
        .decks
        .iter()
        .map(crate::deck_view::DeckView::size)
        .collect()
}

/// A click on the position `wave` in deck `d`'s panel, carried to the
/// decks.
fn pick_position(h: &mut Harness, d: usize, wave: WaveAbove) {
    h.app.decks[d].pick_position(wave);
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
    assert_eq!(positions(&h), [WaveAbove::Big; 4], "above at first");
    h.press(Action::BigViewPosition);
    assert_eq!(positions(&h), [WaveAbove::Off; 4], "in the deck");
    h.press(Action::BigViewPosition);
    assert_eq!(positions(&h), [WaveAbove::Big; 4], "out, big by default");
    assert_eq!(h.app.settings.deck_sizes, [DeckSize::Full; 4], "sizes stay");
    h.press(Action::BigViewPosition);
    assert_eq!(positions(&h), [WaveAbove::Off; 4], "back in the deck");
    assert_eq!(sizes(&h), [DeckSize::Full; 4]);
}

#[test]
fn m_remembers_the_strip_it_takes_the_big_view_out_to() {
    for out in [WaveAbove::Small, WaveAbove::Big] {
        let mut h = with_sizes("big-view-key-out", [DeckSize::Full; fades_engine::DECKS]);
        // Each row keeps its own: the two rows picked.
        pick_position(&mut h, 0, out);
        pick_position(&mut h, 2, out);
        assert_eq!(positions(&h), [out; 4]);
        h.press(Action::BigViewPosition);
        assert_eq!(positions(&h), [WaveAbove::Off; 4], "{out:?}: in the deck");
        h.press(Action::BigViewPosition);
        assert_eq!(positions(&h), [out; 4], "{out:?}: out again, as picked");
        assert_eq!(h.app.settings.deck_parts[3].above_size, out, "saved");
    }
}

#[test]
fn m_from_hidden_shows_the_big_view_out_in_the_strip_last_picked() {
    let mut h = with_sizes(
        "big-view-key-hidden",
        [
            DeckSize::Micro,
            DeckSize::Micro,
            DeckSize::Full,
            DeckSize::Full,
        ],
    );
    pick_position(&mut h, 2, WaveAbove::Small);
    pick_position(&mut h, 2, WaveAbove::Off);
    let hidden = h
        .app
        .settings
        .deck_parts
        .map(|p| p.with_big_view(BigView::Off));
    h.app.settings.deck_parts = hidden;
    h.app.restore_deck_layouts();
    h.press(Action::BigViewPosition);
    // Each row out in its own strip last picked: C/D's small, A/B's big.
    assert_eq!(
        positions(&h),
        [
            WaveAbove::Big,
            WaveAbove::Big,
            WaveAbove::Small,
            WaveAbove::Small
        ],
        "hidden: out"
    );
    assert!(
        h.app
            .decks
            .iter()
            .all(|d| d.parts().big_view != BigView::Off),
        "shown again on the four decks"
    );
    assert_eq!(
        sizes(&h),
        [
            DeckSize::Micro,
            DeckSize::Micro,
            DeckSize::Full,
            DeckSize::Full
        ],
        "Micro stays Micro"
    );
}

#[test]
fn period_switches_the_stem_lanes_and_slash_the_interleaving() {
    let looks = |h: &Harness| h.app.decks.each_ref().map(|d| d.parts().big_view);
    let mut h = with_sizes("stem-lanes-key", [DeckSize::Full; fades_engine::DECKS]);
    let set = MappingSet {
        mappings: MappingSet::default_keyboard(),
        ..MappingSet::default()
    };
    h.app.controls = Some(crate::controls::Controls::detached_with(set));
    h.frame();
    assert_eq!(looks(&h), [BigView::StemLanes; 4], "lanes by default");
    h.tap_key(egui::Key::Period);
    assert_eq!(looks(&h), [BigView::Waveform; 4], "one press: the waveform");
    assert_eq!(
        h.app.settings.deck_parts[3].big_view,
        BigView::Waveform,
        "saved"
    );
    h.tap_key(egui::Key::Period);
    assert_eq!(looks(&h), [BigView::StemLanes; 4], "the next: the lanes");
    let pairs = |h: &Harness| h.app.decks.each_ref().map(|d| d.parts().paired_lanes);
    let before = pairs(&h);
    h.tap_key(egui::Key::Slash);
    assert_eq!(pairs(&h), [!before[0]; 4], "slash: interleaved or not");
    assert_eq!(looks(&h), [BigView::StemLanes; 4], "the look stays");
    h.tap_key(egui::Key::Slash);
    assert_eq!(pairs(&h), before);
}

#[test]
fn a_size_never_moves_the_big_view() {
    let mut h = with_sizes("big-view-sizes", [DeckSize::Full; fades_engine::DECKS]);
    pick_size(&mut h, 0, DeckSize::Full);
    pick_position(&mut h, 0, WaveAbove::Big);
    assert_eq!(positions(&h), [WaveAbove::Big; 4]);
    for size in [
        DeckSize::Essential,
        DeckSize::Full,
        DeckSize::Micro,
        DeckSize::Full,
    ] {
        pick_size(&mut h, 0, size);
        assert_eq!(sizes(&h)[..2], [size; 2], "{size:?}: A's row");
        assert_eq!(sizes(&h)[2..], [DeckSize::Full; 2], "{size:?}: C's row");
        assert_eq!(positions(&h), [WaveAbove::Big; 4], "{size:?}: still big");
        assert_eq!(
            h.app.settings.deck_parts.map(|p| p.position),
            [WaveAbove::Big; 4]
        );
    }
}

#[test]
fn a_position_never_changes_a_size() {
    let mut h = with_sizes(
        "big-view-positions",
        [
            DeckSize::Micro,
            DeckSize::Micro,
            DeckSize::Essential,
            DeckSize::Essential,
        ],
    );
    for wave in [WaveAbove::Big, WaveAbove::Small, WaveAbove::Off] {
        pick_position(&mut h, 0, wave);
        assert_eq!(
            positions(&h)[..2],
            [wave; 2],
            "{wave:?}: the row's position"
        );
        assert_eq!(
            h.app.settings.deck_sizes,
            [
                DeckSize::Micro,
                DeckSize::Micro,
                DeckSize::Essential,
                DeckSize::Essential
            ],
            "{wave:?}"
        );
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
    assert_eq!(positions(&h), [WaveAbove::Big; 4]);
    assert_eq!(h.app.settings.deck_parts[0].above_size, WaveAbove::Big);
    // Saved again, it reads the same.
    let saved = serde_json::to_string(&h.app.settings).unwrap();
    let (again, _) = Settings::from_json(&saved);
    assert_eq!(again.deck_sizes, h.app.settings.deck_sizes);
    assert_eq!(again.deck_parts, h.app.settings.deck_parts);
}
