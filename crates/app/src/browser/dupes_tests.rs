//! The Duplicates page with the browser: its entry, the search, and what
//! each choice does to the library.

use std::path::PathBuf;

use eframe::egui;
use fades_library::{AnalysisUpdate, NodeKind};

use super::dupes::{Plan, Then, confirmation};
use super::list_ui_tests::{browser, click_text, context, frame};
use super::{Browser, TreeNode};
use crate::trash::{Own, Trash};

fn texts(b: &mut Browser, ctx: &egui::Context) -> Vec<String> {
    frame(b, ctx, Vec::new())
        .into_iter()
        .map(|(t, _)| t)
        .collect()
}

fn ids(b: &mut Browser) -> Vec<i64> {
    let lib = b.library().unwrap();
    lib.tracks().unwrap().iter().map(|t| t.id).collect()
}

/// The browser's two tracks, given one audio identity: exact copies.
fn twins() -> (Browser, i64, i64) {
    let mut b = browser();
    let ids = ids(&mut b);
    let lib = b.library().unwrap();
    for &id in &ids {
        assert!(lib.set_track_uid(id, "same-audio").unwrap());
    }
    b.refresh();
    (b, ids[0], ids[1])
}

fn search(b: &mut Browser) {
    b.find_dupes();
    b.wait_for_dupes();
}

fn plan_of(b: &Browser) -> Plan {
    b.dupes.found.as_ref().unwrap().groups[0].plan()
}

#[test]
fn the_entry_opens_the_page_and_its_search_finds_the_copies() {
    let ctx = context();
    let (mut b, first, second) = twins();
    let drawn = texts(&mut b, &ctx);
    assert!(drawn.iter().any(|t| t == "Duplicates"), "{drawn:?}");
    click_text(&mut b, &ctx, "Duplicates");
    assert!(b.dupes.page);
    let page = texts(&mut b, &ctx);
    assert!(
        page.iter()
            .any(|t| t == "Find the tracks that are one recording, to merge them."),
        "{page:?}"
    );
    assert!(!page.iter().any(|t| t == "TITLE"), "no track list");
    click_text(&mut b, &ctx, "Find Duplicates");
    b.wait_for_dupes();
    let found = b.dupes.found.clone().unwrap();
    assert_eq!(found.groups.len(), 1);
    assert_eq!(found.groups[0].tracks, [first, second]);
    assert_eq!(
        found.groups[0].keep, first,
        "equal copies: the first is kept"
    );
    assert_eq!(found.groups[0].then, Then::Merge);
    assert_eq!(found.unmeasured, 2);
    let page = texts(&mut b, &ctx);
    for shown in [
        "2 copies",
        "Merge, keep the files",
        "Not duplicates",
        "Apply",
    ] {
        assert!(page.iter().any(|t| t == shown), "{shown} in {page:?}");
    }
    assert!(
        page.iter().any(|t| t
            == "1 group of duplicates.   ·   2 tracks are not measured yet: they are found only as exact copies."),
        "{page:?}"
    );
    click_text(&mut b, &ctx, "Collections");
    assert!(!b.dupes.page, "a list brings the tracks back");
}

#[test]
fn a_click_anywhere_in_a_row_keeps_that_copy() {
    let ctx = context();
    let (mut b, first, second) = twins();
    search(&mut b);
    b.open_dupes_page();
    let kept = |b: &Browser| b.dupes.found.as_ref().unwrap().groups[0].keep;
    assert_eq!(kept(&b), first);
    // The table settles its column widths over its first frames.
    texts(&mut b, &ctx);
    click_text(&mut b, &ctx, "/m/Bob - B.mp3");
    assert_eq!(kept(&b), second, "its path");
    click_text(&mut b, &ctx, "Ann");
    assert_eq!(kept(&b), first, "its artist");
    click_text(&mut b, &ctx, "2 copies");
    assert_eq!(kept(&b), first, "the group's own line picks nothing");
}

#[test]
fn merging_keeps_the_chosen_copy_in_the_others_places() {
    let (mut b, first, second) = twins();
    let lib = b.library().unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Set", None)
        .unwrap();
    lib.add_to_playlist(list, &[first]).unwrap();
    b.refresh();
    search(&mut b);
    // The user keeps the second copy.
    b.dupes.found.as_mut().unwrap().groups[0].keep = second;
    b.apply_dupes_group(0);
    assert!(b.ask.is_none(), "merging alone is not asked");
    assert_eq!(ids(&mut b), [second]);
    let lib = b.library().unwrap();
    assert_eq!(lib.node_tracks(list).unwrap(), [second]);
    assert_eq!(b.dupes.found.as_ref().unwrap().groups.len(), 0);
    assert!(b.dupes.status.ends_with(" 1"), "{}", b.dupes.status);
    assert!(
        b.undo_notes
            .iter()
            .any(|n| matches!(n, crate::undo::Note::Removed(t) if t == &[first]))
    );
}

