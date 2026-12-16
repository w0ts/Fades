use std::collections::BTreeSet;

use super::*;

fn tags(artist: &str, album: &str, title: &str, track: Option<u32>) -> TrackTags {
    TrackTags {
        title: title.to_owned(),
        artist: artist.to_owned(),
        album: album.to_owned(),
        track,
        file_stem: "old name".to_owned(),
        ..TrackTags::default()
    }
}

fn named(name: &str) -> Collection {
    Collection::new(name)
}

fn layout() -> Layout {
    Layout::new(PathBuf::from("/root"))
}

#[test]
fn a_track_goes_under_artist_album_and_number() {
    let place = track_place(&tags("Ada", "First", "Dawn", Some(5)), "mp3");
    assert_eq!(place, ["Ada", "First", "05 Dawn.mp3"]);
}

#[test]
fn missing_tags_have_names_of_their_own() {
    assert_eq!(
        track_place(&TrackTags::default(), "wav"),
        ["Unknown Artist", "Singles", "Track.wav"]
    );
    let untitled = tags("", "", " ?? ", Some(3));
    assert_eq!(
        track_place(&untitled, "flac"),
        ["Unknown Artist", "Singles", "old name.flac"],
        "the file's own name, as it was"
    );
    assert_eq!(
        track_place(&tags("Ada", "", "Dawn", Some(0)), "")[2],
        "Dawn",
        "a zero is no number, and a file without an extension gets none"
    );
}

#[test]
fn the_album_artist_comes_first_and_a_second_disc_shows() {
    let tags = TrackTags {
        album_artist: "Various".to_owned(),
        disc: Some(2),
        ..tags("Ada", "Best of", "Dawn", Some(5))
    };
    assert_eq!(
        track_place(&tags, "mp3"),
        ["Various", "Best of", "2-05 Dawn.mp3"]
    );
    let first_disc = TrackTags {
        disc: Some(1),
        ..tags
    };
    assert_eq!(track_place(&first_disc, "mp3")[2], "05 Dawn.mp3");
}

#[test]
fn names_no_system_takes_are_made_safe() {
    let place = track_place(&tags("A/B", "..Hidden", "Mr. X: live?", None), "mp3");
    assert_eq!(place, ["A B", "Hidden", "Mr. X live.mp3"]);
    assert_eq!(
        track_place(&tags("con", "Nul", "a", None), "mp3")[0],
        "con_"
    );
    let composed = track_place(&tags("Caf\u{e9}", "", "x", None), "mp3");
    let apart = track_place(&tags("Cafe\u{301}", "", "x", None), "mp3");
    assert_eq!(composed, apart, "one way to write an accent");
}

#[test]
fn a_long_place_cuts_the_album_then_the_artist() {
    let size = |p: &[String]| p.iter().map(String::len).sum::<usize>() + p.len() - 1;
    let long = |c: &str| c.repeat(80);
    let short = track_place(&tags("Ada", &long("\u{e9}"), &long("t"), None), "mp3");
    assert_eq!(short[0], "Ada");
    assert_eq!(short[2].len(), 84, "the title stays whole");
    assert!(size(&short) <= MAX_PLACE_BYTES, "{}", size(&short));

    let all = track_place(
        &tags(
            &long("\u{65e5}"),
            &long("\u{65e5}"),
            &long("\u{65e5}"),
            Some(1),
        ),
        "mp3",
    );
    assert!(size(&all) <= MAX_PLACE_BYTES, "{}", size(&all));
    assert!(all.iter().all(|p| p.len() >= 20), "{all:?}");
    assert!(all[2].starts_with("01 "));
    assert_eq!(Path::new(&all[2]).extension(), Some("mp3".as_ref()));
}

#[test]
fn the_collections_folder_counts_in_the_length() {
    let long = "x".repeat(80);
    let c = Collection {
        name: long.clone(),
        ..Collection::default()
    };
    let folder = layout().receives_in(Receiver::Collection(&c));
    let target = layout().track_in(&folder, &tags(&long, &long, &long, None), "mp3");
    let inside = target.strip_prefix("/root").expect("in the root");
    assert!(
        inside.to_string_lossy().len() <= MAX_PLACE_BYTES,
        "{inside:?}"
    );
}

#[test]
fn a_taken_name_gets_a_number_unless_it_is_the_same_file() {
    let taken: BTreeSet<String> = ["/r/a.mp3", "/r/a (2).mp3"]
        .iter()
        .map(|p| path_key(Path::new(p)))
        .collect();
    let is_taken = |p: &Path| taken.contains(&path_key(p));
    let at = |p: &str| PathBuf::from(p);
    assert_eq!(
        settle(Path::new("/r/b.mp3"), is_taken, |_| false),
        Target::Place(at("/r/b.mp3"))
    );
    assert_eq!(
        settle(Path::new("/r/A.mp3"), is_taken, |_| false),
        Target::Place(at("/r/A (3).mp3")),
        "case does not tell two files apart"
    );
    assert_eq!(
        settle(Path::new("/r/a.mp3"), is_taken, |p| p
            .ends_with("a (2).mp3")),
        Target::Already(at("/r/a (2).mp3"))
    );
}

