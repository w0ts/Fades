//! The decks and the mixer as drawn follow the plan: each row's cards end
//! at the same height, the deck's parts stack at the fixed spacing, no row
//! is taller than what it holds, a change shows in one move, the strips
//! are centred and the mini strips mirror each other.

use super::Harness;
use crate::deck_view::heights::{self, GAP};
use crate::deck_view::{DeckParts, DeckSize, PanelTab, WaveAbove};
use crate::mixer_layout::{self, MiniColumn};

/// A harness with the app's fonts and spacing, as on screen.
pub(super) fn themed(name: &str) -> Harness {
    let mut h = Harness::new(name);
    // Tall enough for two rows of Full decks with their panels.
    h.screen = eframe::egui::vec2(1500.0, 1400.0);
    h.ctx.set_fonts(crate::theme::fonts());
    crate::theme::apply(&h.ctx);
    h
}

/// The decks of row `row` (A B, or C D) at `size`, with `panel` open.
pub(super) fn set_row(h: &mut Harness, row: usize, size: DeckSize, panel: Option<PanelTab>) {
    for deck in &mut h.app.decks[2 * row..2 * row + 2] {
        match panel {
            Some(tab) => deck.set_layout(
                {
                    assert_eq!(size, DeckSize::Full, "panels open on Full");
                    DeckSize::Advanced
                },
                DeckParts {
                    panel: tab,
                    ..deck.parts()
                },
            ),
            None => deck.set_layout(size, deck.parts()),
        }
    }
}

/// The decks of row `row` at Full, with the decks' big view at `wave`.
pub(super) fn set_row_at(h: &mut Harness, row: usize, wave: WaveAbove) {
    set_row(h, row, DeckSize::Full, None);
    for deck in &mut h.app.decks[2 * row..2 * row + 2] {
        deck.set_parts(deck.parts().with_position(wave));
    }
}

/// Each row's height as drawn: the mixer card's.
fn row_heights(h: &Harness) -> Vec<f32> {
    h.app
        .drawn_rows
        .iter()
        .map(|r| r.mixer.expect("a mixer in every row").card.height())
        .collect()
}

const NEAR: f32 = 0.5;

/// The deck's parts start under the card's margin, one under the other
/// at the fixed spacing, and end above the card's bottom margin; a deck
/// whose waveform stretches ends exactly there.
fn check_parts(h: &Harness, deck: usize, card: eframe::egui::Rect, what: &str) {
    let view = &h.app.decks[deck];
    let bands = &view.bands;
    let margin = heights::CARD / 2.0;
    let first = bands.first().expect("the deck drew its parts");
    assert!(
        (first.top() - (card.top() + margin)).abs() < NEAR,
        "{what}: deck {deck}'s first part starts under the margin"
    );
    for pair in bands.windows(2) {
        let gap = pair[1].top() - pair[0].bottom();
        assert!(
            (gap - GAP).abs() < NEAR,
            "{what}: deck {deck}'s parts are {gap} px apart: {bands:?}"
        );
    }
    let last = bands.last().expect("parts");
    assert!(
        last.bottom() <= card.bottom() - margin + NEAR,
        "{what}: deck {deck}'s parts go past its card"
    );
    let micro = view.size() == DeckSize::Micro;
    if micro {
        // The strip and the play button take what the header leaves.
        let (Some(play), Some(strip)) = view.micro_drawn else {
            panic!("{what}: deck {deck} drew its Micro strip");
        };
        assert!(
            (strip.bottom() - (card.bottom() - margin)).abs() < NEAR,
            "{what}: deck {deck}'s strip ends at {}, the card's inside at {}",
            strip.bottom(),
            card.bottom() - margin
        );
        assert!(
            (play.height() - strip.height()).abs() < NEAR,
            "{what}: deck {deck}'s play button is as tall as the strip"
        );
    }
    if micro || view.shape().stretches() {
        assert!(
            (last.bottom() - (card.bottom() - margin)).abs() < NEAR,
            "{what}: deck {deck}'s waveform takes the rest ({} vs {})",
            last.bottom(),
            card.bottom() - margin
        );
    }
}

pub(super) fn check_rows(h: &Harness, what: &str) {
    assert!(!h.app.drawn_rows.is_empty(), "{what}: rows drawn");
    for (n, row) in h.app.drawn_rows.iter().enumerate() {
        let what = format!("{what}, row {n}");
        let mixer = row.mixer.expect("a mixer in every row");
        let mut least = 0.0_f32;
        for &(deck, rect, overflow) in &row.decks {
            let rect = rect.expect("the deck was drawn");
            assert!(
                (rect.bottom() - mixer.card.bottom()).abs() < NEAR,
                "{what}: deck {deck} ends at {}, the mixer at {}",
                rect.bottom(),
                mixer.card.bottom()
            );
            assert!(
                (rect.top() - mixer.card.top()).abs() < NEAR,
                "{what}: deck {deck} starts with the mixer"
            );
            assert!(
                overflow < NEAR,
                "{what}: deck {deck}'s parts go {overflow} px past their bands"
            );
            check_parts(h, deck, rect, &what);
            least = least.max(h.app.decks[deck].min_height());
        }
        // The row is as tall as its tallest content, no taller: the decks,
        // or the mixer in the form the plan gave it.
        let channels: Vec<usize> = h.app.drawn_columns_channels(n);
        let shapes: Vec<_> = channels.iter().map(|&c| h.app.mixer.channel(c)).collect();
        let crossfader = h.app.settings.show_crossfader && n + 1 == h.app.drawn_rows.len();
        let mixer_least =
            mixer_layout::least_height_in(&shapes, h.app.mixer.facts(), crossfader, form(h, n));
        assert!(
            (mixer.card.height() - least.max(mixer_least)).abs() < NEAR,
            "{what}: the row is {} tall, its content needs {}",
            mixer.card.height(),
            least.max(mixer_least)
        );
        // The strips stay inside the card, and in its middle.
        let inside = mixer.card.shrink(heights::CARD / 2.0);
        assert!(
            mixer.strips.bottom() <= inside.bottom() + NEAR,
            "{what}: the strips hang out ({} > {})",
            mixer.strips.bottom(),
            inside.bottom()
        );
        let left = mixer.strips.left() - inside.left();
        let right = inside.right() - mixer.strips.right();
        assert!(
            (left - right).abs() <= 1.0,
            "{what}: strips off centre ({left} | {right})"
        );
        assert!(left >= -NEAR, "{what}: the strips fit the mixer");
        // The mixer is as wide as its own strips: only the margins left.
        let spare = mixer.card.width() - mixer_layout::CARD_MARGINS - mixer.strips.width();
        assert!(spare.abs() <= 1.0, "{what}: {spare} px empty in the mixer");
        check_width(h, n, mixer.card, &what);
    }
    // The browser starts where the last row ends (sharing its edge).
    let bottom = h
        .app
        .drawn_rows
        .last()
        .and_then(|r| r.mixer)
        .expect("rows")
        .card
        .bottom();
    assert!(
        (h.app.browser_top - (bottom - 1.0)).abs() < NEAR,
        "{what}: the browser starts at {}, the decks end at {bottom}",
        h.app.browser_top
    );
}

