use super::*;
use crate::scope_file::{SummaryCollection, SummaryList};

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn a_tick_on_either_side_is_the_pairs_and_both_converge() {
    let mac = Pair::default().with_item("c:gig", true, 100, "MAC");
    let pad = Pair::default()
        .with_item("l:warmup", true, 90, "PAD")
        .with_kind(MAPPINGS, true, 95, "PAD");
    let one = mac.merged(&pad);
    let other = pad.merged(&mac);
    assert_eq!(one, other, "commutative");
    assert_eq!(one.merged(&one), one, "idempotent");
    assert_eq!(one.merged(&mac), one, "nothing new twice");
    let parts = one.parts(&BTreeSet::new());
    assert_eq!(parts.collection_ids, set(&["gig"]));
    assert_eq!(parts.playlists, set(&["warmup"]));
    assert!(one.kinds().mappings && !one.kinds().prefs);
}

#[test]
fn the_later_tick_wins_even_against_a_clock_ahead() {
    // The Mac's clock runs ahead: its tick is at 5000.
    let mac = Pair::default().with_item("c:gig", true, 5000, "MAC");
    // The iPad saw it, then unticks at its own (earlier) time.
    let pad = mac.with_item("c:gig", false, 1000, "PAD");
    assert!(pad.items["c:gig"].at > mac.items["c:gig"].at);
    assert!(!mac.merged(&pad).on("c:gig"), "the untick came after");
    // Two ticks at the same moment: settled the same way on both sides.
    let a = Pair::default().with_item("x", true, 7, "A");
    let b = Pair::default().with_item("x", false, 7, "B");
    assert_eq!(a.merged(&b), b.merged(&a));
}

#[test]
fn an_empty_pair_shares_nothing_and_a_held_item_is_left_out() {
    let empty = Pair::default();
    assert!(empty.is_empty());
    assert_eq!(empty.parts(&BTreeSet::new()), Parts::default());
    assert_eq!(empty.kinds(), Switches::NONE);
    let p = empty
        .with_item("c:a", true, 1, "A")
        .with_item("c:b", true, 2, "A")
        .with_item("c:c", false, 3, "A");
    assert!(!p.is_empty());
    let parts = p.parts(&set(&["c:b"]));
    assert_eq!(parts.collection_ids, set(&["a"]));
}

#[test]
fn a_pair_round_trips_and_what_cannot_be_read_is_not_ticked() {
    let p = Pair::default()
        .with_item("c:gig", true, 3, "A")
        .with_kind(PREFS, true, 4, "A")
        .answered(
            &Conflict {
                item: "l:k".to_owned(),
                kind: ConflictKind::List,
                name: "Ingrid".to_owned(),
                here: "k".to_owned(),
                there: "a".to_owned(),
            },
            Answer::Merge,
            5,
            "B",
        );
    let text = serde_json::to_string(&p).expect("written");
    assert_eq!(serde_json::from_str::<Pair>(&text).expect("read"), p);
    let odd = r#"{"items":{"c:a":{"on":true,"at":"0000000000000001-00000000-A"},
        "c:b":{"on":"yes","at":"x"},"c:c":7},"kinds":{"kits":{"on":true}},
        "answers":{"l:k":{"answer":"later","at":"0000000000000001-00000000-A"}}}"#;
    let read: Pair = serde_json::from_str(odd).expect("read");
    assert_eq!(read.ticked().collect::<Vec<_>>(), ["c:a"]);
    assert_eq!(read.kinds(), Switches::NONE);
    assert!(read.answers.is_empty());
}