#[test]
fn a_path_has_one_key_however_its_parts_are_separated() {
    let parts: PathBuf = ["r", "House", "a.mp3"].iter().collect();
    assert_eq!(path_key(&parts), path_key(Path::new("r/house//A.mp3")));
    assert_ne!(path_key(&parts), path_key(Path::new("r/House a.mp3")));
}

#[test]
fn the_same_content_is_found_by_size_and_bytes() {
    let dir = tempfile::tempdir().expect("a folder");
    let file = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).expect("written");
        path
    };
    let (a, b) = (file("a", b"music"), file("b", b"music"));
    let (other, longer) = (file("c", b"noise"), file("d", b"music, longer"));
    assert!(same_content(&a, &b).expect("read"));
    assert!(!same_content(&a, &other).expect("read"));
    assert!(!same_content(&a, &longer).expect("read"));
    assert!(same_content(&a, &dir.path().join("gone")).is_err());
}

#[test]
fn every_folder_is_inside_the_root() {
    let l = layout();
    let folders = [
        (l.recordings(), "Recordings"),
        (l.sets(), "Sets"),
        (l.samples(), "Samples"),
        (l.sample_sets(), "Sample Sets"),
        (l.stems(), "Stems"),
        (l.imported(), "Imported"),
        (l.received(), "Received"),
        (l.staging(), ".staging"),
        (l.collection(&named("Techno / House")), "Techno House"),
    ];
    for (folder, name) in folders {
        assert_eq!(folder, Path::new("/root").join(name));
    }
}

#[test]
fn a_collection_never_shares_a_folder_of_fades_own() {
    assert_eq!(
        layout().collection(&named("sets")),
        Path::new("/root/sets (2)"),
        "any case"
    );
    assert_eq!(
        layout().collection(&named("Settings")),
        Path::new("/root/Settings")
    );
}

#[test]
fn received_music_goes_to_its_collection_or_its_sender() {
    let tags = tags("Ada", "First", "Dawn", Some(5));
    let own = Collection {
        name: "House".to_owned(),
        // A folder added by the person is never written to unasked.
        folders: vec![PathBuf::from("/usb/House")],
        ..Collection::default()
    };
    let picked = Collection {
        receive: Some(PathBuf::from("/usb/House/New")),
        ..own.clone()
    };
    let to = |r| layout().track_in(&layout().receives_in(r), &tags, "mp3");
    assert_eq!(
        to(Receiver::Collection(&own)),
        Path::new("/root/House/Ada/First/05 Dawn.mp3")
    );
    assert_eq!(
        to(Receiver::Collection(&picked)),
        Path::new("/usb/House/New/Ada/First/05 Dawn.mp3")
    );
    assert_eq!(
        to(Receiver::Person {
            sender_folder: "Grace"
        }),
        Path::new("/root/Received/Grace/Ada/First/05 Dawn.mp3")
    );
}

/// A file of an earlier version has no root: every folder stays as it was.
/// Values that cannot be read do not take the others with them.
#[test]
fn settings_without_a_root_or_with_a_broken_one_read_as_before() {
    use crate::storage::root::{MoveState, RootKind};
    let (old, _) = crate::prefs::Settings::from_json(r#"{"recordings_dir":"/me/Takes"}"#);
    assert_eq!(old.storage_root, None);
    assert_eq!(old.storage_move, MoveState::Never);
    assert_eq!(old.setup, crate::setup::SetupState::default());
    assert_eq!(old.recordings_dir, Path::new("/me/Takes"));
    let broken = r#"{"storage_root":7,"storage_root_kind":"moon","storage_move":[],
        "setup":"yes","recordings_dir":"/me/Takes"}"#;
    let (read, _) = crate::prefs::Settings::from_json(broken);
    assert_eq!(read.storage_root, None);
    assert_eq!(read.storage_root_kind, RootKind::InFades);
    assert_eq!(read.setup, old.setup);
    assert_eq!(read.recordings_dir, Path::new("/me/Takes"));
}

/// On an iPhone or iPad a saved root follows the app's container, which has
/// a new name after a reinstall.
#[test]
fn a_saved_root_follows_the_container() {
    let saved = r#"{"storage_root":"/var/Containers/Data/Application/OLD/Documents"}"#;
    let text = crate::dirs::rebase_container(saved, "/var/Containers/Data/Application/NEW");
    let (settings, _) = crate::prefs::Settings::from_json(&text);
    assert_eq!(
        settings.storage_root.as_deref(),
        Some(Path::new("/var/Containers/Data/Application/NEW/Documents"))
    );
}
