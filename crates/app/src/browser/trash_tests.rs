//! Deleting through the browser, and Fades' own trash: what leaves the
//! library and when, what a refusal keeps, what comes back, and the page.

use std::path::{Path, PathBuf};

use eframe::egui;
use fades_library::NodeKind;
use tempfile::TempDir;

use super::list_ui_tests::{click_text, context, frame};
use super::trash_desk::empty_question;
use super::{Browser, ListPage, Source};
use crate::trash::{KeepFor, Own, Put, Trash};

/// A browser with `names` in its library, their files in a folder of the
/// test, and Fades' own trash beside them.
struct Desk {
    dir: TempDir,
    b: Browser,
    ids: Vec<i64>,
}

impl Desk {
    fn new(names: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = names.iter().map(|n| dir.path().join(n)).collect();
        for file in &files {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"1234").unwrap();
        }
        let mut b = Browser::in_memory();
        let ids = b.add_files(&files);
        b.set_trash(Trash::Own(Own::new(dir.path().join(".trash"))));
        b.wait_for_trash();
        Self { dir, b, ids }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn own(&self) -> Own {
        Own::new(self.dir.path().join(".trash"))
    }

    fn delete(&mut self, ids: &[i64]) {
        self.b.delete_tracks(ids, true);
        self.b.wait_for_deletion();
        self.b.wait_for_trash();
    }

    fn items(&self) -> Vec<(String, String)> {
        let items = &self.b.trash.listing.items;
        items
            .iter()
            .map(|i| (i.id.clone(), i.name.clone()))
            .collect()
    }

    fn texts(&mut self, ctx: &egui::Context) -> Vec<String> {
        // A table's first frame only measures it.
        frame(&mut self.b, ctx, Vec::new());
        let drawn = frame(&mut self.b, ctx, Vec::new());
        drawn.into_iter().map(|(t, _)| t).collect()
    }
}

/// A drive without a Trash.
fn refuses(_: &Path) -> Result<(), String> {
    Err("no Trash on this drive".into())
}

#[test]
fn a_deleted_track_comes_back_with_its_rating_and_its_places() {
    let mut d = Desk::new(&["Ann - A.mp3", "Bob - B.mp3"]);
    let (a, other) = (d.ids[0], d.ids[1]);
    let lib = d.b.library().unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Friday", None)
        .unwrap();
    lib.add_to_playlist(list, &[a, other]).unwrap();
    lib.set_rating(a, 4).unwrap();
    d.b.refresh();

    d.delete(&[a]);
    assert!(!d.file("Ann - A.mp3").exists());
    assert_eq!(d.b.rows.len(), 1);
    assert_eq!(d.items()[0].1, "Ann - A");
    assert!(d.b.take_files_moved());

    let id = d.items()[0].0.clone();
    d.b.put_back(vec![id]);
    d.b.wait_for_trash();
    assert!(d.file("Ann - A.mp3").is_file());
    assert_eq!(d.b.rows.len(), 2);
    let back = d.b.rows.iter().find(|r| r.id != other).unwrap().clone();
    assert_eq!(back.rating, 4);
    let lib = d.b.library().unwrap();
    assert_eq!(lib.node_tracks(list).unwrap(), [back.id, other]);
    assert_eq!(d.items(), []);
    assert_eq!(d.own().list().unreadable, 0, "nothing left behind");
}

#[test]
fn out_of_the_collection_alone_leaves_the_file() {
    let mut d = Desk::new(&["a.mp3"]);
    d.b.delete_tracks(&d.ids.clone(), false);
    d.b.wait_for_deletion();
    assert_eq!(d.b.rows.len(), 0);
    assert!(d.file("a.mp3").is_file());
    assert_eq!(d.own().list().items.len(), 0);
}

#[test]
fn a_file_the_trash_refuses_stays_with_its_track_until_deleted_for_good() {
    let mut d = Desk::new(&["a.mp3"]);
    d.b.set_trash(Trash::System(refuses));
    d.b.delete_tracks(&d.ids.clone(), true);
    d.b.wait_for_deletion();
    assert!(d.file("a.mp3").is_file(), "nothing is deleted");
    assert_eq!(d.b.rows.len(), 1, "and the track stays");
    assert!(
        d.b.trash_asks(),
        "deleting for good is a question of its own"
    );
    d.b.answer_trash_yes();
    d.b.wait_for_deletion();
    assert!(!d.file("a.mp3").exists());
    assert_eq!(d.b.rows.len(), 0);
    assert!(!d.b.trash_asks());
}

