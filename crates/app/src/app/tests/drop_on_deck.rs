//! A file dragged from the file manager onto a deck loads there and does
//! not join the collection.

use std::path::Path;

use eframe::egui;

use super::{Harness, silent_wav};

/// A file the platform hands over by its path.
#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn in_library(h: &mut Harness, file: &Path) -> bool {
    h.app
        .browser
        .with_lib_value(|lib| lib.track_by_path(&file.to_string_lossy()))
        .expect("the library answers")
        .is_some()
}

#[test]
fn a_file_dropped_on_a_deck_loads_without_joining_the_collection() {
    let mut h = Harness::new("drop-on-deck");
    h.frame();
    let file = silent_wav(&h.dir, "Dropped");
    let card = h.app.decks[1].card_rect().expect("deck B was drawn");
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        events: vec![egui::Event::PointerMoved(card.center())],
        dropped_files: vec![std::sync::Arc::new(Dropped(file.clone()))],
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    h.until("deck B loads the file", |app| app.decks[1].cues().is_some());
    assert!(!in_library(&mut h, &file), "a deck drop adds nothing");
    assert_eq!(h.app.decks[1].track_id(), None);
}

/// Drops `files` on the window with the pointer at `at`, in one frame.
fn drop_at(h: &mut Harness, at: egui::Pos2, files: &[&Path]) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        events: vec![egui::Event::PointerMoved(at)],
        dropped_files: files
            .iter()
            .map(|f| std::sync::Arc::new(Dropped(f.to_path_buf())) as _)
            .collect(),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
}

fn deck_centre(h: &Harness, deck: usize) -> egui::Pos2 {
    h.app.decks[deck]
        .card_rect()
        .expect("the deck was drawn")
        .center()
}

#[test]
fn a_dropped_file_the_collection_holds_loads_as_its_track() {
    let mut h = Harness::new("drop-known");
    let id = h.tracks(&["Known"])[0];
    h.frame();
    let file = h.dir.join("Known.wav");
    let at = deck_centre(&h, 1);
    drop_at(&mut h, at, &[&file]);
    h.until("deck B loads the track", |app| {
        app.decks[1].track_id() == Some(id)
    });
    assert_eq!(h.app.decks[0].track_id(), None);
}

#[test]
fn of_several_dropped_files_the_first_audio_one_loads_and_others_are_left() {
    let mut h = Harness::new("drop-several");
    h.frame();
    let notes = h.dir.join("Notes.txt");
    std::fs::write(&notes, "set list of Sam").unwrap();
    let at = deck_centre(&h, 1);
    drop_at(&mut h, at, &[&notes]);
    h.frame();
    assert!(h.app.decks[1].cues().is_none(), "a text file loads nothing");
    assert!(!in_library(&mut h, &notes));

    let first = silent_wav(&h.dir, "First");
    let second = silent_wav(&h.dir, "Second");
    drop_at(&mut h, at, &[&notes, &first, &second]);
    h.until("deck B loads a file", |app| app.decks[1].cues().is_some());
    h.until_engine("one deck has audio", |s| s.decks[1].loaded);
    assert!(h.app.decks[0].cues().is_none(), "only the deck under it");
    assert!(!in_library(&mut h, &first) && !in_library(&mut h, &second));
}

#[test]
fn a_drop_on_a_playing_deck_with_loads_locked_leaves_it_playing() {
    let mut h = Harness::new("drop-locked");
    h.app.settings.load_only_stopped = true;
    let id = h.tracks(&["Playing"])[0];
    h.app.load_from_library(1, id);
    h.until_engine("deck B has it", |s| s.decks[1].loaded);
    h.press(fades_control::Action::PlayPause { deck: 1 });
    h.until("deck B plays", |app| app.playing[1]);
    let other = silent_wav(&h.dir, "Other");
    let at = deck_centre(&h, 1);
    drop_at(&mut h, at, &[&other]);
    assert_eq!(h.app.decks[1].track_id(), Some(id));
    assert!(h.app.playing[1]);
    assert!(!in_library(&mut h, &other));
}

#[test]
fn a_dropped_folder_joins_the_music_folders_and_loads_no_deck() {
    let mut h = Harness::new("drop-folder");
    h.frame();
    let folder = h.dir.join("Sam Music");
    std::fs::create_dir_all(&folder).unwrap();
    let file = silent_wav(&folder, "Inside");
    let at = deck_centre(&h, 1);
    drop_at(&mut h, at, &[&folder]);
    h.until("the folder is scanned", |app| {
        app.settings.folder_scans.contains_key(&folder)
    });
    assert!(h.app.settings.collections.folders().contains(&folder));
    assert!(in_library(&mut h, &file));
    assert!(h.app.decks.iter().all(|d| d.cues().is_none()));
}
