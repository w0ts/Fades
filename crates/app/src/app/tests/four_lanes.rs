//! Four decks, four big waveforms: with the big waveform above the decks,
//! every deck on screen has its lane there, whatever its size (the User,
//! 2026-12-22: "4 deck => 4 big waveforms"). The User's screen: A and B
//! Full, C empty and D playing, both Micro, the big waveform above.

use eframe::egui::Rect;

use super::cues::{frame_with, texts};
use super::layout::themed;
use super::track_sections::track_with_map;
use super::{Harness, WAIT, pause};
use crate::deck_view::{BigView, DeckSize, WaveAbove};

/// `count` decks: A and B Full, C and D at `small`, the decks' one big
/// view `view` at `wave`, the rows interleaved or not.
fn decks(
    count: usize,
    (wave, view): (WaveAbove, BigView),
    small: DeckSize,
    paired: bool,
) -> Harness {
    let mut h = themed("four-lanes");
    h.app.settings.deck_count = count;
    for (d, deck) in h.app.decks.iter_mut().enumerate().take(4) {
        let size = if d < 2 { DeckSize::Full } else { small };
        let parts = deck
            .parts()
            .with_big_view(view)
            .with_position(wave)
            .with_paired_lanes(paired);
        deck.set_layout(size, parts);
    }
    for _ in 0..3 {
        h.frame();
    }
    h
}

/// Which of the four decks draw a lane above the decks.
fn lanes(h: &Harness) -> Vec<bool> {
    h.app.decks[..4]
        .iter()
        .map(|d| d.strip_rect().is_some())
        .collect()
}

/// Loads the test track with its sections on deck D.
fn load_on_d(h: &mut Harness) {
    let id = track_with_map(h);
    h.app.load_from_library(3, id);
    h.until("deck D loads", |app| app.decks[3].track_id() == Some(id));
    h.until_engine("the engine has D's track and its grid", |state| {
        state.decks[3].loaded && state.decks[3].grid.is_some()
    });
    h.until("D shows its sections", |app| {
        app.decks[3].section_starts().len() == 3
    });
}

/// Whether a frame paints `text` inside `rect` (waiting for it a while).
fn painted_in(h: &mut Harness, text: &str, rect: Rect) -> bool {
    let start = std::time::Instant::now();
    loop {
        let found = texts(&frame_with(h, Vec::new()))
            .into_iter()
            .any(|(t, at)| t == text && rect.contains(at.center()));
        if found || start.elapsed() > WAIT {
            return found;
        }
        pause();
    }
}

#[test]
fn four_lanes_for_four_decks_of_any_size() {
    for small in [DeckSize::Micro, DeckSize::Essential, DeckSize::Full] {
        for wave in [WaveAbove::Small, WaveAbove::Big] {
            for view in [BigView::Waveform, BigView::StemLanes] {
                for paired in [false, true] {
                    let what = format!("C/D {small:?}, {wave:?} {view:?}, paired {paired}");
                    let h = decks(4, (wave, view), small, paired);
                    assert_eq!(lanes(&h), [true; 4], "{what}: four lanes");
                }
            }
        }
    }
}

/// The User's screen: D's lane shows its track, C's lane is there empty.
#[test]
fn four_lanes_d_s_lane_draws_its_track() {
    for paired in [false, true] {
        let mut h = decks(
            4,
            (WaveAbove::Big, BigView::Waveform),
            DeckSize::Micro,
            paired,
        );
        load_on_d(&mut h);
        assert_eq!(lanes(&h), [true; 4], "paired {paired}: four lanes");
        let lane = h.app.decks[3].strip_rect().expect("D's lane");
        assert!(
            painted_in(&mut h, "Intro", lane),
            "paired {paired}: D's track in its lane {lane:?}"
        );
    }
}

#[test]
fn four_lanes_two_decks_two_lanes() {
    for small in [DeckSize::Micro, DeckSize::Full] {
        let h = decks(2, (WaveAbove::Big, BigView::Waveform), small, false);
        assert_eq!(lanes(&h), [true, true, false, false], "{small:?}");
    }
}

/// In the deck or hidden (the decks' one setting): no lanes above.
#[test]
fn four_lanes_none_with_the_big_waveform_in_the_deck_or_hidden() {
    for (wave, view) in [
        (WaveAbove::Off, BigView::Waveform),
        (WaveAbove::Big, BigView::Off),
    ] {
        let h = decks(4, (wave, view), DeckSize::Micro, false);
        assert_eq!(lanes(&h), [false; 4], "{wave:?} {view:?}");
    }
}
