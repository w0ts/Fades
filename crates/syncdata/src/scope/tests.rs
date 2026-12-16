use super::*;

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn list(key: &str, kind: ListKind, parent: Option<&str>, tracks: &[&str]) -> CatalogList {
    CatalogList {
        key: key.to_owned(),
        id: 0,
        name: key.to_owned(),
        kind,
        parent: parent.map(str::to_owned),
        query: None,
        tracks: set(tracks),
        collections: Vec::new(),
    }
}

/// F (folder) holds p1 and sub-folder G holding p2; p3 at the top; s1 a
/// smart list naming the collection "Gig"; collections Gig and Home.
fn catalog() -> Catalog {
    let mut smart = list("s1", ListKind::Smart, None, &["u5"]);
    smart.collections = vec!["gig".to_owned()];
    let lists = [
        list("F", ListKind::Folder, None, &[]),
        list("p1", ListKind::Playlist, Some("F"), &["u1", "u2"]),
        list("G", ListKind::Folder, Some("F"), &[]),
        list("p2", ListKind::Playlist, Some("G"), &["u2", "u3"]),
        list("p3", ListKind::Playlist, None, &["u4"]),
        smart,
    ];
    Catalog {
        lists: lists.into_iter().map(|l| (l.key.clone(), l)).collect(),
        collections: [
            ("Gig".to_owned(), set(&["u5", "u6"])),
            ("Home".to_owned(), set(&["u1", "u7"])),
        ]
        .into(),
        tracks: set(&["u1", "u2", "u3", "u4", "u5", "u6", "u7"]),
        collection_info: Vec::new(),
    }
}

fn parts(collections: &[&str], playlists: &[&str]) -> Scope {
    Scope::Parts(Parts {
        collections: set(collections),
        playlists: set(playlists),
        ..Parts::default()
    })
}

#[test]
fn the_whole_library_is_everything() {
    let cat = catalog();
    let r = cat.resolve(&Scope::Whole);
    assert_eq!(r.lists.len(), 6);
    assert_eq!(r.tracks, cat.tracks);
    assert_eq!(r.collections.len(), 2);
}

#[test]
fn a_playlist_brings_its_tracks_and_the_folders_above_it() {
    let r = catalog().resolve(&parts(&[], &["p2"]));
    assert_eq!(r.lists, set(&["F", "G", "p2"]));
    assert_eq!(r.tracks, set(&["u2", "u3"]));
    assert!(r.collections.is_empty() && r.missing.is_empty());
}

#[test]
fn a_folder_brings_everything_under_it() {
    let r = catalog().resolve(&parts(&[], &["F"]));
    assert_eq!(r.lists, set(&["F", "G", "p1", "p2"]));
    assert_eq!(r.tracks, set(&["u1", "u2", "u3"]));
}

#[test]
fn a_track_in_two_picked_playlists_counts_once() {
    let r = catalog().resolve(&parts(&[], &["p1", "p2"]));
    assert_eq!(r.tracks, set(&["u1", "u2", "u3"]));
}

#[test]
fn a_smart_list_brings_its_matches_and_the_collections_its_rules_name() {
    let r = catalog().resolve(&parts(&[], &["s1"]));
    assert_eq!(r.lists, set(&["s1"]));
    assert_eq!(
        r.tracks,
        set(&["u5"]),
        "the matches, not the whole collection"
    );
    assert_eq!(
        r.collections,
        [("Gig".to_owned(), set(&["u5", "u6"]))].into(),
        "the definition travels, found by name in any case"
    );
}

#[test]
fn a_collection_brings_its_members() {
    let r = catalog().resolve(&parts(&["home"], &[]));
    assert!(r.lists.is_empty());
    assert_eq!(r.tracks, set(&["u1", "u7"]));
    assert_eq!(r.collections.keys().collect::<Vec<_>>(), ["Home"]);
}

#[test]
fn picks_no_longer_there_are_listed_and_bring_nothing() {
    let r = catalog().resolve(&parts(&["Gone"], &["p9"]));
    assert!(r.lists.is_empty() && r.tracks.is_empty());
    assert_eq!(r.missing, set(&["Gone", "p9"]));
}

#[test]
fn a_smaller_scope_leaves_out_what_only_the_larger_had() {
    let cat = catalog();
    let before = cat.resolve(&parts(&[], &["p1", "p2"]));
    let after = cat.resolve(&parts(&[], &["p2"]));
    let gone = left(&before, &after);
    assert_eq!(gone.lists, set(&["p1"]));
    assert_eq!(gone.tracks, set(&["u1"]), "u2 is still in p2");
    assert!(
        left(&after, &before).is_empty(),
        "growing leaves nothing out"
    );
    let all = left(&cat.resolve(&Scope::Whole), &after);
    assert_eq!(all.lists, set(&["p1", "p3", "s1"]));
}

#[test]
fn a_saved_scope_reads_back_and_anything_unknown_is_narrow_and_flagged() {
    let p = parts(&["Gig"], &["p1"]);
    let text = serde_json::to_string(&p).expect("json");
    assert_eq!(serde_json::from_str::<Scope>(&text).expect("read"), p);
    let whole = serde_json::to_string(&Scope::Whole).expect("json");
    assert_eq!(
        serde_json::from_str::<Scope>(&whole).expect("read"),
        Scope::Whole
    );
    assert_eq!(
        serde_json::from_str::<Scope>("\"whole\"").expect("read"),
        Scope::Whole
    );
    for odd in [
        r#"{"kind":"later"}"#,
        "5",
        "null",
        r#"{"collections":["Gig"]}"#,
    ] {
        let s: Scope = serde_json::from_str(odd).expect("tolerant");
        assert!(!s.is_whole(), "{odd}");
        assert!(s.unreadable(), "{odd}");
    }
    let partly: Scope =
        serde_json::from_str(r#"{"kind":"parts","collections":"Gig","playlists":["p1",7,""]}"#)
            .expect("tolerant");
    let Scope::Parts(p) = partly else {
        panic!("parts");
    };
    assert!(p.unreadable);
    assert!(p.collections.is_empty());
    assert_eq!(p.playlists, set(&["p1"]));
}

#[test]
fn a_folder_loop_in_the_catalog_does_not_hang() {
    let mut cat = catalog();
    if let Some(f) = cat.lists.get_mut("F") {
        f.parent = Some("G".to_owned());
    }
    let r = cat.resolve(&parts(&[], &["p2"]));
    assert!(r.lists.contains("p2") && r.lists.contains("G"));
}