/// The left and right edges of row `n`'s decks (or the places live inputs
/// left).
fn span(h: &Harness, n: usize) -> (f32, f32) {
    let row = &h.app.drawn_rows[n];
    let rects = row
        .decks
        .iter()
        .filter_map(|&(_, rect, _)| rect)
        .chain(row.folded.iter().map(|&(_, rect)| rect));
    let lo = rects.clone().map(|r| r.left()).fold(f32::MAX, f32::min);
    let hi = rects.map(|r| r.right()).fold(f32::MIN, f32::max);
    (lo, hi)
}

/// The form the plan gave row `n`'s mixer, in rows as wide as drawn.
fn form(h: &Harness, n: usize) -> mixer_layout::Form {
    let (lo, hi) = span(h, n);
    let mixer = h.app.layout_plan(hi - lo).rows[n].mixer;
    mixer_layout::Form {
        layout: mixer.layout,
        side: mixer.side,
    }
}

/// The row's decks and its mixer span the row, sharing their edges, the
/// decks taking what the mixer leaves.
fn check_width(h: &Harness, n: usize, mixer: eframe::egui::Rect, what: &str) {
    let row = &h.app.drawn_rows[n];
    // The decks, or the places live inputs left.
    let mut decks: Vec<eframe::egui::Rect> = row
        .decks
        .iter()
        .filter_map(|&(_, rect, _)| rect)
        .chain(row.folded.iter().map(|&(_, rect)| rect))
        .collect();
    decks.sort_by(|a, b| a.left().total_cmp(&b.left()));
    let [left, right] = decks[..] else {
        panic!("{what}: two decks or places in the row");
    };
    let border = crate::theme::BORDER;
    assert!(
        (left.right() - border - mixer.left()).abs() < NEAR,
        "{what}: the left deck ends at {}, the mixer starts at {}",
        left.right(),
        mixer.left()
    );
    assert!(
        (mixer.right() - border - right.left()).abs() < NEAR,
        "{what}: the mixer ends at {}, the right deck starts at {}",
        mixer.right(),
        right.left()
    );
    assert!(
        (left.width() - right.width()).abs() <= 1.0,
        "{what}: the decks share the room ({} | {})",
        left.width(),
        right.width()
    );
    // Every row spans the same width: the window's, less the app's margins.
    let (lo, hi) = span(h, n);
    let (lo0, hi0) = span(h, 0);
    assert!(
        (lo - lo0).abs() < NEAR && (hi - hi0).abs() < NEAR,
        "{what}: the row spans {lo}..{hi}, row 0 {lo0}..{hi0}"
    );
    assert!(
        lo < 20.0 && hi > h.screen.x - 20.0,
        "{what}: the row spans the window ({lo}..{hi})"
    );
}

impl crate::App {
    /// The channels of the mixer in row `row`, as arranged.
    fn drawn_columns_channels(&self, row: usize) -> Vec<usize> {
        let live: Vec<bool> = self.decks.iter().map(|d| d.live).collect();
        crate::arrangement::arrange(self.settings.deck_count, &live).mixer[row].clone()
    }
}

#[test]
fn decks_and_mixer_of_a_row_end_at_the_same_height() {
    let mut h = themed("layout-rows");
    let cases = [
        (DeckSize::Micro, None),
        (DeckSize::Essential, None),
        (DeckSize::Full, None),
        (DeckSize::Full, Some(PanelTab::Move)),
        (DeckSize::Full, Some(PanelTab::Cue)),
        (DeckSize::Full, Some(PanelTab::Grid)),
    ];
    for count in [2, 4] {
        for crossfader in [false, true] {
            for (top, bottom) in cases.iter().flat_map(|&a| cases.map(|b| (a, b))) {
                if count == 2 && bottom != cases[0] {
                    continue;
                }
                h.app.settings.deck_count = count;
                h.app.settings.show_crossfader = crossfader;
                set_row(&mut h, 0, top.0, top.1);
                set_row(&mut h, 1, bottom.0, bottom.1);
                h.frame();
                h.frame();
                let what =
                    format!("{count} decks, {top:?} over {bottom:?}, crossfader {crossfader}");
                check_rows(&h, &what);
                assert_eq!(h.app.drawn_rows.len(), count / 2, "{what}");
            }
        }
    }
}

#[test]
fn a_micro_row_over_a_full_row_is_as_tall_as_their_parts() {
    let mut h = themed("layout-micro-full");
    h.app.settings.deck_count = 4;
    h.app.settings.show_crossfader = true;
    set_row(&mut h, 0, DeckSize::Micro, None);
    set_row(&mut h, 1, DeckSize::Full, None);
    h.frame();
    h.frame();
    check_rows(&h, "Micro over Full");
    let [micro, full] = [0, 1].map(|n| h.app.drawn_rows[n].mixer.expect("mixer").card.height());
    assert!(
        micro < full,
        "the Micro row ({micro}) is lower than the Full one ({full})"
    );
}

#[test]
fn the_mini_strips_mirror_each_other() {
    use MiniColumn::{Eq, GainFx, KeyCue, Volume};
    let mut h = themed("layout-mini");
    h.app.settings.deck_count = 4;
    set_row(&mut h, 0, DeckSize::Micro, None);
    set_row(&mut h, 1, DeckSize::Micro, None);
    h.frame();
    h.frame();
    check_rows(&h, "Micro");
    let row = h.app.drawn_rows[0].mixer.expect("mixer").card.height();
    assert!(
        row > h.app.decks[0].min_height() + 10.0,
        "the mini mixer is taller than the Micro decks ({row})"
    );
    let order = |channel: usize| {
        let mut columns: Vec<(f32, MiniColumn)> = h
            .app
            .mixer
            .drawn_columns
            .iter()
            .filter(|c| c.0 == channel)
            .map(|c| (c.2, c.1))
            .collect();
        columns.sort_by(|a, b| a.0.total_cmp(&b.0));
        columns.into_iter().map(|c| c.1).collect::<Vec<_>>()
    };
    for (left, right) in [(0, 1), (2, 3)] {
        assert_eq!(order(left), [Eq, Volume, GainFx, KeyCue], "deck {left}");
        assert_eq!(order(right), [KeyCue, GainFx, Volume, Eq], "deck {right}");
    }
}

#[test]
fn a_panel_closed_or_opened_shows_in_one_move() {
    let mut h = themed("layout-one-move");
    for count in [2, 4] {
        h.app.settings.deck_count = count;
        set_row(&mut h, 0, DeckSize::Full, Some(PanelTab::Cue));
        set_row(&mut h, 1, DeckSize::Full, Some(PanelTab::Cue));
        h.frame();
        h.frame();
        let open = row_heights(&h);
        // A click on CUE closes deck A's panel; B follows.
        h.app.decks[0].set_size(DeckSize::Full);
        h.frame();
        let closed = row_heights(&h);
        check_rows(&h, &format!("{count} decks, closed"));
        h.frame();
        h.frame();
        assert_eq!(
            row_heights(&h),
            closed,
            "{count} decks: final on the first frame"
        );
        assert!(closed[0] < open[0], "{count} decks: the row got shorter");
        h.app.decks[0].set_size(DeckSize::Advanced);
        h.frame();
        let reopened = row_heights(&h);
        check_rows(&h, &format!("{count} decks, opened"));
        h.frame();
        h.frame();
        assert_eq!(
            row_heights(&h),
            reopened,
            "{count} decks: final on the first frame"
        );
        assert_eq!(reopened, open, "{count} decks: back to the height it had");
    }
}

