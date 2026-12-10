//! The deck's pad row ends where its transport row ends: the last panel
//! tab and the loop switch share one right edge, the body's, at every
//! window width, deck count, size, open panel and pad mode, with the stem
//! lanes and on a DVS deck. The pad row's pickers are as tall as its pads.

use eframe::egui::Rect;
use fades_control::Action;
use fades_control::pad_modes::PadMode;

use super::Harness;
use super::dvs_transport::{learning, places};
use super::layout::set_row;
use crate::deck_view::{DeckSize, PAD_HEIGHT, PAD_MODE_WIDTH, PanelTab, SLICE_SIZE_WIDTH};
use crate::status::DeckType;

const NEAR: f32 = 0.5;

/// Where `action` of deck `deck` is drawn inside `row`: the one place.
fn one_in(h: &Harness, action: Action, row: Rect, what: &str) -> Result<Rect, String> {
    let found: Vec<Rect> = places(h, action)
        .into_iter()
        .filter(|r| row.contains(r.center()))
        .collect();
    match found[..] {
        [one] => Ok(one),
        _ => Err(format!(
            "{what}: {action:?} drawn at {found:?} in the row {row:?} (anywhere: {:?})",
            places(h, action)
        )),
    }
}

/// What is wrong with deck `deck`'s right edges and pickers, in mode
/// `mode`.
fn edge_problems(h: &Harness, deck: usize, mode: PadMode, what: &str) -> Vec<String> {
    let what = format!("{what}, deck {deck}");
    let view = &h.app.decks[deck];
    let (Some(transport), Some(pads)) = view.rows_drawn else {
        return vec![format!("{what}: the transport and pad rows drawn")];
    };
    if pads.right() > h.screen.x {
        // The deck reaches past the window (a grid panel wider than a deck
        // of a narrow window): its controls there are not drawn.
        return Vec::new();
    }
    let (body, _) = view.sides.expect("the deck drew its body");
    let tab = one_in(h, Action::DeckPanel { deck, panel: 2 }, pads, &what);
    let switch = one_in(h, Action::LoopActive { deck }, transport, &what);
    let (tab, switch) = match (tab, switch) {
        (Ok(tab), Ok(switch)) => (tab, switch),
        (tab, switch) => return [tab.err(), switch.err()].into_iter().flatten().collect(),
    };
    let mut problems = Vec::new();
    if (tab.right() - switch.right()).abs() > NEAR {
        problems.push(format!(
            "{what}: the last tab ends at {}, the loop switch at {}",
            tab.right(),
            switch.right()
        ));
    }
    if (switch.right() - body).abs() > NEAR {
        problems.push(format!(
            "{what}: the loop switch ends at {}, the body at {body}",
            switch.right()
        ));
    }
    problems.extend(picker_problems(h, deck, (mode, tab.height()), &what));
    problems
}

/// The pickers: as tall as the tabs and the pads, no wider than given,
/// the slice size list only in Freeze, both before the tabs.
fn picker_problems(
    h: &Harness,
    deck: usize,
    (mode, tab): (PadMode, f32),
    what: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    let (picker, slice) = h.app.decks[deck].pickers_drawn;
    let Some(picker) = picker else {
        return vec![format!("{what}: the pad mode picker drawn")];
    };
    let first_tab = places(h, Action::DeckPanel { deck, panel: 0 });
    let before_tabs = |r: Rect| first_tab.iter().all(|t| r.right() < t.left());
    let given = [
        (Some(picker), PAD_MODE_WIDTH, "picker"),
        (slice, SLICE_SIZE_WIDTH, "slice size"),
    ];
    for (rect, width, name) in given {
        let Some(rect) = rect else { continue };
        if (rect.height() - PAD_HEIGHT).abs() > NEAR || (rect.height() - tab).abs() > NEAR {
            problems.push(format!("{what}: the {name} is {} tall", rect.height()));
        }
        if rect.width() > width + NEAR || !before_tabs(rect) {
            problems.push(format!(
                "{what}: the {name} at {rect:?}, the tabs at {first_tab:?}"
            ));
        }
    }
    if slice.is_some() != (mode == PadMode::Freeze) {
        problems.push(format!("{what}: slice size list {slice:?} in {mode:?}"));
    }
    if let Some(slice) = slice
        && slice.left() < picker.right()
    {
        problems.push(format!("{what}: the slice size list before the picker"));
    }
    problems
}

fn pick(h: &mut Harness, decks: usize, mode: PadMode) {
    for deck in 0..decks {
        h.press(Action::PadMode {
            deck,
            mode: mode.index(),
        });
    }
}

#[test]
fn the_pad_row_ends_where_the_transport_row_ends() {
    let mut h = learning("row-edges");
    let cases = [
        (DeckSize::Essential, None),
        (DeckSize::Full, None),
        (DeckSize::Full, Some(PanelTab::Move)),
        (DeckSize::Full, Some(PanelTab::Grid)),
    ];
    let mut problems = Vec::new();
    for count in [2, 4] {
        for width in [1000.0, 1280.0, 1512.0, 1920.0, 2600.0] {
            for (size, panel) in cases {
                for mode in [PadMode::Hotcues, PadMode::Freeze] {
                    h.screen = eframe::egui::vec2(width, 1400.0);
                    h.app.settings.deck_count = count;
                    for row in 0..count / 2 {
                        set_row(&mut h, row, size, panel);
                    }
                    pick(&mut h, count, mode);
                    h.frame();
                    h.frame();
                    let what = format!("{count} decks, {width} px, {size:?} {panel:?}, {mode:?}");
                    for deck in 0..count {
                        problems.extend(edge_problems(&h, deck, mode, &what));
                    }
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn with_the_stem_lanes_and_on_a_dvs_deck_the_rows_share_their_right_edge() {
    let mut h = learning("row-edges-lanes");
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
    for dvs in [false, true] {
        if dvs {
            let mut picked = [None; fades_engine::DECKS];
            picked[1] = Some(DeckType::Timecode);
            h.app.apply_deck_types(picked);
        }
        for width in [1000.0, 1280.0, 1728.0, 2600.0] {
            h.screen = eframe::egui::vec2(width, 1100.0);
            h.frame();
            h.frame();
            let what = format!("stem lanes, DVS B {dvs}, {width} px");
            for deck in 0..2 {
                problems.extend(edge_problems(&h, deck, PadMode::Hotcues, &what));
            }
        }
    }
    assert!(
        places(&h, Action::TimecodeOn { deck: 1 }).len() == 1,
        "B is a DVS deck"
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
