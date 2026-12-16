use std::path::Path;

use super::*;

/// Collection (/Music) and USB (/Volumes/USB/Gig), USB alone on.
fn two() -> Collections {
    let home = Collections::from_folders(vec![PathBuf::from("/Music")]);
    let both = home
        .created("USB")
        .unwrap()
        .with_folder(1, PathBuf::from("/Volumes/USB/Gig"))
        .unwrap();
    both.toggled(0).unwrap()
}

const TRACKS: [(i64, &str); 4] = [
    (1, "/Music/House/a.mp3"),
    (2, "/Volumes/USB/Gig/b.mp3"),
    (3, "/Downloads/c.mp3"),
    (4, "/Volumes/USB/Gig2/d.mp3"),
];

fn members_of(c: &Collections) -> Option<Vec<i64>> {
    let (folders, scope) = c.scope();
    let mut ids: Vec<i64> = scope
        .members(TRACKS.into_iter(), &folders)?
        .into_iter()
        .collect();
    ids.sort_unstable();
    Some(ids)
}

#[test]
fn one_collection_holds_every_track_as_before() {
    let one = Collections::from_folders(vec![PathBuf::from("/Music")]);
    assert_eq!(members_of(&one), None, "no filter at all");
    let (folders, scope) = one.scope();
    assert!(scope.holds("/anywhere/x.mp3", &folders));
}

#[test]
fn a_track_belongs_by_its_folder_and_loose_tracks_to_the_first() {
    let usb = two();
    assert_eq!(usb.active(), [1]);
    assert_eq!(members_of(&usb), Some(vec![2]), "USB: its folder only");
    let home = usb.toggled(0).unwrap().toggled(1).unwrap();
    assert_eq!(
        members_of(&home),
        Some(vec![1, 3, 4]),
        "the first: its folder and the tracks in no collection's folder"
    );
}

#[test]
fn several_active_collections_show_the_union() {
    let both = two().toggled(0).unwrap();
    assert_eq!(both.active(), [0, 1]);
    assert_eq!(members_of(&both), None, "nothing is outside both");
    assert_eq!(
        both.folders(),
        [PathBuf::from("/Music"), PathBuf::from("/Volumes/USB/Gig")]
    );
    assert_eq!(both.active_names().join(" + "), "Collection + USB");
    let third = both.created("Club").unwrap();
    assert_eq!(third.active(), [0, 1, 2], "a new one joins those on");
}

#[test]
fn overlapping_folders_put_a_track_in_both() {
    let c = two()
        .without_folder(1, Path::new("/Volumes/USB/Gig"))
        .unwrap()
        .with_folder(1, PathBuf::from("/Music/House"))
        .unwrap();
    assert_eq!(members_of(&c), Some(vec![1]));
    assert_eq!(
        members_of(&c.toggled(0).unwrap().toggled(1).unwrap()),
        Some(vec![1, 2, 3, 4]),
        "the USB track is in no collection's folder now: the first holds it"
    );
}

#[test]
fn the_last_active_collection_can_go_and_none_means_no_track() {
    let usb = two();
    let none = usb.toggled(1).expect("the last one on goes too");
    assert_eq!(none.active(), Vec::<usize>::new());
    assert_eq!(none.list().len(), 2, "the collections stay");
    assert_eq!(none.active_names(), Vec::<&str>::new());
    assert_eq!(none.folders(), Vec::<PathBuf>::new());
    assert_eq!(members_of(&none), Some(vec![]), "a filter of nothing");
    assert_eq!(none.target(), 0, "an import goes to the first, off");
    assert_eq!(usb.toggled(7), None);
    assert_eq!(none.toggled(1).unwrap().active(), [1], "and back on");
    assert_eq!(none.toggled(0).unwrap().active(), [0]);
    assert_eq!(usb.toggled(0).unwrap().toggled(1).unwrap().active(), [0]);
}