#[test]
fn one_row_with_its_strips_above_sits_right_under_the_fx_row() {
    let mut h = themed("layout-strip-above");
    let ids = h.tracks(&["a", "b"]);
    h.app.load_from_library(0, ids[0]);
    h.app.load_from_library(1, ids[1]);
    h.until("both decks loaded", |app| {
        app.decks[0].parallel_strip().is_some() || app.decks[0].track_id().is_some()
    });
    set_row_at(&mut h, 0, WaveAbove::Big);
    h.until("both strips above", |app| {
        app.decks[..2].iter().all(|d| d.parallel_strip().is_some())
    });
    h.frame();
    h.frame();
    check_rows(&h, "strips above");
    let strips = [0, 1].map(|d| h.app.decks[d].strip_rect().expect("a strip above"));
    assert!(
        (strips[0].top() - h.app.decks_top).abs() < NEAR,
        "the first strip ({}) starts the decks' block ({})",
        strips[0].top(),
        h.app.decks_top
    );
    assert!(
        (strips[1].top() - (strips[0].bottom() - 1.0)).abs() < NEAR,
        "the strips stack, sharing their edge"
    );
    let row = h.app.drawn_rows[0].mixer.expect("mixer").card;
    assert!(
        (row.top() - (strips[1].bottom() - 1.0)).abs() < NEAR,
        "the decks start at the strips' bottom ({} vs {})",
        row.top(),
        strips[1].bottom()
    );
    for &(deck, rect, _) in &h.app.drawn_rows[0].decks {
        let rect = rect.expect("drawn");
        assert!((rect.top() - row.top()).abs() < NEAR, "deck {deck}");
    }
}

#[test]
fn four_strips_above_keep_their_room_and_letters_with_one_track_loaded() {
    let mut h = themed("layout-strip-letters");
    h.app.settings.deck_count = 4;
    let ids = h.tracks(&["a"]);
    h.app.load_from_library(0, ids[0]);
    h.until("deck A loaded", |app| {
        app.decks[0].track_id().is_some() && !app.decks[0].is_busy()
    });
    set_row_at(&mut h, 0, WaveAbove::Big);
    set_row_at(&mut h, 1, WaveAbove::Big);
    h.frame();
    h.frame();
    let texts = frame_with_texts(&mut h);
    assert!(
        h.app.decks[1..4].iter().all(|d| d.track_id().is_none()),
        "only A has a track"
    );
    let strips: Vec<eframe::egui::Rect> = (0..4)
        .map(|d| {
            h.app.decks[d]
                .strip_rect()
                .unwrap_or_else(|| panic!("deck {d}: its strip drawn, loaded or not"))
        })
        .collect();
    for (d, strip) in strips.iter().enumerate() {
        assert!(
            (strip.height() - strips[0].height()).abs() < NEAR,
            "deck {d}: as tall as A's strip ({} vs {})",
            strip.height(),
            strips[0].height()
        );
        let letter = ["A", "B", "C", "D"][d];
        assert!(
            texts.iter().any(|(text, r)| text == letter
                && strip.contains(r.center())
                && r.max.x < strip.left() + strip.width() * 0.35
                && r.max.x > strip.left() + strip.width() * 0.35 - 40.0),
            "deck {d}: its letter just left of the playhead"
        );
    }
}

#[test]
fn every_deck_gets_a_strip_when_one_row_puts_the_big_view_above() {
    let mut h = themed("layout-strips-for-all");
    h.app.settings.deck_count = 4;
    set_row(&mut h, 1, DeckSize::Full, Some(PanelTab::Cue));
    h.frame();
    set_row_at(&mut h, 0, WaveAbove::Big);
    h.frame();
    h.frame();
    let texts = frame_with_texts(&mut h);
    check_rows(&h, "C and D given strips");
    assert!(
        h.app.decks.iter().all(|d| d.track_id().is_none()),
        "nothing loaded"
    );
    let strips: Vec<eframe::egui::Rect> = (0..4)
        .map(|d| {
            h.app.decks[d]
                .strip_rect()
                .unwrap_or_else(|| panic!("deck {d}: its strip drawn"))
        })
        .collect();
    for (d, strip) in strips.iter().enumerate() {
        assert!(
            (strip.height() - strips[0].height()).abs() < NEAR,
            "deck {d}: as tall as A's strip"
        );
        let letter = ["A", "B", "C", "D"][d];
        assert!(
            texts.iter().any(|(text, r)| text == letter
                && strip.contains(r.center())
                && r.max.x < strip.left() + strip.width() * 0.35
                && r.max.x > strip.left() + strip.width() * 0.35 - 40.0),
            "deck {d}: its letter just left of the playhead"
        );
    }
    // A and B's strips under the top row, then C and D's above the bottom
    // one: all four meet between the rows.
    let rows: Vec<_> = h
        .app
        .drawn_rows
        .iter()
        .map(|r| r.mixer.expect("mixer").card)
        .collect();
    // Strips and rows share their 1 px edges.
    let edge = crate::theme::BORDER + NEAR;
    assert!(
        strips.iter().all(|s| s.top() >= rows[0].bottom() - edge)
            && strips.iter().all(|s| s.bottom() <= rows[1].top() + edge),
        "the strips between the rows: {strips:?}, rows {rows:?}"
    );
    assert!(strips[0].top() < strips[1].top() && strips[1].top() < strips[2].top());
    assert!(strips[2].top() < strips[3].top());
    // The four decks share one big view: C and D take the position, their
    // panel kept.
    for d in [2, 3] {
        let deck = &h.app.decks[d];
        assert_eq!(deck.wave_drawn, None, "deck {d}: no big waveform inside");
        assert_eq!(deck.size(), DeckSize::Advanced, "deck {d}: its size kept");
        assert_eq!(deck.parts().position, WaveAbove::Big, "deck {d}");
        assert_eq!(h.app.settings.deck_sizes[d], DeckSize::Advanced);
    }
}

#[test]
fn a_sample_deck_keeps_to_its_band() {
    use crate::sample_view::DeckKind;
    let mut h = themed("layout-sample");
    h.app.set_deck_kind(0, DeckKind::SampleDeck);
    h.app.flush();
    h.until_engine("deck A is a sample deck", |s| s.sample_deck[0].is_some());
    h.frame();
    h.frame();
    check_rows(&h, "sample deck A");
}

