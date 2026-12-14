//! A hot cue pad dragged onto another moves its cue there (or swaps it
//! with the cue already there): stored, one undo step, and the engine plays
//! the pads as moved. The drag never plays the cue; a click still does.

use eframe::egui::{self, Pos2, vec2};
use fades_library::CuePoint;

use super::cues::{card, frame_with, texts};
use super::{Harness, RATE, write_wav};

fn press(at: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn cue(kind: i32, name: &str, start_s: f64, slot: u8) -> CuePoint {
    CuePoint {
        kind,
        name: name.into(),
        start_s,
        len_s: 0.0,
        hotcue: Some(slot),
        display_order: 0,
        repeats: -1,
        color: None,
    }
}

/// A ten-second track at 120 BPM with "Alpha" (a cue at 1 s) on pad 1 and
/// "Beta" (a two-second loop at 3 s) on pad 2, loaded on deck A.
fn two_pads(h: &mut Harness) -> i64 {
    h.app.settings.fill_hotcues = false;
    let path = write_wav(&h.dir, "pads", &vec![0i16; 2 * RATE as usize * 10]);
    let id = h.app.browser.add_files(&[path])[0];
    let lib = h.app.browser.library().unwrap();
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(120.0),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    lib.save_analysis(id, &grid).unwrap();
    let beta = CuePoint {
        len_s: 2.0,
        ..cue(CuePoint::LOOP, "Beta", 3.0, 1)
    };
    lib.save_cues(id, &[cue(CuePoint::CUE, "Alpha", 1.0, 0), beta])
        .unwrap();
    h.app.browser.refresh_track(id);
    h.app.load_from_library(0, id);
    h.until_engine("the engine has both pads", |state| {
        state.decks[0].loaded
            && state.decks[0].hotcues[0].is_some()
            && state.decks[0].hotcues[1].is_some()
    });
    h.frame();
    id
}

/// Where deck A's eight pads are: their centres, from the texts of
/// Alpha's and Beta's pads (1 and 2; the pads are all as wide, one gap
/// apart).
fn pads_at(h: &mut Harness) -> [Pos2; 8] {
    let shapes = frame_with(h, Vec::new());
    let card = card(h);
    let at = |start: &str| {
        let found: Vec<Pos2> = texts(&shapes)
            .into_iter()
            .filter(|(t, r)| t.starts_with(start) && card.contains(r.center()))
            .map(|(_, r)| r.center())
            .collect();
        assert_eq!(found.len(), 1, "one pad shows {start:?}: {found:?}");
        found[0]
    };
    let (first, second) = (at("1 A"), at("2 B"));
    std::array::from_fn(|i| first + (second - first) * i as f32)
}

/// Presses at `from`, slides to `to` in steps and lets go there.
fn drag(h: &mut Harness, from: Pos2, to: Pos2) {
    frame_with(h, vec![egui::Event::PointerMoved(from), press(from, true)]);
    for step in 1..=4 {
        let at = from + (to - from) * (step as f32 / 4.0) + vec2(0.0, 1.0);
        frame_with(h, vec![egui::Event::PointerMoved(at)]);
    }
    frame_with(h, vec![egui::Event::PointerMoved(to), press(to, false)]);
    h.frame();
}

/// The stored hot cues of `track` by pad: (pad, name, start, length).
fn stored(h: &Harness, track: i64) -> Vec<(u8, String, f64, f64)> {
    let mut on: Vec<_> = h
        .app
        .browser
        .library_cues(track)
        .into_iter()
        .filter_map(|c| Some((c.hotcue?, c.name, c.start_s, c.len_s)))
        .collect();
    on.sort_by_key(|c| c.0);
    on
}

fn pads(slots: &[(u8, &str, f64, f64)]) -> Vec<(u8, String, f64, f64)> {
    slots
        .iter()
        .map(|&(s, n, t, l)| (s, n.to_owned(), t, l))
        .collect()
}

#[test]
fn a_pad_dragged_onto_an_empty_pad_moves_and_onto_a_set_one_swaps() {
    let mut h = Harness::new("pad-move");
    let track = two_pads(&mut h);
    let pad = pads_at(&mut h);
    drag(&mut h, pad[0], pad[2]);
    h.until("the move is stored", |app| {
        app.browser
            .library_cues(track)
            .iter()
            .any(|c| c.hotcue == Some(2))
    });
    assert_eq!(
        stored(&h, track),
        pads(&[(1, "Beta", 3.0, 2.0), (2, "Alpha", 1.0, 0.0)]),
        "Alpha left pad 1 for pad 3"
    );
    assert_eq!(h.app.undo.undo_label(), Some("Change Pad"));
    h.until_engine("the engine plays Alpha on pad 3", |state| {
        let pads = &state.decks[0].hotcues;
        pads[0].is_none() && pads[2].is_some_and(|p| (p.start_s - 1.0).abs() < 1e-9)
    });

    drag(&mut h, pad[1], pad[2]);
    h.until("the swap is stored", |app| {
        app.browser
            .library_cues(track)
            .iter()
            .any(|c| c.name == "Beta" && c.hotcue == Some(2))
    });
    assert_eq!(
        stored(&h, track),
        pads(&[(1, "Alpha", 1.0, 0.0), (2, "Beta", 3.0, 2.0)]),
        "Beta and Alpha swapped"
    );
    h.until_engine("the engine plays the swapped pads", |state| {
        let pads = &state.decks[0].hotcues;
        pads[1].is_some_and(|p| (p.start_s - 1.0).abs() < 1e-9)
            && pads[2].is_some_and(|p| (p.start_s - 3.0).abs() < 1e-9 && p.loop_s == Some(2.0))
    });
    let state = h.app.engine_state();
    assert!(
        state.decks[0].position_s < 0.5 && !state.decks[0].loop_active,
        "no drag played its cue: {} s",
        state.decks[0].position_s
    );

    // Undo puts Alpha back where the first drag found it, one step each.
    h.app.undo();
    h.frame();
    assert_eq!(
        stored(&h, track),
        pads(&[(1, "Beta", 3.0, 2.0), (2, "Alpha", 1.0, 0.0)])
    );
    h.until_engine("the engine plays Alpha on pad 3 again", |state| {
        state.decks[0].hotcues[2].is_some_and(|p| (p.start_s - 1.0).abs() < 1e-9)
    });
    h.frame();

    // A click on a pad still plays it.
    let three = pad[2];
    frame_with(
        &mut h,
        vec![egui::Event::PointerMoved(three), press(three, true)],
    );
    frame_with(&mut h, vec![press(three, false)]);
    h.until_engine("the click jumped to Alpha", |state| {
        (state.decks[0].position_s - 1.0).abs() < 0.1
    });
}

#[test]
fn a_moved_section_pad_is_the_user_s_and_its_old_pad_stays_empty() {
    let mut h = Harness::new("pad-move-section");
    h.app.settings.bpm_range_mode = 8;
    let id = h.tracks(&["A"])[0];
    super::track_with_sections(&mut h, id);
    h.app.load_from_library(0, id);
    h.until("the section cues are stored", |app| {
        super::stored_hotcues(app, id).len() == 4
    });
    h.until("the deck has them", |app| {
        app.decks[0]
            .cues()
            .and_then(|c| c.on_slot(0))
            .is_some_and(|(_, c)| c.name == "auto: Intro")
    });
    h.frame();
    // Pad 1, "auto: Intro", onto the empty pad 6.
    let id_intro = h.app.decks[0].cues().unwrap().on_slot(0).unwrap().0;
    h.app
        .edit_cue(0, id_intro, &crate::cue_list::CueEdit::MovePad(5));
    h.until("the move is stored", |app| {
        super::stored_hotcues(app, id).iter().any(|c| c.0 == 5)
    });
    // Loading the track again fills nothing back on pad 1.
    h.app.load_from_library(1, id);
    h.until("deck B loads", |app| app.decks[1].track_id() == Some(id));
    for _ in 0..10 {
        h.frame();
    }
    assert_eq!(
        super::stored_hotcues(&h.app, id),
        super::named(&[
            (1, "Mine", 0.0),
            (2, "auto: Build", 0.5),
            (3, "auto: Drop", 0.8),
            (5, "auto: Intro", 0.2),
        ]),
        "pad 1 stays empty and the moved cue stays on pad 6"
    );
    let lib = h.app.browser.library().unwrap();
    let memory = lib.filled_slots(id).unwrap();
    let cues = lib.cues(id).unwrap();
    let intro = cues.iter().find(|c| c.hotcue == Some(5)).unwrap();
    assert!(
        !crate::section_cues::untouched(intro, &memory),
        "the user's now"
    );
}