#[test]
fn a_summary_carries_its_pairs_and_an_earlier_one_reads() {
    let s = Summary {
        pairs: [(
            "PAD".to_owned(),
            Pair::default().with_item("c:x", true, 1, "M"),
        )]
        .into(),
        off: true,
        paused: set(&["PHONE"]),
        waiting: [(
            "PAD".to_owned(),
            crate::scope_file::Short { need: 9, free: 2 },
        )]
        .into(),
        ..Summary::default()
    };
    let text = serde_json::to_string(&s).expect("written");
    assert_eq!(serde_json::from_str::<Summary>(&text).expect("read"), s);
    let earlier: Summary = serde_json::from_str(r#"{"format":1,"tracks":3}"#).expect("read");
    assert!(earlier.pairs.is_empty() && !earlier.off);
    let damaged: Summary =
        serde_json::from_str(r#"{"format":1,"pairs":{"PAD":5,"PHONE":{"items":3}}}"#)
            .expect("read");
    assert_eq!(damaged.pairs.len(), 1);
    assert!(damaged.pairs["PHONE"].is_empty());
}

fn collection(id: &str, name: &str) -> SummaryCollection {
    SummaryCollection {
        id: id.to_owned(),
        name: name.to_owned(),
        ..SummaryCollection::default()
    }
}

fn list(key: &str, name: &str, kind: ListKind, parent: Option<&str>) -> SummaryList {
    SummaryList {
        key: key.to_owned(),
        name: name.to_owned(),
        kind: Some(kind),
        parent: parent.map(str::to_owned),
        ..SummaryList::default()
    }
}

#[test]
fn same_name_other_id_is_a_conflict_seen_the_same_from_both_sides() {
    let mac = Summary {
        collections: vec![collection("c-mac", "Ingrid")],
        lists: vec![list("k-mac", "Warmup", ListKind::Playlist, None)],
        ..Summary::default()
    };
    let pad = Summary {
        collections: vec![collection("c-pad", " ingrid ")],
        lists: vec![list("k-pad", "warmup", ListKind::Playlist, None)],
        ..Summary::default()
    };
    let pair = Pair::default()
        .with_item("c:c-mac", true, 1, "MAC")
        .with_item("l:k-mac", true, 2, "MAC");
    let on_mac = conflicts(&pair, &mac, &pad);
    let on_pad = conflicts(&pair, &pad, &mac);
    assert_eq!(on_mac.len(), 2);
    assert_eq!(on_pad.len(), 2);
    let c = &on_mac[0];
    assert_eq!((c.here.as_str(), c.there.as_str()), ("c-mac", "c-pad"));
    assert_eq!(c.survivor(), on_pad[0].survivor(), "the same either side");
    assert_eq!((c.survivor(), c.goes()), ("c-mac", "c-pad"));
    assert_eq!(
        held(&on_mac),
        set(&["c:c-mac", "c:c-pad", "l:k-mac", "l:k-pad"]),
        "both of each"
    );
    // Answered on the iPad: no conflict any more, on either side.
    let renamed = pair.answered(&on_pad[0], Answer::Rename, 3, "PAD");
    assert_eq!(conflicts(&renamed, &pad, &mac).len(), 1);
    assert_eq!(conflicts(&mac_copy(&renamed), &mac, &pad).len(), 1);
    assert_eq!(renamed.merges(), Vec::new());
}

fn mac_copy(p: &Pair) -> Pair {
    Pair::default().merged(p)
}

#[test]
fn a_merge_shares_the_one_that_stays_and_says_what_goes() {
    let c = Conflict {
        item: "l:k-pad".to_owned(),
        kind: ConflictKind::List,
        name: "Warmup".to_owned(),
        here: "k-pad".to_owned(),
        there: "k-mac".to_owned(),
    };
    let pair = Pair::default().with_item("l:k-pad", true, 1, "PAD");
    let merged = pair.answered(&c, Answer::Merge, 2, "MAC");
    assert!(merged.on("l:k-mac") && !merged.on("l:k-pad"));
    assert!(merged.answers.contains_key("l:k-pad") && merged.answers.contains_key("l:k-mac"));
    assert_eq!(
        merged.merges(),
        [(ConflictKind::List, "k-pad".to_owned(), "k-mac".to_owned())]
    );
    let text = serde_json::to_string(&merged).expect("written");
    assert_eq!(serde_json::from_str::<Pair>(&text).expect("read"), merged);
}

#[test]
fn same_name_in_another_folder_or_family_is_no_conflict() {
    let mac = Summary {
        lists: vec![
            list("f1", "Gigs", ListKind::Folder, None),
            list("k-mac", "Ingrid", ListKind::Playlist, Some("f1")),
            list("k-folder", "Sets", ListKind::Folder, None),
        ],
        ..Summary::default()
    };
    let pad = Summary {
        lists: vec![
            list("k-pad", "Ingrid", ListKind::Playlist, None),
            list("k-sets", "Sets", ListKind::Playlist, None),
        ],
        ..Summary::default()
    };
    let pair = Pair::default()
        .with_item("l:k-mac", true, 1, "MAC")
        .with_item("l:k-folder", true, 1, "MAC");
    assert_eq!(conflicts(&pair, &mac, &pad), Vec::new());
    // Both have it already: the same list, no conflict.
    let both = Summary {
        lists: vec![list("k-mac", "Ingrid", ListKind::Playlist, None)],
        ..Summary::default()
    };
    let only = Pair::default().with_item("l:k-mac", true, 1, "MAC");
    let mac_flat = Summary {
        lists: vec![list("k-mac", "Ingrid", ListKind::Playlist, None)],
        ..Summary::default()
    };
    assert_eq!(conflicts(&only, &mac_flat, &both), Vec::new());
}

/// A playlist that collection `by` brings along.
fn brought(key: &str, name: &str, by: &str) -> SummaryList {
    SummaryList {
        brought_by: vec![by.to_owned()],
        ..list(key, name, ListKind::Playlist, None)
    }
}

#[test]
fn a_ticked_collection_brings_its_playlists_but_those_unticked() {
    let mac = Summary {
        lists: vec![brought("a", "A", "c1"), brought("b", "B", "c1")],
        ..Summary::default()
    };
    let none = Pair::default();
    assert!(none.along(&mac).is_empty(), "nothing is ticked");
    let pair = none.with_item("c:c1", true, 1, "MAC");
    assert_eq!(pair.along(&mac), set(&["a", "b"]));
    assert!(pair.parts(&BTreeSet::new()).without.is_empty());
    let less = pair.with_item("l:b", false, 2, "PAD");
    assert_eq!(less.along(&mac), set(&["a"]));
    assert_eq!(less.parts(&BTreeSet::new()).without, set(&["b"]));
    assert_eq!(less.parts(&set(&["l:a"])).without, set(&["a", "b"]), "held");
    let own = pair.with_item("l:a", true, 2, "MAC");
    assert_eq!(own.along(&mac), set(&["b"]), "a is ticked itself");
}

#[test]
fn two_playlists_of_one_name_that_come_along_are_asked_about_once() {
    let mac = Summary {
        lists: vec![brought("k-mac", "Warmup", "c1")],
        ..Summary::default()
    };
    let pad = Summary {
        lists: vec![brought("k-pad", "warmup", "c1")],
        ..Summary::default()
    };
    let pair = Pair::default().with_item("c:c1", true, 1, "MAC");
    let asked = conflicts(&pair, &mac, &pad);
    assert_eq!(asked.len(), 1);
    assert_eq!(held(&asked), set(&["l:k-mac", "l:k-pad"]));
    let renamed = pair.answered(&asked[0], Answer::Rename, 2, "MAC");
    assert_eq!(conflicts(&renamed, &mac, &pad), Vec::new());
    assert_eq!(conflicts(&renamed, &pad, &mac), Vec::new());
    let merged = pair.answered(&asked[0], Answer::Merge, 2, "MAC");
    assert_eq!(conflicts(&merged, &mac, &pad), Vec::new());
    assert_eq!(merged.merges().len(), 1);
    assert!(!merged.on("l:k-mac"), "it goes on coming along");
    assert_eq!(merged.along(&mac), set(&["k-mac"]));
}