#[test]
fn a_deck_turned_live_input_keeps_its_place_and_comes_back() {
    use crate::deck_view::{DeckEvent, LayoutEdit};
    use crate::status::DeckType;
    let mut h = themed("layout-live");
    h.app.settings.deck_count = 4;
    set_row(&mut h, 1, DeckSize::Full, None);
    let pick = |h: &mut Harness, deck_type| {
        h.app
            .handle_deck_events(vec![DeckEvent::Layout(LayoutEdit::DeckType {
                deck: 2,
                deck_type,
            })]);
        h.frame();
        h.frame();
    };
    pick(&mut h, DeckType::LiveInput);
    assert!(h.app.decks[2].live, "C is a live input");
    let row = &h.app.drawn_rows[1];
    assert!(
        row.decks.iter().all(|&(d, ..)| d != 2),
        "C shows as a strip only"
    );
    let place = row
        .folded
        .iter()
        .find(|&&(d, _)| d == 2)
        .map(|&(_, rect)| rect)
        .expect("C's place stays, with its menu");
    let mixer = row.mixer.expect("mixer").card;
    assert!(
        place.width() > 100.0 && (place.bottom() - mixer.bottom()).abs() < NEAR,
        "the place fills C's column: {place:?}"
    );
    // The menu's deck type, picked in that place, turns it back.
    pick(&mut h, DeckType::Track);
    assert!(!h.app.decks[2].live);
    let row = &h.app.drawn_rows[1];
    assert!(row.folded.is_empty(), "no place left empty");
    assert!(
        row.decks
            .iter()
            .any(|&(d, rect, _)| d == 2 && rect.is_some()),
        "deck C has its panel again"
    );
    check_rows(&h, "C back");
}

#[test]
fn a_live_d_keeps_its_strip_in_its_own_row() {
    let mut h = themed("layout-live-d");
    h.app.settings.deck_count = 4;
    set_row(&mut h, 1, DeckSize::Full, None);
    let state = h.app.engine_state();
    h.app
        .set_deck_type(3, crate::status::DeckType::LiveInput, &state);
    h.frame();
    h.frame();
    check_rows(&h, "D live");
    assert_eq!(h.app.drawn_columns_channels(0), [0, 1], "A | A B | B");
    assert_eq!(
        h.app.drawn_columns_channels(1),
        [2, 3],
        "C | C D | D's place"
    );
    let row = &h.app.drawn_rows[1];
    let c = row
        .decks
        .iter()
        .find(|&&(d, ..)| d == 2)
        .and_then(|&(_, rect, _)| rect)
        .expect("deck C drawn");
    let card = row.mixer.expect("C and D's mixer").card;
    assert!(
        (c.right() - crate::theme::BORDER - card.left()).abs() < NEAR,
        "the strips' card ({}) touches deck C ({})",
        card.left(),
        c.right()
    );
    let plan = h.app.layout_plan(h.screen.x);
    let mixer = plan.rows[1].mixer;
    let two = mixer_layout::row_width(mixer.layout, mixer.side, 2) + mixer_layout::CARD_MARGINS;
    assert!(
        (card.width() - two).abs() < NEAR,
        "the card is two strips wide ({} vs {two})",
        card.width()
    );
    assert!(
        row.folded
            .iter()
            .any(|&(d, rect)| d == 3 && (rect.left() - (card.right() - 1.0)).abs() < NEAR),
        "D's place sits right of the card"
    );
}

#[test]
fn live_c_and_d_join_the_first_row_and_their_row_goes() {
    let mut h = themed("layout-live-cd");
    h.app.settings.deck_count = 4;
    let state = h.app.engine_state();
    for deck in [2, 3] {
        h.app
            .set_deck_type(deck, crate::status::DeckType::LiveInput, &state);
    }
    h.frame();
    h.frame();
    assert_eq!(h.app.drawn_rows.len(), 1, "no row left for C and D");
    assert_eq!(h.app.drawn_columns_channels(0), [2, 0, 1, 3]);
    check_rows(&h, "C and D live");
    let row = &h.app.drawn_rows[0];
    let strips = row.mixer.expect("mixer").strips;
    let card = row.mixer.expect("mixer").card;
    assert!(
        (card.width() - mixer_layout::CARD_MARGINS - strips.width()).abs() <= 1.0,
        "four strips fill the card"
    );
}

#[test]
fn the_stem_controls_go_where_picked_for_the_four_decks_and_come_back() {
    use crate::deck_view::{BigView, StemPlace};
    let mut h = themed("layout-stem-place");
    let ids = h.tracks(&["a", "b"]);
    h.app.load_from_library(0, ids[0]);
    h.app.load_from_library(1, ids[1]);
    h.until("both decks loaded", |app| {
        app.decks[..2].iter().all(|d| d.track_id().is_some())
    });
    let lanes = h.app.decks[0].parts().with_big_view(BigView::StemLanes);
    h.app.decks[0].set_layout(DeckSize::Full, lanes);
    for deck in &mut h.app.decks[..2] {
        deck.give_stems();
    }
    h.frame();
    h.frame();
    assert!(
        h.app.decks[0].shape().stem_column(),
        "no place picked: as before"
    );
    // "In deck": a row under the lanes, on the four decks.
    let in_deck = h.app.decks[0].parts().with_stem_place(StemPlace::InDeck);
    h.app.decks[0].set_parts(in_deck);
    h.frame();
    h.frame();
    check_rows(&h, "controls in the deck");
    assert!(
        h.app
            .settings
            .deck_parts
            .iter()
            .all(|p| p.stem_controls == Some(StemPlace::InDeck))
    );
    let a = &h.app.decks[0];
    assert!(a.stems_on_own_row() && !a.shape().stem_column(), "a row");
    assert_eq!(
        a.shape().big_in_deck(),
        BigView::StemLanes,
        "the lanes stay"
    );
    // "In big waveform" with the big view above: on the strip's lanes.
    let on_view = h.app.decks[0].parts().with_stem_place(StemPlace::OnBigView);
    h.app.decks[0].set_layout(DeckSize::Full, on_view.with_position(WaveAbove::Big));
    h.frame();
    h.frame();
    check_rows(&h, "controls above");
    for d in [0, 1] {
        let deck = &h.app.decks[d];
        assert!(
            deck.stems_on_strip() && !deck.stems_on_own_row(),
            "deck {d}"
        );
        assert!(deck.strip_rect().is_some(), "deck {d}: its strip drawn");
    }
    // Saved, and read back after a restart.
    let text = serde_json::to_string(&h.app.settings).unwrap();
    let (saved, rejected) = crate::prefs::Settings::from_json(&text);
    assert_eq!(rejected, Vec::<String>::new());
    h.app.settings = saved;
    h.app.decks = std::array::from_fn(crate::deck_view::DeckView::new);
    h.app.restore_deck_layouts();
    for deck in &h.app.decks {
        assert_eq!(deck.parts().stem_controls, Some(StemPlace::OnBigView));
        assert_eq!(deck.size(), DeckSize::Full);
        assert_eq!(deck.parts().position, WaveAbove::Big);
    }
}