#[test]
fn a_missing_file_does_not_keep_its_track() {
    let mut d = Desk::new(&["a.mp3"]);
    std::fs::remove_file(d.file("a.mp3")).unwrap();
    d.delete(&d.ids.clone());
    assert_eq!(d.b.rows.len(), 0);
    assert_eq!(d.items(), []);
}

#[test]
fn another_applications_files_are_never_touched() {
    let name = format!("{}/a.mp3", fades_formats::interop::DATA_FOLDER);
    let mut d = Desk::new(&[&name]);
    d.delete(&d.ids.clone());
    assert!(d.file(&name).is_file());
    assert_eq!(d.items(), []);
}

#[test]
fn a_recording_leaves_its_list_only_once_its_file_is_in_the_trash() {
    let mut d = Desk::new(&["x.mp3", "Take a.wav", "Take b.wav"]);
    let takes = [d.file("Take a.wav"), d.file("Take b.wav")];
    d.b.add_recordings(&takes);
    d.b.show(Source::Recordings);
    assert_eq!(d.b.view.len(), 2);
    d.b.selection.select(0);
    d.b.set_trash(Trash::System(refuses));
    d.b.delete_recordings();
    d.b.wait_for_deletion();
    assert_eq!(d.b.view.len(), 2, "refused: it stays listed");

    d.b.set_trash(Trash::Own(d.own()));
    d.b.selection.select(0);
    let gone = d.b.view[0];
    d.b.delete_recordings();
    d.b.wait_for_deletion();
    d.b.wait_for_trash();
    assert_eq!(d.b.view.len(), 1);
    assert!(!d.b.view.contains(&gone));
    assert_eq!(takes.iter().filter(|t| t.exists()).count(), 1);
    assert_eq!(d.b.rows.len(), 3, "the collection keeps the entries");

    // Back in its place, it is one track, listed again.
    let id = d.items()[0].0.clone();
    d.b.put_back(vec![id]);
    d.b.wait_for_trash();
    assert!(takes.iter().all(|t| t.exists()));
    assert_eq!(d.b.rows.len(), 3);
    d.b.show(Source::Recordings);
    assert_eq!(d.b.view.len(), 2);
}

#[test]
fn emptying_asks_with_the_count_and_the_size_and_ignores_the_time_chosen() {
    let mut d = Desk::new(&["a.mp3", "b.mp3"]);
    assert!(!d.b.trash_held().unwrap().can_empty());
    d.b.ask_empty_trash();
    assert!(!d.b.trash_asks(), "nothing to empty, nothing asked");
    d.delete(&d.ids.clone());
    d.b.keep_deleted_for(KeepFor::Never);
    d.b.wait_for_trash();
    let held = d.b.trash_held().unwrap();
    assert_eq!((held.files, held.bytes, held.can_empty()), (2, 8, true));
    let question = empty_question(held);
    assert!(
        question.starts_with("Delete all 2 files in the Trash (") && question.contains("for good"),
        "{question}"
    );
    d.b.ask_empty_trash();
    assert_eq!(d.own().list().items.len(), 2, "not before the answer");
    // Another comes in while the question is open: it was not counted.
    let late = d.file("late.mp3");
    std::fs::write(&late, b"x").unwrap();
    let put = Put {
        file: late,
        ..Put::default()
    };
    d.own().put(&put, crate::trash::now_ms()).unwrap();
    d.b.answer_trash_yes();
    d.b.wait_for_trash();
    assert_eq!(d.items().len(), 1);
    assert_eq!(d.items()[0].1, "late.mp3");
    d.b.ask_empty_trash();
    d.b.answer_trash_yes();
    d.b.wait_for_trash();
    assert!(!d.b.trash_held().unwrap().can_empty());
}

