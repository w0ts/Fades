//! Hot cue types and names through the whole app: the pads and marks show
//! a cue's name (or its type) in its type's colour, a right-click opens the
//! cue's menu, and each edit from the menu is one undo step.

use eframe::egui::{self, Pos2, Rect, Shape, epaint::ClippedShape};
use fades_control::Action;
use fades_engine::CueKind;
use fades_library::CuePoint;

use super::{Harness, RATE, write_wav};
use crate::cue_list::CueEdit;

/// A ten-second track with a 120 BPM grid from 0 s, loaded on deck A.
pub(super) fn loaded(h: &mut Harness) -> i64 {
    let path = write_wav(&h.dir, "ten", &vec![0i16; 2 * RATE as usize * 10]);
    let id = h.app.browser.add_files(&[path])[0];
    let lib = h.app.browser.library().unwrap();
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(120.0),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    lib.save_analysis(id, &grid).unwrap();
    h.app.browser.refresh_track(id);
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| app.decks[0].track_id() == Some(id));
    h.until_engine("the engine has the track and its grid", |state| {
        state.decks[0].loaded && state.decks[0].grid.is_some()
    });
    h.frame();
    id
}

/// Deck A with a hotcue on pad 1 at the start: its id in the deck's list.
fn with_hotcue(h: &mut Harness) -> u32 {
    h.press(Action::Hotcue { deck: 0, slot: 0 });
    h.until("the hotcue is in the deck's list", |app| {
        app.decks[0].cues().is_some_and(|c| c.on_slot(0).is_some())
    });
    h.frame();
    h.app.decks[0].cues().unwrap().on_slot(0).unwrap().0
}

/// The user's cue points of the track as stored.
fn stored(h: &Harness, track: i64) -> Vec<CuePoint> {
    h.app
        .browser
        .library_cues(track)
        .into_iter()
        .filter(|c| !c.is_beatgrid())
        .collect()
}

/// One frame with `events`: every shape it painted.
pub(super) fn frame_with(h: &mut Harness, events: Vec<egui::Event>) -> Vec<ClippedShape> {
    let mut out = vec![0.0; 2 * 512];
    h.renderer.render(&mut out, 2, None);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, h.screen)),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let output = h.ctx.run_ui(input, |ui| app.frame(ui));
    h.keep_textures(output.textures_delta);
    output.shapes
}

/// Every text painted, and where.
pub(super) fn texts(shapes: &[ClippedShape]) -> Vec<(String, Rect)> {
    fn walk(shape: &Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            Shape::Text(t) => {
                let rect = t.galley.rect.translate(t.pos.to_vec2());
                out.push((t.galley.text().to_owned(), rect));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, &mut out);
    }
    out
}

/// Where `text` was painted inside `inside`.
pub(super) fn text_at(shapes: &[ClippedShape], text: &str, inside: Rect) -> Vec<Rect> {
    texts(shapes)
        .into_iter()
        .filter(|(t, r)| t == text && inside.contains(r.center()))
        .map(|(_, r)| r)
        .collect()
}

/// Where texts starting with `start` are drawn inside `inside`: a pad's
/// number and the start of what it shows, as narrow pads cut the rest.
fn text_from(shapes: &[ClippedShape], start: &str, inside: Rect) -> Vec<Rect> {
    texts(shapes)
        .into_iter()
        .filter(|(t, r)| t.starts_with(start) && inside.contains(r.center()))
        .map(|(_, r)| r)
        .collect()
}

/// Whether each text starting with `start` inside `inside` is drawn
/// slanted.
fn slants(shapes: &[ClippedShape], start: &str, inside: Rect) -> Vec<bool> {
    fn walk(shape: &Shape, out: &mut Vec<(String, Rect, bool)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            Shape::Text(t) => {
                let rect = t.galley.rect.translate(t.pos.to_vec2());
                let job = &t.galley.job;
                let italic =
                    !job.sections.is_empty() && job.sections.iter().all(|s| s.format.italics);
                out.push((t.galley.text().to_owned(), rect, italic));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, &mut out);
    }
    out.into_iter()
        .filter(|(t, r, _)| t.starts_with(start) && inside.contains(r.center()))
        .map(|(_, _, italic)| italic)
        .collect()
}

pub(super) fn click(h: &mut Harness, at: Pos2, button: egui::PointerButton) {
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame_with(h, vec![egui::Event::PointerMoved(at), press(true)]);
    frame_with(h, vec![press(false)]);
}