#[test]
fn a_track_with_stems_on_the_waveform_shows_its_stem_controls_in_front_of_it() {
    let mut h = themed("layout-stem-controls");
    let ids = h.tracks(&["a", "b"]);
    h.app.load_from_library(0, ids[0]);
    h.app.load_from_library(1, ids[1]);
    h.until("both decks loaded", |app| {
        app.decks[..2].iter().all(|d| d.track_id().is_some())
    });
    set_row(&mut h, 0, DeckSize::Full, None);
    for deck in &mut h.app.decks[..2] {
        deck.set_parts(
            deck.parts()
                .with_big_view(crate::deck_view::BigView::Waveform),
        );
        deck.give_stems();
    }
    h.frame();
    h.frame();
    for deck in 0..2 {
        let shape = h.app.decks[deck].shape();
        assert!(
            shape.stem_column() && !h.app.decks[deck].stems_on_own_row(),
            "deck {deck} has its stem controls in front of the waveform"
        );
    }
    check_rows(&h, "stem controls");
    let row = h.app.drawn_rows[0].mixer.expect("mixer").card.height();
    let zoom = h.app.decks[0].zoom_height;
    assert!(
        zoom >= heights::MIN_ZOOM_ONE_ROW,
        "the waveform keeps its room ({zoom} in a row {row} tall)"
    );
}

#[test]
fn a_strip_without_stems_keeps_the_stem_switch_room_so_the_strips_line_up() {
    let mut h = themed("layout-stem-room");
    let ids = h.tracks(&["a", "b"]);
    h.app.load_from_library(0, ids[0]);
    h.app.load_from_library(1, ids[1]);
    h.until("both decks loaded", |app| {
        app.decks[..2].iter().all(|d| d.track_id().is_some())
    });
    h.app.decks[0].give_stems();
    for size in [DeckSize::Full, DeckSize::Essential, DeckSize::Micro] {
        set_row(&mut h, 0, size, None);
        h.frame();
        h.frame();
        let what = format!("{size:?}");
        assert!(h.app.mixer.stems[0].is_some(), "{what}: A has stems");
        assert!(h.app.mixer.stems[1].is_none(), "{what}: B has none");
        check_rows(&h, &what);
        let [Some(a), Some(b)] = [0, 1].map(|c| h.app.mixer.drawn_routing[c]) else {
            panic!("{what}: both strips drew their FX routing");
        };
        assert!(
            (a - b).abs() < NEAR,
            "{what}: the FX routing of A is at {a}, of B at {b}"
        );
    }
}

#[test]
fn a_full_deck_keeps_its_waveform_as_tall_as_before() {
    // 82.5 px: a Full deck's waveform in one row of decks, 1500 px wide,
    // before the layout was computed.
    for height in [860.0, 1400.0] {
        let mut h = themed("layout-zoom");
        h.screen = eframe::egui::vec2(1500.0, height);
        h.app.settings.deck_count = 2;
        set_row(&mut h, 0, DeckSize::Full, None);
        h.frame();
        h.frame();
        check_rows(&h, "Full");
        let zoom = h.app.decks[0].zoom_height;
        assert!(zoom >= 82.5, "{height} px tall: the waveform is {zoom}");
    }
}

/// Where deck `deck`'s transport and hotcue rows, or its tempo column, go
/// past their room: the body's right edge, the gap beside it, the card,
/// the gap between the two rows.
fn side_problems(h: &Harness, deck: usize, what: &str) -> Vec<String> {
    let view = &h.app.decks[deck];
    let (body, tempo) = view.sides.expect("the deck drew its body");
    let card = view.card_rect().expect("drawn");
    let (Some(transport), Some(hotcues)) = view.rows_drawn else {
        panic!("{what}: deck {deck} drew its transport and hotcue rows");
    };
    let mut problems: Vec<String> = [("transport", transport), ("hotcue", hotcues)]
        .into_iter()
        .filter(|(_, row)| row.right() > body + NEAR)
        .map(|(name, row)| {
            format!(
                "{what}: deck {deck}'s {name} row ends at {}, the body at {body}",
                row.right()
            )
        })
        .collect();
    if hotcues.top() - transport.bottom() < GAP - NEAR {
        problems.push(format!(
            "{what}: deck {deck}'s transport row ends {} px above its hotcue row",
            hotcues.top() - transport.bottom()
        ));
    }
    if tempo.left() - body < GAP - NEAR {
        problems.push(format!(
            "{what}: deck {deck}'s tempo column starts {} px from the body",
            tempo.left() - body
        ));
    }
    if tempo.right() > card.right() - heights::CARD / 2.0 + NEAR {
        problems.push(format!(
            "{what}: deck {deck}'s tempo column ends past the card ({tempo:?})"
        ));
    }
    problems
}

