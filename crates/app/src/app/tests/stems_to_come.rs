//! While a track's stems are separated, their controls stay greyed until
//! the first part is there: on the deck, its pads and the mixer.

use std::sync::Arc;

use eframe::egui::{self, PointerButton};
use fades_control::pad_modes::PadMode;
use fades_engine::{GrowingStems, STEMS, StemBlock};

use super::cues::click;
use super::layout::{frame_with_texts, themed};
use super::{Harness, click_wav};
use crate::deck_view::{BigView, StemPlace};

/// Deck A plays a plain track whose stems are to come, nothing separated
/// yet (there is no model here: the test hands over the parts).
fn stems_to_come(name: &str, screen: egui::Vec2) -> (Harness, Arc<GrowingStems>) {
    let mut h = themed(name);
    h.screen = screen;
    h.app.settings.deck_count = 2;
    h.app.settings.auto_analyze_on_load = false;
    let file = click_wav(&h.dir, "plain", 120, 6);
    let ids = h.app.browser.add_files(std::slice::from_ref(&file));
    h.app.load_from_library(0, ids[0]);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(ids[0]) && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has the track", |s| s.decks[0].loaded);
    let ctx = h.ctx.clone();
    h.app.start_live_stems(0, &ctx);
    h.until("the job ends without a model", |app| {
        app.browser.stem_jobs().live_growing(0).is_none()
    });
    h.frame();
    h.frame();
    let growing = Arc::clone(h.app.decks[0].growing().expect("stems to come"));
    (h, growing)
}

/// The first part of the stems is separated.
fn first_part(h: &mut Harness, growing: &GrowingStems) {
    let samples = 2 * growing.block_frames(0).len();
    let block = StemBlock::new(std::array::from_fn::<_, STEMS, _>(|_| {
        vec![0.25; samples].into_boxed_slice()
    }));
    assert!(growing.publish(0, Arc::new(block)));
    h.frame();
    h.frame();
}

fn muted(h: &Harness) -> usize {
    let controls = h.app.decks[0].stem_controls;
    controls.iter().filter(|c| c.mute).count()
}

/// Clicks the label `text` nearest the left.
fn click_label(h: &mut Harness, text: &str) {
    let at = frame_with_texts(h)
        .into_iter()
        .filter(|(t, _)| t == text)
        .map(|(_, rect)| rect.center())
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap_or_else(|| panic!("{text} is not on screen"));
    click(h, at, PointerButton::Primary);
    h.frame();
}

#[test]
fn a_deck_s_stem_controls_wait_for_the_first_part() {
    let (mut h, growing) = stems_to_come("stems-to-come-deck", egui::vec2(1500.0, 1000.0));
    let parts = h.app.decks[0]
        .parts()
        .with_big_view(BigView::StemLanes)
        .with_stem_place(StemPlace::InDeck);
    h.app.decks[0].set_parts(parts);
    h.frame();
    h.frame();
    let square = |h: &Harness| h.app.decks[0].stem_squares(&h.ctx)[0].center();
    let at = square(&h);
    click(&mut h, at, PointerButton::Primary);
    h.frame();
    assert_eq!(muted(&h), 0, "nothing separated: greyed");
    first_part(&mut h, &growing);
    let at = square(&h);
    click(&mut h, at, PointerButton::Primary);
    h.frame();
    assert_eq!(muted(&h), 1, "the first part is there: it mutes");
}

#[test]
fn the_stem_pads_wait_for_the_first_part() {
    let (mut h, growing) = stems_to_come("stems-to-come-pads", egui::vec2(1500.0, 1000.0));
    h.app.pick_pad_mode(0, PadMode::HotcuesStems);
    h.frame();
    click_label(&mut h, "Stem 1");
    assert_eq!(muted(&h), 0, "nothing separated: greyed");
    first_part(&mut h, &growing);
    click_label(&mut h, "Stem 1");
    assert_eq!(muted(&h), 1, "the first part is there: it mutes");
}

#[test]
fn the_mixer_s_stem_switch_waits_for_the_first_part_but_leads_back_to_the_eq() {
    let (mut h, growing) = stems_to_come("stems-to-come-mixer", egui::vec2(1500.0, 1000.0));
    click_label(&mut h, "STEM");
    assert!(!h.app.mixer.stem_switch()[0], "nothing separated: greyed");
    // Switched to the stems since the track before: greyed as well, but the
    // switch goes on to the EQ.
    h.app.mixer.show_stem_levels(0, true);
    h.frame();
    click_label(&mut h, "V");
    assert_eq!(muted(&h), 0, "the vocals' button: greyed");
    click_label(&mut h, "STEM");
    assert!(!h.app.mixer.stem_switch()[0], "back to the EQ at any time");
    first_part(&mut h, &growing);
    click_label(&mut h, "STEM");
    assert!(h.app.mixer.stem_switch()[0], "the first part is there");
    h.app.mixer.show_stem_levels(0, true);
    h.frame();
    click_label(&mut h, "V");
    assert_eq!(muted(&h), 1, "the vocals' button mutes");
}