/// Waits until the engine plays deck A's pads as its list has them, so the
/// next edit starts from where the deck is.
fn engine_follows(h: &mut Harness) {
    let want = h.app.decks[0].cues().map(crate::cue_list::CueList::hotcues);
    h.until_engine("the engine has the deck's pads", |state| {
        want.is_some_and(|w| state.decks[0].hotcues == w)
    });
    h.frame();
}

pub(super) fn card(h: &Harness) -> Rect {
    h.app.decks[0].card_rect().expect("deck A was drawn")
}

#[test]
fn a_right_click_on_a_pad_opens_the_cue_s_menu_and_deletes_nothing() {
    let mut h = Harness::new("cues-pad-menu");
    let track = loaded(&mut h);
    let id = with_hotcue(&mut h);
    let shapes = frame_with(&mut h, Vec::new());
    let pads = text_from(&shapes, "1 C", card(&h));
    assert_eq!(
        pads.len(),
        1,
        "the pad shows the type of a cue without a name"
    );

    click(&mut h, pads[0].center(), egui::PointerButton::Secondary);
    assert_eq!(h.app.decks[0].cue_menu_for(), Some(id), "the menu is open");
    let shapes = frame_with(&mut h, Vec::new());
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    // Every choice at once, no submenus: the captions, each type, the
    // memory cue and delete.
    let items = ["NAME", "TYPE", "PAD", "Fade out", "Section"];
    for item in items.into_iter().chain(["None (memory cue)", "Delete"]) {
        assert_eq!(text_at(&shapes, item, whole).len(), 1, "{item}");
    }
    // Drops and breaks are kinds of section now, not types to give a cue.
    for gone in ["Drop", "Break"] {
        assert_eq!(text_at(&shapes, gone, whole).len(), 0, "{gone}");
    }
    assert_eq!(
        stored(&h, track).len(),
        1,
        "the right-click deleted nothing"
    );
    assert!(h.app.engine_state().decks[0].hotcues[0].is_some());

    // A type straight from its column: one click, the menu closes.
    let fade_out = text_at(&shapes, "Fade out", whole)[0];
    click(&mut h, fade_out.center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(h.app.decks[0].cue_menu_for(), None, "closed");
    assert_eq!(stored(&h, track)[0].kind, CuePoint::FADE_OUT);
    assert_eq!(h.app.undo.undo_label(), Some("Change Cue Type"));

    click(&mut h, pads[0].center(), egui::PointerButton::Secondary);
    assert_eq!(h.app.decks[0].cue_menu_for(), Some(id), "open again");
    let shapes = frame_with(&mut h, Vec::new());
    let delete = text_at(&shapes, "Delete", whole)[0];
    click(&mut h, delete.center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(h.app.decks[0].cue_menu_for(), None, "closed");
    assert!(stored(&h, track).is_empty(), "Delete from the menu");
    assert_eq!(h.app.undo.undo_label(), Some("Delete Cue"));
    h.until_engine("the pad is empty", |state| {
        state.decks[0].hotcues[0].is_none()
    });
}

#[test]
fn each_edit_from_the_menu_is_one_undo_step() {
    let mut h = Harness::new("cues-menu-undo");
    let track = loaded(&mut h);
    let id = with_hotcue(&mut h);
    let edits = [
        (CueEdit::Rename("Drop".into()), "Rename Cue"),
        (CueEdit::Type(CueKind::Loop), "Change Cue Type"),
        (CueEdit::Pad(Some(3)), "Change Pad"),
        (CueEdit::Delete, "Delete Cue"),
    ];
    let mut seen = vec![stored(&h, track)];
    for (edit, label) in &edits {
        h.app.edit_cue(0, id, edit);
        h.frame();
        engine_follows(&mut h);
        assert_eq!(h.app.undo.undo_label(), Some(*label));
        seen.push(stored(&h, track));
    }
    let cue = &seen[2][0];
    assert_eq!((cue.name.as_str(), cue.kind), ("Drop", CuePoint::LOOP));
    assert!((cue.len_s - 2.0).abs() < 1e-9, "four beats at 120 BPM");
    assert_eq!(seen[3][0].hotcue, Some(3));
    h.until_engine("the deleted cue left the pads", |state| {
        state.decks[0].hotcues[0].is_none() && state.decks[0].hotcues[3].is_none()
    });
    for step in (0..edits.len()).rev() {
        h.app.undo();
        h.frame();
        engine_follows(&mut h);
        assert_eq!(stored(&h, track), seen[step], "undo of {:?}", edits[step].0);
    }
    assert_eq!(h.app.undo.undo_label(), Some("Add Cue"), "one step each");
    h.until_engine("the cue is back on pad 1", |state| {
        state.decks[0].hotcues[0].is_some()
    });
}

#[test]
fn edits_back_to_back_are_not_undone_by_the_engine_s_late_echo() {
    let mut h = Harness::new("cues-echo");
    let track = loaded(&mut h);
    let id = with_hotcue(&mut h);
    h.app.edit_cue(0, id, &CueEdit::Rename("Drop".into()));
    h.app.edit_cue(0, id, &CueEdit::Type(CueKind::Loop));
    h.frame();
    h.app.edit_cue(0, id, &CueEdit::Pad(Some(3)));
    for _ in 0..3 {
        h.frame();
    }
    engine_follows(&mut h);
    for _ in 0..3 {
        h.frame();
    }
    let cue = &stored(&h, track)[0];
    assert_eq!(
        (cue.name.as_str(), cue.kind, cue.hotcue),
        ("Drop", CuePoint::LOOP, Some(3)),
        "the deck kept every edit"
    );
    assert_eq!(h.app.undo.undo_label(), Some("Change Pad"));
    let state = h.app.engine_state();
    assert!(state.decks[0].hotcues[0].is_none() && state.decks[0].hotcues[3].is_some());
}

#[test]
fn a_pad_shows_the_cue_s_name_and_a_loop_cue_its_band() {
    let mut h = Harness::new("cues-names");
    loaded(&mut h);
    let id = with_hotcue(&mut h);
    h.app.edit_cue(0, id, &CueEdit::Rename("Drop".into()));
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    assert!(
        text_from(&shapes, "1 C", card(&h)).is_empty(),
        "the name only"
    );
    assert!(!text_from(&shapes, "1 D", card(&h)).is_empty(), "the name");

    h.app.edit_cue(0, id, &CueEdit::Type(CueKind::Loop));
    h.until_engine("the pad plays a loop", |state| {
        state.decks[0].hotcues[0].is_some_and(|c| c.loop_s.is_some())
    });
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let band = |s: &ClippedShape| match &s.shape {
        Shape::Rect(r) => {
            r.fill == crate::theme::LOOP_TYPE
                && (r.rect.height() - 3.0).abs() < 0.01
                && r.rect.width() > 3.0
        }
        _ => false,
    };
    assert!(shapes.iter().any(band), "the loop's band over its length");
}

#[test]
fn an_auto_hotcue_s_pad_reads_slanted_until_the_user_renames_it() {
    let mut h = Harness::new("cues-auto-slant");
    h.app.settings.fill_hotcues = false;
    let track = loaded(&mut h);
    let found = [crate::track_sections::Section {
        start_s: 1.0,
        name: "Drop".into(),
        kind: Some(fades_analysis::section_map::PartKind::Drop),
        cue: None,
    }];
    let cues = crate::section_cues::plan(&[], &found, 120.0, &[]).expect("a new cue");
    h.app.apply_section_cues(&[(track, cues)]);
    engine_follows(&mut h);
    h.press(Action::Hotcue { deck: 0, slot: 1 });
    h.until("the user's hotcue is in the deck's list", |app| {
        app.decks[0].cues().is_some_and(|c| c.on_slot(1).is_some())
    });
    engine_follows(&mut h);
    let shapes = frame_with(&mut h, Vec::new());
    let auto = slants(&shapes, "1 D", card(&h));
    assert!(!auto.is_empty() && auto.iter().all(|&s| s), "{auto:?}");
    let own = slants(&shapes, "2 C", card(&h));
    assert!(
        !own.is_empty() && own.iter().all(|&s| !s),
        "set by hand: {own:?}"
    );

    let id = h.app.decks[0].cues().unwrap().on_slot(0).unwrap().0;
    h.app.edit_cue(0, id, &CueEdit::Rename("Drop".into()));
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let renamed = slants(&shapes, "1 D", card(&h));
    assert!(
        !renamed.is_empty() && renamed.iter().all(|&s| !s),
        "renamed, it is the user's: {renamed:?}"
    );
}