#[test]
fn files_go_to_the_trash_only_once_confirmed() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Browser::in_memory();
    let files = ["Ann - A.mp3", "Bob - B.mp3"].map(|n| dir.path().join(n));
    for file in &files {
        std::fs::write(file, b"x").unwrap();
    }
    let added = b.add_files(&files);
    let (first, second) = (added[0], added[1]);
    let lib = b.library().unwrap();
    for id in [first, second] {
        assert!(lib.set_track_uid(id, "same-audio").unwrap());
    }
    let list = lib
        .create_node(None, NodeKind::Playlist, "Friday", None)
        .unwrap();
    lib.add_to_playlist(list, &[second]).unwrap();
    b.refresh();
    b.set_trash(Trash::Own(Own::new(dir.path().join(".trash"))));
    search(&mut b);
    b.dupes.found.as_mut().unwrap().groups[0].then = Then::Trash;
    b.apply_dupes_group(0);
    assert!(b.ask.is_some(), "asked first");
    assert_eq!(ids(&mut b), [first, second], "nothing done yet");
    let plan = plan_of(&b);
    let (kept, merged) = (plan.keep, plan.others[0]);
    b.ask = None;
    b.merge_now(&[plan]);
    b.wait_for_deletion();
    b.wait_for_trash();
    assert_eq!(ids(&mut b), [kept]);
    let file_of = |id| &files[usize::from(id == second)];
    assert!(file_of(kept).is_file() && !file_of(merged).exists());

    // Put back, it is a track again; the copy kept has its places.
    let item = b.trash.listing.items[0].id.clone();
    b.put_back(vec![item]);
    b.wait_for_trash();
    assert!(file_of(merged).is_file());
    assert_eq!(ids(&mut b).len(), 2);
    let lib = b.library().unwrap();
    assert_eq!(lib.node_tracks(list).unwrap(), [kept]);
}

#[test]
fn a_group_set_aside_is_not_proposed_again() {
    let (mut b, first, second) = twins();
    search(&mut b);
    b.dupes.found.as_mut().unwrap().groups[0].then = Then::Apart;
    b.apply_dupes_group(0);
    assert_eq!(ids(&mut b), [first, second], "both stay");
    search(&mut b);
    assert_eq!(b.dupes.found.as_ref().unwrap().groups.len(), 0);
}

#[test]
fn a_track_on_a_deck_is_not_merged_away() {
    let (mut b, first, second) = twins();
    search(&mut b);
    b.set_loaded(vec![second]);
    b.apply_dupes_group(0);
    assert_eq!(ids(&mut b), [first, second]);
    assert_eq!(
        b.dupes.found.as_ref().unwrap().groups.len(),
        1,
        "left for later"
    );
}

#[test]
fn merge_all_asks_with_what_each_choice_does() {
    let plans = [
        Plan {
            keep: 1,
            others: vec![2, 3],
            then: Then::Trash,
        },
        Plan {
            keep: 4,
            others: vec![5],
            then: Then::Merge,
        },
        Plan {
            keep: 6,
            others: vec![7],
            then: Then::Apart,
        },
    ];
    assert_eq!(
        confirmation(&plans),
        "2 group(s) are merged: 3 track(s) leave the collection; their playlist places, plays and cues go to the copy kept. 2 file(s) go to the Trash. 1 group(s) are set aside as not duplicates."
    );
    let (mut b, _, _) = twins();
    search(&mut b);
    b.merge_all_dupes();
    assert!(b.ask.is_some());
}

#[test]
fn a_hidden_entry_closes_its_page() {
    let mut b = browser();
    b.open_dupes_page();
    b.open_tagging_page();
    assert!(!b.dupes.page, "one page at a time");
    b.open_dupes_page();
    assert!(!b.tagging_page_shown());
    b.set_hidden_nodes(&[TreeNode::Duplicates]);
    assert!(!b.dupes.page);
}

/// A library file of its own, with files of the same bytes: the search
/// reads their identities on its own connection and finds them.
#[test]
fn the_search_reads_the_identities_of_likely_copies() {
    let dir = std::env::temp_dir().join(format!("fades-dupes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = ["One.wav", "Copy of One.wav", "Other.wav"]
        .iter()
        .map(|n| dir.join(n))
        .collect();
    std::fs::write(&files[0], b"synthetic audio bytes").unwrap();
    std::fs::write(&files[1], b"synthetic audio bytes").unwrap();
    std::fs::write(&files[2], b"other synthetic bytes").unwrap();
    let mut b = Browser::in_file(&dir.join("library.sqlite"));
    let added = b.add_files(&files);
    let lib = b.library().unwrap();
    for &id in &added {
        let length = AnalysisUpdate {
            duration_s: Some(200.0),
            ..AnalysisUpdate::default()
        };
        lib.save_analysis(id, &length).unwrap();
    }
    assert_eq!(lib.uid_coverage().unwrap(), (0, 3));
    b.refresh();
    search(&mut b);
    let found = b.dupes.found.clone().unwrap();
    assert_eq!(found.groups.len(), 1);
    assert_eq!(found.groups[0].tracks, added[..2]);
    drop(b);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_search_looks_only_at_the_active_collections_tracks() {
    let (mut b, first, _second) = twins();
    // The ticked collections hold the first copy only.
    b.collections.members = Some(std::iter::once(first).collect());
    search(&mut b);
    assert_eq!(
        b.dupes.found.as_ref().unwrap().groups.len(),
        0,
        "a copy outside the ticked collections is not a duplicate here"
    );
    b.collections.members = None;
    search(&mut b);
    assert_eq!(b.dupes.found.as_ref().unwrap().groups.len(), 1);
}
