//! Learn mode names every control on screen that a controller action
//! drives: the mixer's FX routing grid and knob lamps, the stem controls in
//! the deck and in the mixer, the sample deck and the browser's favourites.
//! Mappings live in memory only (`Controls::detached_with`).

use fades_control::{Action, MappingSet, SamplePart, SampleSlotPart, StemPart};

use super::Harness;
use super::layout::{set_row, themed};
use crate::controls::Controls;
use crate::deck_view::{BigView, DeckSize};

/// Turns learn mode on (with the keyboard's mappings only) and draws.
fn learn(h: &mut Harness) {
    h.app.controls = Some(Controls::detached_with(MappingSet {
        mappings: MappingSet::default_keyboard(),
        ..MappingSet::default()
    }));
    h.frame();
    h.frame();
    h.app
        .controls
        .as_mut()
        .expect("the app's controls")
        .set_learning(true);
    h.frame();
    h.frame();
}

/// How many controls on screen are named as doing `action`.
fn named(h: &Harness, action: Action) -> usize {
    h.app
        .learn_view
        .targets
        .iter()
        .filter(|t| t.action == action)
        .count()
}

/// Every action of `actions` that no control on screen is named for.
fn missing(h: &Harness, actions: impl IntoIterator<Item = Action>) -> Vec<Action> {
    actions.into_iter().filter(|&a| named(h, a) == 0).collect()
}

/// Decks A and B loaded with stems, their stem controls in front of the
/// waveform.
fn with_stems(name: &str) -> Harness {
    let mut h = themed(name);
    let ids = h.tracks(&["a", "b"]);
    h.app.load_from_library(0, ids[0]);
    h.app.load_from_library(1, ids[1]);
    h.until("both decks loaded", |app| {
        app.decks[..2].iter().all(|d| d.track_id().is_some())
    });
    set_row(&mut h, 0, DeckSize::Full, None);
    for deck in &mut h.app.decks[..2] {
        deck.set_parts(deck.parts().with_big_view(BigView::Waveform));
        deck.give_stems();
    }
    h
}

fn stem_parts(deck: usize, stem: usize) -> impl Iterator<Item = Action> {
    StemPart::ASSIGNABLE
        .into_iter()
        .map(move |part| Action::Stem { deck, stem, part })
}

#[test]
fn the_fx_routing_grid_and_the_knob_lamps_of_the_strips_are_named() {
    let mut h = themed("learn-tags-mixer");
    learn(&mut h);
    let units = h.app.mixer.fx_units;
    assert!(units >= 2, "the strips route to {units} FX units");
    let mut wanted = Vec::new();
    for channel in 0..2 {
        wanted.extend((0..units).map(|unit| Action::FxAssign { channel, unit }));
        wanted.push(Action::MixerFxOn { channel });
        wanted.extend((0..3).map(|band| Action::EqKill { channel, band }));
    }
    assert_eq!(missing(&h, wanted), Vec::new());

    // Each routing cell is a control of its own, side by side.
    let cell = |unit| {
        h.app
            .learn_view
            .targets
            .iter()
            .find(|t| t.action == Action::FxAssign { channel: 0, unit })
            .expect("a routing cell")
            .rect
    };
    let (first, second) = (cell(0), cell(1));
    assert!(
        !first.intersects(second.shrink(0.5)),
        "{first:?} {second:?}"
    );
    assert!((first.top() - second.top()).abs() < 0.5);
}

#[test]
fn the_stem_controls_in_front_of_the_waveform_are_named() {
    let mut h = with_stems("learn-tags-stem-lanes");
    learn(&mut h);
    let wanted = (0..2).flat_map(|deck| (0..4).flat_map(move |stem| stem_parts(deck, stem)));
    assert_eq!(missing(&h, wanted), Vec::new());
}

#[test]
fn the_stem_knobs_and_faders_of_the_mixer_are_named() {
    let mut h = with_stems("learn-tags-stem-mixer");
    learn(&mut h);
    let volume = |stem| Action::Stem {
        deck: 0,
        stem,
        part: StemPart::Volume,
    };
    let mute = |stem| Action::Stem {
        deck: 0,
        stem,
        part: StemPart::Mute,
    };
    // In the deck only, to begin with.
    let in_deck: Vec<(usize, usize)> = (0..4)
        .map(|s| (named(&h, volume(s)), named(&h, mute(s))))
        .collect();
    for faders in [false, true] {
        h.app.mixer.show_stem_levels(0, faders);
        h.frame();
        h.frame();
        for (stem, &(volumes, mutes)) in in_deck.iter().enumerate() {
            let what = if faders { "fader" } else { "knob" };
            assert_eq!(
                named(&h, volume(stem)),
                volumes + 1,
                "stem {stem}: its {what} in the mixer"
            );
            assert_eq!(
                named(&h, mute(stem)),
                mutes + 1,
                "stem {stem}: its mute in the mixer"
            );
        }
    }
}

#[test]
fn the_sample_deck_controls_are_named() {
    use crate::sample_view::DeckKind;
    let mut h = themed("learn-tags-sample");
    h.app.set_deck_kind(0, DeckKind::SampleDeck);
    h.app.flush();
    h.until_engine("deck A is a sample deck", |s| s.sample_deck[0].is_some());
    learn(&mut h);
    let deck = 0;
    let mut wanted = vec![Action::Sync { deck }];
    wanted.extend(
        [
            SamplePart::SaveSet,
            SamplePart::QuantizeOn,
            SamplePart::QuantizeSelector,
            SamplePart::CaptureSource,
        ]
        .map(|part| Action::SampleDeck { deck, part }),
    );
    for slot in 0..4 {
        wanted.extend(
            [
                SampleSlotPart::Primary,
                SampleSlotPart::PlayMode,
                SampleSlotPart::TriggerType,
                SampleSlotPart::Keylock,
                SampleSlotPart::Punch,
                SampleSlotPart::SizeHalf,
                SampleSlotPart::SizeDouble,
                SampleSlotPart::SizeReset,
                SampleSlotPart::SizeAdjust,
            ]
            .map(|part| Action::SampleSlot { deck, slot, part }),
        );
        wanted.extend((0..4).map(|cell| Action::SampleCell { deck, slot, cell }));
        wanted.extend(stem_parts(deck, slot));
    }
    assert_eq!(missing(&h, wanted), Vec::new());
}

#[test]
fn the_browser_favourites_are_named() {
    let mut h = themed("learn-tags-favourites");
    h.app.browser.panes.favorites = true;
    learn(&mut h);
    let wanted = (0..crate::favorites::SLOTS).map(|slot| Action::BrowserFavorite { slot });
    assert_eq!(missing(&h, wanted), Vec::new());
}