#[test]
fn what_is_due_goes_at_the_start_and_is_said() {
    let d = Desk::new(&["a.mp3"]);
    let file = d.file("old.mp3");
    std::fs::write(&file, b"x").unwrap();
    let put = Put {
        file,
        ..Put::default()
    };
    let day = 24 * 60 * 60 * 1000;
    let now = crate::trash::now_ms();
    d.own().put(&put, now - 8 * day).unwrap();
    let start = |keep| {
        d.own().keep_for(keep).unwrap();
        // The app was last open the day before.
        crate::trash::looked_at(&d.dir.path().join(".trash"), now - day);
        let mut b = Browser::in_memory();
        b.set_trash(Trash::Own(d.own()));
        b.tick_trash();
        b.wait_for_trash();
        b
    };
    let b = start(KeepFor::Never);
    assert_eq!(b.trash.listing.items.len(), 1, "never");
    assert_eq!(b.trash_held().unwrap().keep, KeepFor::Never);
    let b = start(KeepFor::Week);
    assert_eq!(b.trash.listing.items.len(), 0);
    let said = "Deleted for good: 1 file (1 B), in the Trash for 7 days";
    assert!(b.activity.entries().any(|e| e.text == said));
}

#[test]
fn what_is_due_is_said_with_its_time_before_the_trash_was_first_listed() {
    let d = Desk::new(&["a.mp3"]);
    let file = d.file("old.mp3");
    std::fs::write(&file, b"x").unwrap();
    let put = Put {
        file,
        ..Put::default()
    };
    let day = 24 * 60 * 60 * 1000;
    let now = crate::trash::now_ms();
    d.own().put(&put, now - 8 * day).unwrap();
    d.own().keep_for(KeepFor::Week).unwrap();
    crate::trash::looked_at(&d.dir.path().join(".trash"), now - day);
    let mut b = Browser::in_memory();
    // Not `set_trash`, which lists it: that list has not come yet.
    b.trash.trash = Trash::Own(d.own());
    b.tick_trash();
    b.wait_for_trash();
    let said = "Deleted for good: 1 file (1 B), in the Trash for 7 days";
    assert!(b.activity.entries().any(|e| e.text == said));
}

#[test]
fn the_page_is_listed_while_it_holds_files_and_acts_on_each() {
    let ctx = context();
    let mut d = Desk::new(&["Ann - A.mp3", "Bob - B.mp3"]);
    let shown = d.texts(&ctx);
    assert!(!shown.iter().any(|t| t == "Trash"), "empty: not listed");
    d.delete(&d.ids.clone());
    click_text(&mut d.b, &ctx, "Trash");
    assert_eq!(d.b.list_page, Some(ListPage::Trash));
    let shown = d.texts(&ctx);
    for text in [
        "Ann - A",
        "Bob - B",
        "Put Back",
        "Delete Now",
        "Empty Trash",
    ] {
        assert!(shown.iter().any(|t| t == text), "{text}: {shown:?}");
    }
    assert!(shown.iter().any(|t| t.contains("30 days")), "{shown:?}");

    click_text(&mut d.b, &ctx, "Put Back");
    d.b.wait_for_trash();
    assert_eq!(d.items().len(), 1);
    assert_eq!(d.b.rows.len(), 1);
    d.texts(&ctx);
    click_text(&mut d.b, &ctx, "Delete Now");
    assert!(d.b.trash_asks());
    assert_eq!(d.own().list().items.len(), 1, "not before the answer");
    d.b.answer_trash_yes();
    d.b.wait_for_trash();
    assert_eq!(d.items(), []);
    let shown = d.texts(&ctx);
    assert!(shown.iter().any(|t| t == "The Trash is empty"), "{shown:?}");
    d.b.show(Source::Collection);
    assert_eq!(d.b.list_page, None, "a list closes it");
}

#[test]
fn on_computers_there_is_no_page_and_nothing_to_empty() {
    let ctx = context();
    let mut d = Desk::new(&["a.mp3"]);
    d.b.set_trash(Trash::System(refuses));
    assert_eq!(d.b.trash_held(), None);
    assert!(!d.texts(&ctx).iter().any(|t| t == "Trash"));
}
