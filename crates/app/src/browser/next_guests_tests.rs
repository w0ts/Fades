//! A guest drive's analysed tracks in Next.

use std::path::PathBuf;

use fades_library::Library;
use fades_library::drive_analysis::TrackAnalysis;
use fades_library::external::ExternalTrack;

use crate::browser::{Browser, Source};
use crate::guests::next_pool::{DriveFile, next_index};

fn browser(files: &[&str]) -> Browser {
    let mut b = Browser::with_library(Library::open_in_memory().map_err(|e| e.to_string()));
    let paths: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    b.add_files(&paths);
    b.show(Source::Collection);
    b
}

fn track(artist: &str, title: &str) -> ExternalTrack {
    ExternalTrack {
        path: format!("/Volumes/KEY/{artist} - {title}.mp3"),
        artist: artist.into(),
        title: title.into(),
        ..ExternalTrack::default()
    }
}

/// The KEY drive, ticked, with Zed's Omega and Bob's Beta, both analysed.
fn with_key(b: &mut Browser) -> u64 {
    let id = b.add_read_guest(
        "KEY",
        vec![track("Zed", "Omega"), track("Bob", "Beta")],
        None,
    );
    b.set_guest_collections(&["KEY".to_owned()]);
    let a = TrackAnalysis {
        bpm: Some(124.0),
        ..TrackAnalysis::default()
    };
    let tracks = ["Zed - Omega.mp3", "Bob - Beta.mp3"]
        .map(|p| (p.to_owned(), a.clone()))
        .into_iter()
        .collect();
    b.set_guest_file(
        id,
        DriveFile::Read {
            tracks,
            skipped: false,
        },
    );
    id
}

fn next_titles(b: &mut Browser) -> Vec<String> {
    b.open_matching();
    b.update_matches();
    b.recompute();
    b.view
        .iter()
        .map(|&id| b.row(id).unwrap().title.clone())
        .collect()
}

#[test]
fn next_lists_a_guest_track_its_drive_file_describes() {
    let mut b = browser(&["/m/Ann - Alpha.mp3"]);
    let id = with_key(&mut b);
    let mut titles = next_titles(&mut b);
    titles.sort();
    assert_eq!(titles, ["Alpha", "Beta", "Omega"]);
    let guest_row = b
        .view
        .iter()
        .copied()
        .find(|&r| b.row(r).is_some_and(|t| t.title == "Omega"))
        .unwrap();
    assert!(next_index(guest_row).is_some(), "an id of its own");
    assert_eq!(
        b.row(guest_row).unwrap().bpm,
        Some(124.0),
        "the file's tempo"
    );
    let load = b
        .guest_load(guest_row)
        .expect("loads as from the guest list");
    assert_eq!(
        (load.play.guest, load.track.title.as_str()),
        (crate::guests::Whose::Drive(id), "Omega")
    );
    assert!(b.read_only(guest_row), "never imported");
    assert!(b.next_notes().is_empty(), "a drive with its file");
}

#[test]
fn next_leaves_out_a_guest_track_that_is_the_same_song_as_a_library_track() {
    let mut b = browser(&["/m/Bob - Beta.mp3"]);
    with_key(&mut b);
    let mut titles = next_titles(&mut b);
    titles.sort();
    assert_eq!(titles, ["Beta", "Omega"], "the library's Beta, once");
    let beta = b
        .view
        .iter()
        .copied()
        .find(|&r| b.row(r).is_some_and(|t| t.title == "Beta"))
        .unwrap();
    assert!(beta > 0, "the library's copy wins");
}

#[test]
fn next_says_why_a_drive_without_its_file_is_not_suggested() {
    let mut b = browser(&["/m/Ann - Alpha.mp3"]);
    let id = with_key(&mut b);
    b.set_guest_file(id, DriveFile::Absent);
    assert_eq!(next_titles(&mut b), ["Alpha"]);
    assert_eq!(
        b.next_notes(),
        ["This drive has no Fades analysis: right-click it and choose Analyse."]
    );
    b.set_guest_collections(&[]);
    assert!(b.next_notes().is_empty(), "not ticked");
    assert_eq!(next_titles(&mut b), ["Alpha"]);
}

#[test]
fn next_lists_the_users_own_keys_tracks_the_library_does_not_hold() {
    let mut b = browser(&["/m/Ann - Alpha.mp3"]);
    // An export of this computer: Omega was exported from Ann's Alpha.
    let id = b.add_read_guest(
        "KEY",
        vec![track("Zed", "Omega"), track("Bob", "Beta")],
        Some(vec![Some("/m/Ann - Alpha.mp3".into()), None]),
    );
    b.set_guest_collections(&["KEY".to_owned()]);
    let a = TrackAnalysis {
        bpm: Some(124.0),
        ..TrackAnalysis::default()
    };
    let tracks = ["Zed - Omega.mp3", "Bob - Beta.mp3"]
        .map(|p| (p.to_owned(), a.clone()))
        .into_iter()
        .collect();
    b.set_guest_file(
        id,
        DriveFile::Read {
            tracks,
            skipped: false,
        },
    );
    let mut titles = next_titles(&mut b);
    titles.sort();
    assert_eq!(titles, ["Alpha", "Beta"], "Omega is the library's Alpha");
}