#[test]
fn the_deck_rows_end_in_the_body_clear_of_the_tempo_column() {
    // The transport row and the hotcue pads with their tabs end at the
    // body's right edge or before it, at every window width from the
    // app's least, a gap apart; the tempo column keeps the gap beside them.
    let mut h = themed("layout-sides");
    let cases = [
        (DeckSize::Essential, None),
        (DeckSize::Full, None),
        (DeckSize::Full, Some(PanelTab::Move)),
        (DeckSize::Full, Some(PanelTab::Cue)),
        (DeckSize::Full, Some(PanelTab::Grid)),
    ];
    let mut problems = Vec::new();
    for count in [2, 4] {
        for width in [
            1000.0, 1100.0, 1280.0, 1440.0, 1512.0, 1728.0, 1920.0, 2600.0,
        ] {
            for (size, panel) in cases {
                h.screen = eframe::egui::vec2(width, 1400.0);
                h.app.settings.deck_count = count;
                for row in 0..count / 2 {
                    set_row(&mut h, row, size, panel);
                }
                h.frame();
                h.frame();
                let what = format!("{count} decks, {width} px, {size:?} {panel:?}");
                for deck in 0..count {
                    problems.extend(side_problems(&h, deck, &what));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn under_the_stem_lanes_the_rows_keep_the_gap_and_the_body() {
    // A track with stems shows its lanes in the deck: the parts under them
    // keep the deck's gap, the transport row never touches the pads.
    let mut h = themed("layout-sides-lanes");
    let ids = h.tracks(&["a", "b"]);
    h.app.load_from_library(0, ids[0]);
    h.app.load_from_library(1, ids[1]);
    h.until("both decks loaded", |app| {
        app.decks[..2].iter().all(|d| d.track_id().is_some())
    });
    h.app.settings.deck_count = 2;
    set_row(&mut h, 0, DeckSize::Full, None);
    for deck in &mut h.app.decks[..2] {
        deck.set_parts(
            deck.parts()
                .with_big_view(crate::deck_view::BigView::StemLanes),
        );
        deck.give_stems();
    }
    let mut problems = Vec::new();
    for width in [1000.0, 1280.0, 1512.0, 1728.0, 2600.0] {
        h.screen = eframe::egui::vec2(width, 1100.0);
        h.frame();
        h.frame();
        let what = format!("stem lanes, {width} px");
        for deck in 0..2 {
            let view = &h.app.decks[deck];
            assert_eq!(
                view.shape().big_in_deck(),
                crate::deck_view::BigView::StemLanes,
                "{what}: deck {deck} shows its lanes"
            );
            problems.extend(side_problems(&h, deck, &what));
        }
        check_rows(&h, &what);
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn adding_c_and_d_keeps_the_stem_lanes_of_a_and_b() {
    // With four decks A and B keep their lanes, with the stem controls in
    // front of them: the same parts as with two, only shorter.
    let mut h = themed("layout-lanes-four-decks");
    let ids = h.tracks(&["a", "b"]);
    h.app.load_from_library(0, ids[0]);
    h.app.load_from_library(1, ids[1]);
    h.until("both decks loaded", |app| {
        app.decks[..2].iter().all(|d| d.track_id().is_some())
    });
    set_row(&mut h, 0, DeckSize::Full, None);
    for deck in &mut h.app.decks[..2] {
        deck.set_parts(
            deck.parts()
                .with_big_view(crate::deck_view::BigView::StemLanes),
        );
        deck.give_stems();
    }
    let mut parts = Vec::new();
    for (count, width) in [(2, 1500.0), (4, 1500.0), (2, 2600.0), (4, 2600.0)] {
        h.screen = eframe::egui::vec2(width, 1400.0);
        h.app.settings.deck_count = count;
        h.frame();
        h.frame();
        let what = format!("{count} decks, {width} px");
        check_rows(&h, &what);
        for deck in 0..2 {
            let view = &h.app.decks[deck];
            assert_eq!(
                view.shape().big_in_deck(),
                crate::deck_view::BigView::StemLanes,
                "{what}: deck {deck} shows its lanes"
            );
            assert!(!view.stems_on_own_row(), "{what}: no row under them");
        }
        parts.push(h.app.decks[1].bands.len());
    }
    assert!(
        parts.windows(2).all(|p| p[0] == p[1]),
        "B draws the same parts with two and four decks: {parts:?}"
    );
}

/// Deck A at `size` (with B) and its big view `view`: its height, the tops
/// of its parts (in the deck sizes the last three: the whole-track strip,
/// the transport and the hotcue row; under a strip, all of them) and its
/// strip above the decks.
fn big_view_room(
    h: &mut Harness,
    (wave, view): (WaveAbove, crate::deck_view::BigView),
    what: &str,
) -> (f32, Vec<f32>, Option<f32>) {
    set_row_at(h, 0, wave);
    let deck = &mut h.app.decks[0];
    deck.set_parts(deck.parts().with_big_view(view));
    h.frame();
    h.frame();
    check_rows(h, what);
    let rect = h.app.drawn_rows[0]
        .decks
        .iter()
        .find_map(|&(d, rect, _)| rect.filter(|_| d == 0))
        .expect("deck A drawn");
    let parts = if wave == WaveAbove::Off {
        3
    } else {
        usize::MAX
    };
    let strip = h.app.decks[0].parallel_strip();
    (rect.height(), last_tops(h, 0, parts), strip)
}

/// The tops of the deck's last `n` parts (all of them when it has fewer).
fn last_tops(h: &Harness, deck: usize, n: usize) -> Vec<f32> {
    let bands = &h.app.decks[deck].bands;
    bands[bands.len().saturating_sub(n)..]
        .iter()
        .map(eframe::egui::Rect::top)
        .collect()
}

#[test]
fn the_waveform_and_the_stem_lanes_take_the_same_room() {
    use crate::deck_view::BigView;

    let mut h = themed("layout-big-view-room");
    let ids = h.tracks(&["a", "b"]);
    h.app.load_from_library(0, ids[0]);
    h.app.load_from_library(1, ids[1]);
    h.until("both decks loaded", |app| {
        app.decks[..2]
            .iter()
            .all(|d| d.track_id().is_some() && !d.is_busy())
    });
    h.until_engine("the engine has A", |s| s.decks[0].loaded);
    let b = &mut h.app.decks[1];
    b.set_parts(b.parts().with_big_view(BigView::Waveform));
    // A's stems are separated as it plays; without a model none arrive.
    let ctx = h.ctx.clone();
    h.app.start_live_stems(0, &ctx);
    h.until("the job ends without a model", |app| {
        app.browser.stem_jobs().live_growing(0).is_none()
    });
    let sizes = [WaveAbove::Off, WaveAbove::Big];
    let wave = sizes.map(|size| {
        let room = big_view_room(&mut h, (size, BigView::Waveform), "waveform");
        let shape = h.app.decks[0].shape();
        // In front of the waveform in the deck; under a strip, a row (no
        // place picked: where they always went).
        let placed = if size == WaveAbove::Off {
            shape.stem_column()
        } else {
            h.app.decks[0].stems_on_own_row()
        };
        assert!(placed, "{size:?}");
        room
    });
    let waiting = sizes.map(|size| {
        let room = big_view_room(&mut h, (size, BigView::StemLanes), "stems to come");
        assert!(
            !h.app.decks[0].lanes_ready(),
            "{size:?}: the track's waveform"
        );
        room
    });
    separate_all(h.app.decks[0].growing().expect("stems to come"));
    let lanes = sizes.map(|size| {
        let room = big_view_room(&mut h, (size, BigView::StemLanes), "lanes");
        assert!(h.app.decks[0].lanes_ready(), "{size:?}: the lanes");
        room
    });
    for n in 0..sizes.len() {
        let size = sizes[n];
        assert_eq!(
            wave[n], waiting[n],
            "{size:?}: the waveform, the lanes to come"
        );
        assert_eq!(wave[n], lanes[n], "{size:?}: the waveform and the lanes");
    }
    assert_eq!(wave[1].2, Some(91.0), "the big strip keeps its height");
    big_view_room(
        &mut h,
        (WaveAbove::Off, BigView::Waveform),
        "waveform again",
    );
    assert_eq!(
        wave[0].1,
        last_tops(&h, 1, 3),
        "B, without stems, has its parts at the same heights"
    );
}

/// What a deck shows across: where each part, each control and each text
/// is and how wide, from the card's left edge.
#[derive(Debug)]
struct Across {
    card: (f32, f32),
    /// Each part's left edge and width.
    bands: Vec<(f32, f32)>,
    /// Each control's middle and width, left to right.
    controls: Vec<(f32, f32)>,
    /// Each text and its middle, left to right.
    texts: Vec<(String, f32)>,
}

/// A frame drawn, with every text it painted and where.
pub(super) fn frame_with_texts(h: &mut Harness) -> Vec<(String, eframe::egui::Rect)> {
    use eframe::egui::Shape;
    fn texts(shape: &Shape, out: &mut Vec<(String, eframe::egui::Rect)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
            Shape::Text(t) => {
                let rect = t.galley.rect.translate(t.pos.to_vec2());
                out.push((t.galley.text().to_owned(), rect));
            }
            _ => {}
        }
    }
    let mut out = vec![0.0; 2 * 512];
    h.renderer.render(&mut out, 2, None);
    let input = eframe::egui::RawInput {
        screen_rect: Some(eframe::egui::Rect::from_min_size(
            eframe::egui::Pos2::ZERO,
            h.screen,
        )),
        ..eframe::egui::RawInput::default()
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

/// Deck `deck` across, from the last frame and its `texts`.
fn across(h: &Harness, deck: usize, texts: &[(String, eframe::egui::Rect)]) -> Across {
    let view = &h.app.decks[deck];
    let card = view.card_rect().expect("the deck was drawn");
    let x = |r: eframe::egui::Rect| r.center().x - card.left();
    // Left to right, then top to bottom: a shorter deck keeps the order.
    let key = |r: &eframe::egui::Rect| ((x(*r) * 8.0).round(), r.top());
    let mut controls: Vec<eframe::egui::Rect> = h.ctx.viewport(|v| {
        v.prev_pass
            .widgets
            .layers()
            .flat_map(|(_, widgets)| widgets.iter())
            .map(|w| w.rect)
            .filter(|r| card.contains(r.center()))
            .collect()
    });
    controls.sort_by(|a, b| key(a).partial_cmp(&key(b)).expect("numbers"));
    let mut texts: Vec<&(String, eframe::egui::Rect)> = texts
        .iter()
        .filter(|(_, r)| card.contains(r.center()))
        .collect();
    texts.sort_by(|a, b| key(&a.1).partial_cmp(&key(&b.1)).expect("numbers"));
    Across {
        card: (card.left(), card.width()),
        bands: view
            .bands
            .iter()
            .map(|b| (b.left() - card.left(), b.width()))
            .collect(),
        controls: controls.iter().map(|&r| (x(r), r.width())).collect(),
        texts: texts.iter().map(|(t, r)| (t.clone(), x(*r))).collect(),
    }
}

/// What differs across between deck `deck` with two decks (`two`) and with
/// four (`four`): only the heights may; a control may get narrower in its
/// place (a smaller knob in a shorter lane), never move.
fn across_problems(two: &Across, four: &Across, what: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if two.card != four.card {
        problems.push(format!("{what}: card {:?} -> {:?}", two.card, four.card));
    }
    if two.bands != four.bands {
        problems.push(format!("{what}: parts {:?} -> {:?}", two.bands, four.bands));
    }
    let moved = two.controls.len() != four.controls.len()
        || two
            .controls
            .iter()
            .zip(&four.controls)
            .any(|(a, b)| (a.0 - b.0).abs() > NEAR || b.1 > a.1 + NEAR);
    if moved {
        problems.push(format!(
            "{what}: controls {:?} -> {:?}",
            two.controls, four.controls
        ));
    }
    let texts_moved = two.texts.len() != four.texts.len()
        || two
            .texts
            .iter()
            .zip(&four.texts)
            .any(|(a, b)| a.0 != b.0 || (a.1 - b.1).abs() > NEAR);
    if texts_moved {
        problems.push(format!("{what}: texts {:?} -> {:?}", two.texts, four.texts));
    }
    problems
}

#[test]
fn adding_c_and_d_keeps_every_part_of_a_and_b() {
    // The decks A and B with two decks and with four, in a wide window
    // and an ordinary one: every part, control and text stays where it is
    // and as wide, the mixer too; only the heights may change. Full decks
    // with stem lanes, A empty and B with stems; then A and B with a panel
    // open and no big view, which leaves the mixer the deciding part.
    use crate::deck_view::BigView;
    let mut problems = Vec::new();
    for (lanes, crossfader) in [(true, false), (true, true), (false, true)] {
        let mut h = themed("layout-every-part-four-decks");
        let ids = h.tracks(&["a", "b"]);
        if !lanes {
            h.app.load_from_library(0, ids[0]);
        }
        h.app.load_from_library(1, ids[1]);
        h.until("loaded", |app| {
            app.decks[1].track_id().is_some() && (lanes || app.decks[0].track_id().is_some())
        });
        h.app.settings.show_crossfader = crossfader;
        let (panel, view) = if lanes {
            (None, BigView::StemLanes)
        } else {
            (Some(PanelTab::Move), BigView::Off)
        };
        for row in 0..2 {
            set_row(&mut h, row, DeckSize::Full, panel);
        }
        for deck in &mut h.app.decks {
            deck.set_parts(deck.parts().with_big_view(view));
        }
        if lanes {
            h.app.decks[1].give_stems();
        }
        for screen in [(2576.0, 1105.0), (1500.0, 860.0)] {
            h.screen = eframe::egui::vec2(screen.0, screen.1);
            let mut seen = Vec::new();
            for count in [2, 4] {
                h.app.settings.deck_count = count;
                h.frame();
                h.frame();
                let texts = frame_with_texts(&mut h);
                // 860 px leave the browser less than its least height
                // under two rows of decks: it covers the second row.
                if screen.1 > 1000.0 {
                    check_rows(&h, &format!("{count} decks, {screen:?}, lanes {lanes}"));
                }
                let mixer = h.app.drawn_rows[0].mixer.expect("mixer").card;
                seen.push((
                    [0, 1].map(|d| across(&h, d, &texts)),
                    (mixer.left(), mixer.width()),
                ));
            }
            let what = format!("{screen:?}, lanes {lanes}, crossfader {crossfader}");
            let ((two, two_mixer), (four, four_mixer)) = (&seen[0], &seen[1]);
            if two_mixer != four_mixer {
                problems.push(format!("{what}: mixer {two_mixer:?} -> {four_mixer:?}"));
            }
            for deck in 0..2 {
                let what = format!("{what}, deck {deck}");
                problems.extend(across_problems(&two[deck], &four[deck], &what));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Deck `deck`'s stems' names as drawn in `texts`: where the column of the
/// stems' controls is.
pub(super) fn stem_names(
    texts: &[(String, eframe::egui::Rect)],
    card: eframe::egui::Rect,
) -> Vec<eframe::egui::Rect> {
    texts
        .iter()
        .filter(|(t, r)| {
            ["DRUMS", "BASS", "OTHER", "VOCALS"].contains(&t.as_str()) && card.contains(r.center())
        })
        .map(|&(_, r)| r)
        .collect()
}

/// Every block of the stems `growing` separated (silent).
pub(super) fn separate_all(growing: &fades_engine::GrowingStems) {
    use fades_engine::{STEMS, StemBlock};
    for block in 0..growing.blocks() {
        let samples = 2 * growing.block_frames(block).len();
        let stems = StemBlock(std::array::from_fn::<_, STEMS, _>(|_| {
            vec![0.0; samples].into_boxed_slice()
        }));
        assert!(growing.publish(block, std::sync::Arc::new(stems)));
    }
}

/// Deck B's stems' controls as drawn, from the last frame and its `texts`:
/// in a column in its big view, never on a row of their own. Their left
/// edge, from the card's.
fn stem_column_of_b(h: &Harness, texts: &[(String, eframe::egui::Rect)], what: &str) -> f32 {
    let b = &h.app.decks[1];
    let shape = b.shape();
    assert!(
        shape.stem_column() && !b.stems_on_own_row(),
        "{what}: the controls in the big view"
    );
    assert_eq!(
        b.bands.len(),
        6,
        "{what}: header, sync row, big view, strip, transport, pads: no row of their own"
    );
    let big = b.bands[2];
    let card = b.card_rect().expect("B drawn");
    let names = stem_names(texts, card);
    assert_eq!(
        names.len(),
        fades_engine::STEMS,
        "{what}: every stem's name"
    );
    for name in &names {
        assert!(
            big.contains_rect(*name),
            "{what}: {name:?} inside the big view {big:?}"
        );
    }
    names
        .iter()
        .map(eframe::egui::Rect::left)
        .fold(f32::MAX, f32::min)
        - card.left()
}

/// What differs across between a deck while its stems come (`before`) and
/// once they are all there (`after`): nothing moves; the one waveform that
/// stands in the lanes' place, and answers the mouse, goes, as wide as the
/// lanes and in their place.
fn arrival_problems(before: &Across, after: &Across, what: &str) -> Vec<String> {
    let mut controls = before.controls.clone();
    let wave = controls.iter().position(|c| {
        let lanes = after.controls.iter().filter(|a| *a == c).count();
        let now = before.controls.iter().filter(|b| *b == c).count();
        lanes == fades_engine::STEMS && now == lanes + 1
    });
    match wave {
        Some(n) => {
            controls.remove(n);
        }
        None => {
            return vec![format!(
                "{what}: no waveform in the lanes' place: {:?} -> {:?}",
                before.controls, after.controls
            )];
        }
    }
    let before = Across {
        card: before.card,
        bands: before.bands.clone(),
        controls,
        texts: before.texts.clone(),
    };
    across_problems(&before, after, what)
}

#[test]
fn the_stem_controls_stay_in_the_big_view_with_two_and_four_decks() {
    // Deck B with stems shows their controls in a column at the left of
    // its big view, the waveform or the lanes, while the stems are
    // separated and once they are all there, with two decks and four, in
    // a wide window and an ordinary one: never on a row of their own. The
    // column keeps its place in every case; every part and control keeps
    // its place across, with two decks and four and as the stems arrive.
    use crate::deck_view::BigView;

    let mut h = themed("layout-stem-column");
    let ids = h.tracks(&["a", "b"]);
    h.app.load_from_library(1, ids[1]);
    h.until("B loaded", |app| {
        app.decks[1].track_id().is_some() && !app.decks[1].is_busy()
    });
    h.until_engine("the engine has B", |s| s.decks[1].loaded);
    for row in 0..2 {
        set_row(&mut h, row, DeckSize::Full, None);
    }
    // B's stems are separated as it plays; without a model none arrive.
    let ctx = h.ctx.clone();
    h.app.start_live_stems(1, &ctx);
    h.until("the job ends without a model", |app| {
        app.browser.stem_jobs().live_growing(1).is_none()
    });
    let mut problems = Vec::new();
    let mut column: Option<f32> = None;
    // Per view and screen, with two decks and four: B while the stems come.
    let mut coming: Vec<Vec<Across>> = Vec::new();
    for separated in [false, true] {
        if separated {
            separate_all(h.app.decks[1].growing().expect("stems to come"));
        }
        let mut case = 0;
        for view in [BigView::Waveform, BigView::StemLanes] {
            let b = &mut h.app.decks[1];
            b.set_parts(b.parts().with_big_view(view));
            for screen in [(2576.0, 1105.0), (1500.0, 860.0)] {
                h.screen = eframe::egui::vec2(screen.0, screen.1);
                let mut seen = Vec::new();
                for count in [2, 4] {
                    h.app.settings.deck_count = count;
                    h.frame();
                    h.frame();
                    let texts = frame_with_texts(&mut h);
                    let what =
                        format!("{view:?}, {screen:?}, {count} decks, separated {separated}");
                    assert_eq!(h.app.decks[1].lanes_ready(), separated, "{what}");
                    let left = stem_column_of_b(&h, &texts, &what);
                    let first = *column.get_or_insert(left);
                    if (first - left).abs() > NEAR {
                        problems.push(format!("{what}: the column at {left}, first at {first}"));
                    }
                    seen.push(across(&h, 1, &texts));
                }
                let what = format!("{view:?}, {screen:?}, separated {separated}");
                problems.extend(across_problems(&seen[0], &seen[1], &what));
                if separated {
                    for (n, (before, after)) in coming[case].iter().zip(&seen).enumerate() {
                        let what = format!("{what}, count {}: stems coming -> there", 2 * (n + 1));
                        // The waveform stays; the lanes take the one
                        // waveform's place.
                        problems.extend(if view == BigView::StemLanes {
                            arrival_problems(before, after, &what)
                        } else {
                            across_problems(before, after, &what)
                        });
                    }
                } else {
                    coming.push(seen);
                }
                case += 1;
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn real_time_stems_keep_the_waveform_where_it_is_from_the_load_on() {
    // A track whose stems will be separated as it plays shows the column of
    // their controls (greyed) from the first frame that shows the track:
    // the waveform keeps its place and width before and after the stems
    // arrive, with the waveform as the big view and the lanes, two decks
    // and four. A model file that does not verify: the separation starts
    // under the app's own rule, and its job then ends.
    use crate::deck_view::BigView;
    for view in [BigView::Waveform, BigView::StemLanes] {
        for count in [2, 4] {
            let what = format!("{view:?}, {count} decks");
            let mut h = themed("layout-stems-coming");
            let model = h.dir.join("model.onnx");
            std::fs::write(&model, b"not a model").expect("write the model stand-in");
            *h.app.browser.stem_jobs_mut() = crate::stem_jobs::StemJobs::new(model);
            h.app.settings.realtime_stems = true;
            h.app.settings.deck_count = count;
            h.screen = eframe::egui::vec2(2576.0, 1105.0);
            for row in 0..2 {
                set_row(&mut h, row, DeckSize::Full, None);
            }
            let b = &mut h.app.decks[1];
            b.set_parts(b.parts().with_big_view(view));
            let ids = h.tracks(&["a", "b"]);
            h.app.load_from_library(1, ids[1]);
            assert!(h.app.decks[1].stems_coming, "{what}: stems will come");
            let mut drawn = Vec::new();
            let start = std::time::Instant::now();
            // Until the stems are there and their job has ended, and a
            // frame more.
            loop {
                let attached = h.app.decks[1].growing().is_some();
                let ended = h.app.browser.stem_jobs().live_growing(1).is_none();
                h.frame();
                let b = &h.app.decks[1];
                assert!(
                    b.shape().stem_column(),
                    "{what}: the column from the load on"
                );
                let wave = b.wave_drawn.expect("the waveform drawn");
                let shown = b.track_id().is_some();
                drawn.push((attached, shown, wave.left(), wave.width()));
                if attached && ended {
                    break;
                }
                assert!(
                    start.elapsed() < std::time::Duration::from_secs(30),
                    "{what}: timed out waiting for the stems"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(
                drawn.iter().any(|d| !d.0 && d.1) && drawn.iter().any(|d| d.0),
                "{what}: frames showing the track before the stems, and after: {drawn:?}"
            );
            let first = drawn[0];
            assert!(
                drawn.iter().all(|d| (d.2, d.3) == (first.2, first.3)),
                "{what}: the waveform moved: {drawn:?}"
            );
        }
    }
}
