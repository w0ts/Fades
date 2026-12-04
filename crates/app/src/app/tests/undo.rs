//! Undo and redo of track edits, through the whole app: the collection, the
//! browser and the decks holding the track follow.

use eframe::egui;
use fades_control::Action;
use fades_library::TextField;

use super::Harness;
use crate::grid_edit::GridEdit;
use crate::track_edit::Edit;

fn title(h: &Harness, id: i64) -> String {
    h.app.browser.library_track(id).unwrap().title
}

/// A loaded track with a 120 BPM grid from 0 s.
fn loaded_with_grid(h: &mut Harness, name: &str) -> i64 {
    let id = h.tracks(&[name])[0];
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

fn hotcue_count(h: &Harness, id: i64) -> usize {
    h.app
        .browser
        .library_cues(id)
        .iter()
        .filter(|c| c.hotcue.is_some())
        .count()
}

/// One frame with the undo or redo key (Cmd on macOS, Ctrl elsewhere).
fn press_undo_key(h: &mut Harness, shift: bool) {
    let mac = cfg!(target_os = "macos");
    let modifiers = egui::Modifiers {
        shift,
        ctrl: !mac,
        mac_cmd: mac,
        command: true,
        alt: false,
    };
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        events: vec![egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }],
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
}

#[test]
fn a_rename_is_undone_and_redone() {
    let mut h = Harness::new("undo-rename");
    let id = h.tracks(&["A"])[0];
    h.frame();
    let old = title(&h, id);
    assert_eq!(h.app.undo.undo_label(), None, "nothing to undo yet");
    h.app
        .browser
        .write_changes(&[id], &[Edit::Text(TextField::Title, "New Name".into())]);
    h.frame();
    assert_eq!(title(&h, id), "New Name");
    assert_eq!(h.app.undo.undo_label(), Some("Rename"));
    h.app.undo();
    assert_eq!(title(&h, id), old);
    assert_eq!(h.app.undo.redo_label(), Some("Rename"));
    h.app.redo();
    assert_eq!(title(&h, id), "New Name");
    assert_eq!(h.app.undo.redo_label(), None);
}

#[test]
fn a_tag_change_of_several_tracks_is_one_step() {
    let mut h = Harness::new("undo-tags");
    let ids = h.tracks(&["A", "B"]);
    let lib = h.app.browser.library().unwrap();
    lib.set_text(ids[0], TextField::Artist, "Ann").unwrap();
    lib.set_text(ids[1], TextField::Artist, "Bob").unwrap();
    h.frame();
    h.app.browser.write_changes(
        &ids,
        &[
            Edit::Text(TextField::Artist, "Cat".into()),
            Edit::Rating(204),
        ],
    );
    h.frame();
    assert_eq!(h.app.undo.undo_label(), Some("Edit Tags"));
    let row = |h: &Harness, id| h.app.browser.library_track(id).unwrap();
    assert!(ids.iter().all(|&id| row(&h, id).artist == "Cat"));
    h.app.undo();
    assert_eq!(row(&h, ids[0]).artist, "Ann");
    assert_eq!(row(&h, ids[1]).artist, "Bob");
    assert!(ids.iter().all(|&id| row(&h, id).rating == 0));
    assert_eq!(h.app.undo.undo_label(), None, "both tracks in one step");
}

#[test]
fn a_new_edit_after_an_undo_drops_the_redo() {
    let mut h = Harness::new("undo-new-edit");
    let id = h.tracks(&["A"])[0];
    h.frame();
    h.app
        .browser
        .write_changes(&[id], &[Edit::Text(TextField::Title, "One".into())]);
    h.frame();
    h.app.undo();
    h.app
        .browser
        .write_changes(&[id], &[Edit::Text(TextField::Genre, "House".into())]);
    h.frame();
    assert_eq!(h.app.undo.redo_label(), None);
    assert_eq!(h.app.undo.undo_label(), Some("Edit Tags"));
}