#[test]
fn none_on_is_saved_and_read_back_but_a_missing_key_means_the_first() {
    let none = two().toggled(1).unwrap();
    let text = serde_json::to_string(&none).unwrap();
    assert!(text.contains(r#""active":[]"#), "{text}");
    let read = |text: &str| serde_json::from_str::<Collections>(text).unwrap();
    assert_eq!(read(&text), none, "an empty list stays empty");
    assert_eq!(
        read(r#"{"list": [{}, {}], "active": []}"#).active(),
        Vec::<usize>::new()
    );
    assert_eq!(read(r#"{"list": [{}, {}]}"#).active(), [0], "no key: first");
    assert_eq!(
        read(r#"{"list": [{}, {}], "active": [5]}"#).active(),
        [0],
        "no valid index: first"
    );
}

#[test]
fn deleting_the_only_one_on_turns_the_first_on_but_none_on_stays_none() {
    let c = two();
    assert_eq!(c.deleted(1, &[]).unwrap().active(), [0]);
    let none = c.toggled(1).unwrap();
    assert_eq!(none.deleted(1, &[]).unwrap().active(), Vec::<usize>::new());
}

#[test]
fn clearing_takes_only_what_no_other_collection_holds() {
    let c = two().with_folder(1, PathBuf::from("/Music/House")).unwrap();
    assert_eq!(c.only_in(1, TRACKS.into_iter()), [2], "a's in both: kept");
    assert_eq!(
        c.only_in(0, TRACKS.into_iter()),
        [3, 4],
        "the first: its loose tracks"
    );
}

#[test]
fn filtering_keeps_the_order_and_only_members() {
    let members: HashSet<i64> = [3, 1].into();
    assert_eq!(keep_members(vec![1, 2, 3], Some(&members)), [1, 3]);
    assert_eq!(keep_members(vec![2, 1], None), [2, 1]);
}

#[test]
fn folders_edited_as_one_list_go_to_the_right_collections() {
    let both = two().toggled(0).unwrap();
    let added = both.with_active_folders(&[
        PathBuf::from("/Music"),
        PathBuf::from("/Volumes/USB/Gig"),
        PathBuf::from("/New"),
    ]);
    assert_eq!(
        added.list()[0].folders,
        [PathBuf::from("/Music"), PathBuf::from("/New")],
        "a new folder joins the first active collection"
    );
    let removed = added.with_active_folders(&[PathBuf::from("/New")]);
    assert_eq!(removed.list()[0].folders, [PathBuf::from("/New")]);
    assert_eq!(removed.list()[1].folders, Vec::<PathBuf>::new());
    let off = two().with_active_folders(&[]);
    assert_eq!(
        off.list()[0].folders,
        [PathBuf::from("/Music")],
        "a collection off keeps its folders"
    );
}

#[test]
fn a_moved_folder_takes_its_tracks_to_the_collection_chosen() {
    let usb = two();
    let gig = Path::new("/Volumes/USB/Gig");
    assert_eq!(usb.holding(gig), [1]);
    let moved = usb.moved_folder(gig, 0).unwrap();
    assert_eq!(moved.holding(gig), [0]);
    assert_eq!(
        moved.list()[0].folders,
        [PathBuf::from("/Music"), gig.to_path_buf()]
    );
    assert_eq!(moved.list()[1].folders, Vec::<PathBuf>::new());
    assert_eq!(members_of(&moved), Some(vec![]), "USB holds nothing now");
    let first = moved.toggled(0).unwrap().toggled(1).unwrap();
    let (folders, scope) = first.scope();
    assert!(
        scope.holds("/Volumes/USB/Gig/b.mp3", &folders),
        "the Gig track followed its folder"
    );
}

#[test]
fn a_folder_is_never_moved_into_no_collection() {
    let usb = two();
    let gig = Path::new("/Volumes/USB/Gig");
    assert_eq!(usb.moved_folder(gig, 7), None, "no such collection");
    assert_eq!(usb.moved_folder(Path::new("/Nowhere"), 0), None);
    let both = usb.with_folder(0, gig.to_path_buf()).unwrap();
    let moved = both.moved_folder(gig, 1).unwrap();
    assert_eq!(moved.holding(gig), [1], "out of every other, in once");
    assert_eq!(moved.moved_folder(gig, 1), Some(moved.clone()));
}

#[test]
fn names_are_trimmed_never_empty_and_unique() {
    let c = Collections::default();
    assert_eq!(c.check_name("  ", None), Err(NameError::Empty));
    assert_eq!(c.check_name(" collection ", None), Err(NameError::Taken));
    assert_eq!(c.check_name(" Gig ", None), Ok("Gig".to_owned()));
    assert_eq!(
        c.check_name("COLLECTION", Some(0)),
        Ok("COLLECTION".to_owned()),
        "renaming to itself in other letters"
    );
    assert_eq!(c.created("").unwrap_err(), NameError::Empty);
}

#[test]
fn renaming_and_deleting_touch_only_the_collection_named() {
    let c = two().renamed(1, "Gig").unwrap();
    assert_eq!(c.list()[0].name, FIRST);
    assert_eq!(c.active_names(), ["Gig"]);
    assert_eq!(c.renamed(1, FIRST), Err(NameError::Taken));
    let left = c.deleted(1, &[]).unwrap();
    assert_eq!(left.list().len(), 1);
    assert_eq!(left.active(), [0], "the only one on went: the first is on");
    assert_eq!(left.folders(), [PathBuf::from("/Music")]);
    assert!(
        !left.can_delete(&[]) && left.deleted(0, &[]).is_none(),
        "never the last"
    );
    let synced = ["Mac".to_owned()];
    let bare = left.deleted(0, &synced).expect("a synced one stays");
    assert!(bare.list().is_empty() && bare.active().is_empty());
    let back: Collections = serde_json::from_str(&serde_json::to_string(&bare).unwrap()).unwrap();
    assert_eq!(back, bare, "no collection of this device survives saving");
    assert_eq!(
        serde_json::from_str::<Collections>(r#"{"list": []}"#)
            .unwrap()
            .list()
            .len(),
        1,
        "an empty list from an earlier file is the first collection again"
    );
    let three = c.toggled(0).unwrap().created("Club").unwrap();
    assert_eq!(
        three.deleted(0, &[]).unwrap().active(),
        [0, 1],
        "indices shift down"
    );
}

#[test]
fn saved_collections_load_whole_whatever_they_hold() {
    let read = |text: &str| serde_json::from_str::<Collections>(text).unwrap();
    let empty = read("{}");
    let names: Vec<&str> = empty.list().iter().map(|c| c.name.as_str()).collect();
    assert_eq!((names, empty.active()), (vec![FIRST], [0].as_slice()));
    let c = read(r#"{"list": [{"name": " "}, {"name": "Gig"}, {"name": "gig"}], "active": 9}"#);
    let names: Vec<&str> = c.list().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, [FIRST, "Gig", "gig 2"]);
    assert_eq!(c.active(), [0], "nothing valid on: the first");
    assert_eq!(
        read(r#"{"list": [{}, {}], "active": 1}"#).active(),
        [1],
        "one index, as first saved"
    );
    assert_eq!(
        read(r#"{"list": [{}, {}], "active": [1, 1, 0]}"#).active(),
        [0, 1]
    );
    let saved = two();
    let back = serde_json::to_string(&saved).unwrap();
    assert_eq!(read(&back), saved);
}

#[test]
fn each_collection_keeps_an_identity_of_its_own() {
    let read = |text: &str| serde_json::from_str::<Collections>(text).unwrap();
    let c = read(
        r#"{"list": [{"name": "A"}, {"name": "B", "id": "b-id", "named": 7},
            {"name": "C", "id": "b-id"}, {"name": "D", "id": "  "}]}"#,
    );
    let ids: Vec<&str> = c.list().iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        ids,
        ["", "b-id", "", ""],
        "missing, repeated or blank: none yet"
    );
    assert_eq!(c.list()[1].named, 7);
    assert_eq!(
        read(&serde_json::to_string(&c).unwrap()),
        c,
        "reads the same"
    );
    let c = c.with_identities().expect("given");
    assert_eq!(c.with_identities(), None, "once");
    let ids: Vec<&str> = c.list().iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids[1], "b-id", "kept");
    let unique: std::collections::BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(unique.len(), 4, "each its own");
    assert!(ids.iter().all(|id| !id.trim().is_empty()));
    let back = read(&serde_json::to_string(&c).unwrap());
    assert_eq!(back, c, "saved and read again: the same identities");
    assert_eq!(back.index_of_id(""), None);
    // A new collection gets one; a rename keeps it.
    let made = c.created("E").unwrap();
    let e = made.list().len() - 1;
    let id = made.list()[e].id.clone();
    assert!(!id.is_empty() && made.list()[e].named > 0);
    let renamed = made.renamed(e, "F").unwrap();
    assert_eq!(renamed.list()[e].id, id);
    assert_eq!(renamed.index_of_id(&id), Some(e));
    // Another device's collection added here keeps its identity; a name
    // taken here gets a number; the newest name wins later.
    let adopted = c
        .adopted("mac-id", "a", 5, PathBuf::from("/d/a"))
        .expect("added");
    let i = adopted.index_of_id("mac-id").unwrap();
    assert_eq!(adopted.list()[i].name, "a 2");
    assert_eq!(adopted.list()[i].folders, [PathBuf::from("/d/a")]);
    assert!(adopted.adopted("mac-id", "x", 9, PathBuf::new()).is_none());
    let followed = adopted
        .with_names_followed(&[("mac-id".to_owned(), "Techno".to_owned(), 6)])
        .unwrap();
    assert_eq!(followed.list()[i].name, "Techno");
    assert!(
        followed
            .with_names_followed(&[("mac-id".to_owned(), "Old".to_owned(), 6)])
            .is_none(),
        "not newer"
    );
    let marks = [("mac-id".to_owned(), vec!["PAD".to_owned()])].into();
    let shared = followed.with_shares_marked(&marks).unwrap();
    assert_eq!(shared.list()[i].shared_with, ["PAD"]);
    assert!(shared.with_shares_marked(&marks).is_none(), "once");
    let none = std::collections::BTreeMap::new();
    let unmarked = shared.with_shares_marked(&none).unwrap();
    assert_eq!(
        unmarked.list()[i].shared_with,
        [] as [std::string::String; 0]
    );
    // Merged with a namesake of another device: its identity is the other's.
    let merged = followed.with_id_changed("mac-id", "pad-id").unwrap();
    assert_eq!(merged.index_of_id("pad-id"), Some(i));
    assert_eq!(merged.list()[i].folders, [PathBuf::from("/d/a")]);
    assert!(merged.with_id_changed("mac-id", "x").is_none(), "not here");
    assert!(merged.with_id_changed("pad-id", "pad-id").is_none());
    let text = serde_json::to_string(&shared).expect("written");
    assert!(!text.contains("PAD"), "the mark is never written");
}

#[test]
fn scopes_answer_by_name_for_collections_on_or_off() {
    use fades_library::smart::CollectionMembers;
    let c = two();
    let scopes = c.scopes();
    let row = |path: &str| fades_library::TrackRow {
        path: path.into(),
        ..fades_library::TrackRow::default()
    };
    assert_eq!(scopes.names(), ["Collection", "USB"]);
    // The first collection is off here, and still answers.
    assert_eq!(scopes.holds("collection", &row("/Music/a.mp3")), Some(true));
    assert_eq!(
        scopes.holds("Collection", &row("/Volumes/USB/Gig/b.mp3")),
        Some(false)
    );
    assert_eq!(
        scopes.holds(" usb ", &row("/Volumes/USB/Gig/b.mp3")),
        Some(true)
    );
    assert_eq!(
        scopes.holds("USB", &row("/Volumes/USB/Gig2/d.mp3")),
        Some(false)
    );
    assert_eq!(
        scopes.holds("Collection", &row("/Downloads/c.mp3")),
        Some(true),
        "a track in no folder is in the first collection"
    );
    assert_eq!(scopes.holds("Gone", &row("/Music/a.mp3")), None);
}

#[test]
fn a_collection_another_device_sent_answers_too() {
    use fades_library::smart::CollectionMembers;
    let synced = [
        ("Gig".to_owned(), [7].into()),
        ("usb".to_owned(), [8].into()),
    ]
    .into();
    let scopes = two().scopes().with_synced(&synced);
    let row = |id: i64, path: &str| fades_library::TrackRow {
        id,
        path: path.into(),
        ..fades_library::TrackRow::default()
    };
    assert_eq!(scopes.names(), ["Collection", "USB", "Gig"]);
    assert_eq!(scopes.holds("gig", &row(7, "/x/a.mp3")), Some(true));
    assert_eq!(scopes.holds("Gig", &row(9, "/x/a.mp3")), Some(false));
    // Here or there: either holds it.
    assert_eq!(scopes.holds("USB", &row(8, "/Music/a.mp3")), Some(true));
    assert_eq!(
        scopes.holds("USB", &row(9, "/Volumes/USB/Gig/b.mp3")),
        Some(true)
    );
    assert_eq!(scopes.holds("USB", &row(9, "/Music/a.mp3")), Some(false));
}

#[test]
fn a_merge_with_a_collection_already_here_joins_their_folders() {
    let c = Collections::from_folders(vec![PathBuf::from("/Music")])
        .adopted("x", "Other", 1, PathBuf::from("/d/Other"))
        .unwrap()
        .adopted("pad", "House 2", 5, PathBuf::from("/d/House"))
        .unwrap()
        .with_identities()
        .unwrap();
    let own = c.list()[0].id.clone();
    let one = c.with_id_changed(&own, "pad").unwrap();
    let names: Vec<&str> = one.list().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Collection", "Other"], "in the first one's place");
    assert_eq!(one.list()[0].id, "pad");
    let folders = ["/Music", "/d/House"].map(PathBuf::from);
    assert_eq!(one.list()[0].folders, folders, "no folder is lost");
    assert!((0..2).all(|i| one.is_active(i)));
    // The other way round it stays first too.
    let back = c.with_id_changed("pad", &own).unwrap();
    assert_eq!(back.list()[0].id, own);
    assert_eq!(back.list()[0].folders.len(), 2);
    assert_eq!(back.list().len(), 2);
}

#[test]
fn the_default_collection_shows_once_it_holds_something() {
    let fresh = Collections::from_folders(Vec::new());
    assert!(fresh.hidden_row(0, false), "a fresh install: nothing in it");
    assert!(!fresh.hidden_row(0, true), "a loose track");
    let with = Collections::from_folders(vec![PathBuf::from("/m")]);
    assert!(!with.hidden_row(0, false), "a folder was picked");
    let named = fresh.renamed(0, "Tracks").unwrap();
    assert!(!named.hidden_row(0, false), "the person named it");
    assert!(!fresh.created("B").unwrap().hidden_row(1, false));
}

#[test]
fn what_is_in_a_left_folder_is_in_no_collection() {
    let c = Collections::from_folders(vec![PathBuf::from("/m/House")]);
    let left = c.with_left_folders([PathBuf::from("/m/Left House")].iter());
    let left = left.expect("kept");
    let text = serde_json::to_string(&left).unwrap();
    let left: Collections = serde_json::from_str(&text).unwrap();
    let (folders, scope) = left.scope_for(&[0]);
    let holds = |path: &str| scope.holds_unclaimed(path, &folders, false);
    assert!(holds("/m/House/a.mp3") && holds("/elsewhere/b.mp3"));
    assert!(!holds("/m/Left House/c.mp3"));
    assert!(
        !scope.holds_unclaimed("/elsewhere/b.mp3", &folders, true),
        "arrived"
    );
}