#[test]
fn cue_add_and_delete_are_undone_on_the_loaded_deck() {
    let mut h = Harness::new("undo-cues");
    let id = loaded_with_grid(&mut h, "A");
    h.press(Action::Hotcue { deck: 0, slot: 0 });
    h.until("the hotcue is stored", |app| {
        app.browser
            .library_cues(id)
            .iter()
            .any(|c| c.hotcue == Some(0))
    });
    h.frame();
    assert_eq!(h.app.undo.undo_label(), Some("Add Cue"));

    h.app.undo();
    assert_eq!(hotcue_count(&h, id), 0, "the collection lost the cue");
    assert_eq!(
        h.app.decks[0].cues().map(|c| c.hotcues()[0].is_some()),
        Some(false),
        "the deck's cue list lost it at once"
    );
    h.until_engine("the engine lost the hotcue", |state| {
        state.decks[0].hotcues[0].is_none()
    });
    h.frame();
    assert_eq!(h.app.undo.undo_label(), None, "the restore is no new step");

    h.app.redo();
    assert_eq!(hotcue_count(&h, id), 1);
    h.until_engine("the engine has the hotcue again", |state| {
        state.decks[0].hotcues[0].is_some()
    });
    h.frame();

    h.press(Action::Hotcue { deck: 0, slot: 0 });
    h.press(Action::CueDelete { deck: 0 });
    assert_eq!(hotcue_count(&h, id), 0);
    assert_eq!(h.app.undo.undo_label(), Some("Delete Cue"));
    h.until_engine("the engine dropped the hotcue", |state| {
        state.decks[0].hotcues[0].is_none()
    });
    h.frame();
    h.app.undo();
    assert_eq!(hotcue_count(&h, id), 1, "the deleted cue is back");
    h.until_engine("and on the deck", |state| {
        state.decks[0].hotcues[0].is_some()
    });
}

#[test]
fn a_grid_change_is_undone_on_the_loaded_deck() {
    let mut h = Harness::new("undo-grid");
    let id = loaded_with_grid(&mut h, "A");
    let bpm = |h: &Harness| h.app.browser.library_track(id).unwrap().bpm;
    h.app.edit_grid(0, GridEdit::SetBpm(128.0));
    h.app.flush();
    assert_eq!(bpm(&h), Some(128.0));
    assert_eq!(h.app.undo.undo_label(), Some("Change Tempo"));
    h.until_grid(0, "the deck plays at the new tempo grid", |g| {
        (g.bpm() - 128.0).abs() < 1e-9
    });

    h.app.undo();
    h.app.flush();
    assert_eq!(bpm(&h), Some(120.0));
    h.until_grid(0, "the deck has the old grid at once", |g| {
        (g.bpm() - 120.0).abs() < 1e-9
    });
    h.app.redo();
    h.app.flush();
    assert_eq!(bpm(&h), Some(128.0));
    h.until_grid(0, "and the new one again", |g| {
        (g.bpm() - 128.0).abs() < 1e-9
    });
}

/// One frame with `events`.
fn frame_with(h: &mut Harness, events: Vec<egui::Event>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
}

fn pointer(pressed: bool) -> Vec<egui::Event> {
    // Low in the window, under the browser's one row.
    let pos = egui::pos2(750.0, 840.0);
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn a_drag_of_the_tempo_is_one_step() {
    let mut h = Harness::new("undo-drag");
    let id = loaded_with_grid(&mut h, "A");
    let bpm = |h: &Harness| h.app.browser.library_track(id).unwrap().bpm;
    frame_with(&mut h, pointer(true));
    for step in [121.0, 122.0, 123.0] {
        h.app.edit_grid(0, GridEdit::SetBpm(step));
        h.frame();
    }
    // The last frame's change arrives in the frame of the release.
    frame_with(&mut h, pointer(false));
    h.app.edit_grid(0, GridEdit::SetBpm(124.0));
    h.frame();
    h.app.edit_grid(0, GridEdit::SetBpm(125.0));
    assert_eq!(bpm(&h), Some(125.0));
    h.app.undo();
    assert_eq!(bpm(&h), Some(124.0), "an edit after the drag is a step");
    h.app.undo();
    assert_eq!(bpm(&h), Some(120.0), "the whole drag in one step");
    assert_eq!(h.app.undo.undo_label(), None);
}

#[test]
fn the_keys_undo_and_redo_but_leave_a_text_field_its_own() {
    let mut h = Harness::new("undo-keys");
    let id = h.tracks(&["A"])[0];
    h.frame();
    let old = title(&h, id);
    h.app
        .browser
        .write_changes(&[id], &[Edit::Text(TextField::Title, "Typed".into())]);
    h.frame();

    let field = egui::Id::unique("some text field");
    egui::text_edit::TextEditState::default().store(&h.ctx, field);
    h.ctx.memory_mut(|m| m.request_focus(field));
    press_undo_key(&mut h, false);
    assert_eq!(title(&h, id), "Typed", "the text field had the keyboard");

    h.ctx.memory_mut(egui::Memory::stop_text_input);
    h.frame();
    press_undo_key(&mut h, false);
    assert_eq!(title(&h, id), old);
    press_undo_key(&mut h, true);
    assert_eq!(title(&h, id), "Typed");
}
