//! What becomes of the file of a track that left a shared collection on
//! another device: it stays while something here points to it, and goes to
//! the trash else. On a disk and with a trash of the test's own.

use fades_library::NodeKind;
use fades_syncdata::given::Given;
use fades_syncdata::scope_file::{self, Published};
use fades_syncdata::{
    Catalog, CatalogList, CollectionInfo, Local, Parts, Scope, ScopeSource as _, Switches,
};

use super::*;
use crate::trash::{Item, Memory, Reason};

const LATER: u64 = 1_000;

impl Disk {
    /// A disk looked at once, as sharing starts.
    fn shared() -> Self {
        let mut d = Self::new();
        d.run(&d.job(Left::new()));
        d
    }

    /// A round after u1 left on the other device.
    fn left(&mut self) -> Done {
        self.run(&self.job(said("u1", true, LATER)))
    }

    fn row(&self, uid: &str) -> Option<i64> {
        self.lib.track_by_uid(uid).expect("query")
    }

    fn playlist(&mut self, name: &str, uid: &str) -> i64 {
        let row = self.row(uid).expect("row");
        let list = self
            .lib
            .create_node(None, NodeKind::Playlist, name, None)
            .expect("list");
        self.lib.add_to_playlist(list, &[row]).expect("added");
        list
    }

    fn in_trash(&self) -> Vec<Item> {
        self.trash().list().items
    }

    /// The disk once u1 is kept for a playlist, and that playlist.
    fn kept() -> (Self, i64) {
        let mut d = Self::shared();
        let list = d.playlist("Friday", "u1");
        assert!(d.left().again, "its playlists are looked at again");
        assert_eq!(d.left().moved, 1);
        assert!(d.at("Kept from Ingrid/Set/u1.mp3").is_file());
        (d, list)
    }

    fn repoint(&mut self, uid: &str, to: &Path) {
        let from = self.path_of(uid);
        std::fs::create_dir_all(to.parent().expect("folder")).expect("folder");
        std::fs::rename(from, to).expect("moved");
        let row = self.row(uid).expect("row");
        let to = to.to_string_lossy().into_owned();
        self.lib.repoint(&[(row, to)]).expect("row");
    }

    fn with_collection(&mut self, id: &str, folder: &str) {
        let folder = self.at(folder);
        self.collections = self
            .collections
            .adopted(id, id, 2, folder)
            .expect("a free name");
    }
}

#[test]
fn what_nothing_points_to_goes_to_the_trash_and_is_no_deletion_of_this_person() {
    let mut d = Disk::shared();
    d.written_down();
    let done = d.left();
    assert_eq!((done.trashed, done.moved, done.again), (1, 0, false));
    assert_eq!(done.holds["c"].tracks, 1);
    assert!(!d.at("Ingrid/Set/u1.mp3").exists());
    assert_eq!(d.row("u1"), None);
    assert!(d.at("Ingrid/Set/u2.mp3").is_file() && d.row("u2").is_some());
    let items = d.in_trash();
    assert_eq!(items.len(), 1);
    let device = "iPad".to_owned();
    assert_eq!(items[0].reason, Reason::Sharing { device });
    // Nothing of it is written down, and it is done once.
    d.written_down();
    let regs = fades_syncdata::db::load(
        d.lib.sync_connection(),
        fades_syncdata::record::Kind::Track,
        "u1",
    );
    assert!(fades_syncdata::record::visible(&regs.expect("registers")));
    let again = d.left();
    assert_eq!((again.trashed, again.moved), (0, 0));
    assert_eq!(again.left["c"]["u1"].at.device, PAD, "not said here");
    assert_eq!(
        again.aside,
        ["u1".to_owned()].into(),
        "nor fetched again from a device that does not know yet"
    );
}

#[test]
fn a_file_in_a_playlist_stays_beside_the_folder_with_its_stems() {
    let mut d = Disk::shared();
    d.playlist("Friday", "u1");
    std::fs::write(d.at("Ingrid/Set/u1.fstem"), "stems").expect("stems");
    // The other device's edits of the playlists come first.
    let first = d.left();
    assert_eq!((first.again, first.moved, first.trashed), (true, 0, 0));
    assert!(d.at("Ingrid/Set/u1.mp3").is_file());
    let done = d.left();
    assert_eq!((done.again, done.moved, done.trashed), (false, 1, 0));
    assert_eq!(done.holds["c"].tracks, 1);
    let kept = d.at("Kept from Ingrid/Set/u1.mp3");
    assert_eq!(d.path_of("u1"), kept.to_string_lossy());
    assert!(d.at("Kept from Ingrid/Set/u1.fstem").is_file());
    let (folders, scope) = d.collections.scope_for(&[0]);
    assert!(!scope.holds_unclaimed(&kept.to_string_lossy(), &folders, false));
    for _ in 0..3 {
        let later = d.left();
        assert_eq!((later.moved, later.trashed, later.again), (0, 0, false));
    }
    assert!(kept.is_file());
    // Put back there: it comes back from that folder.
    let back = d.run(&d.job(said("u1", false, 9_000)));
    assert_eq!((back.moved, back.holds["c"].tracks), (1, 2));
    assert!(!back.keeps && d.at("Ingrid/Set/u1.mp3").is_file());
}

/// The other device took the track off a shared playlist too, and those
/// edits came in between the two looks: nothing is kept by accident.
#[test]
fn a_shared_playlist_the_track_left_too_keeps_nothing() {
    let mut d = Disk::shared();
    let list = d.playlist("Friday", "u1");
    assert!(d.left().again);
    d.lib.remove_from_playlist(list, 0).expect("their edit");
    let done = d.left();
    assert_eq!((done.trashed, done.moved), (1, 0));
    assert!(!d.at("Kept from Ingrid").exists());
}

#[test]
fn a_set_of_samples_keeps_its_file() {
    let mut d = Disk::shared();
    let row = d.row("u1").expect("row");
    let conn = d.lib.sync_connection();
    conn.execute(
        "INSERT INTO sample_sets (position, title) VALUES (0, 'Drums')",
        [],
    )
    .expect("set");
    conn.execute(
        "INSERT INTO sample_cells (set_id, slot, idx, track_id, key) \
         VALUES (last_insert_rowid(), 0, 0, ?1, '')",
        [row],
    )
    .expect("cell");
    assert_eq!(d.left().moved, 1, "at once: no other device edits it");
    assert!(d.at("Kept from Ingrid/Set/u1.mp3").is_file());
}

#[test]
fn another_collection_keeps_the_file_in_it() {
    // One that holds the folder beside too: the file moves there.
    let mut d = Disk::shared();
    d.with_collection("all", "");
    let done = d.left();
    assert_eq!((done.moved, done.trashed), (1, 0));
    let kept = d.at("Kept from Ingrid/Set/u1.mp3");
    let places = Places::new(&d.collections);
    assert!(
        places
            .holding(&kept, &BTreeSet::new(), false)
            .contains("all")
    );
    assert_eq!(d.left().trashed, 0);
    // One in the collection's own folder: moving would take it out of it.
    let mut d = Disk::shared();
    d.with_collection("set", "Ingrid/Set");
    for _ in 0..3 {
        let done = d.left();
        assert_eq!((done.moved, done.trashed), (0, 0));
        assert_eq!(done.holds["c"].tracks, 1, "out of the shared one");
        assert_eq!(done.out["c"], ["u1".to_owned()].into());
        assert!(done.left["c"]["u1"].on, "and not said to be back");
    }
    assert!(d.at("Ingrid/Set/u1.mp3").is_file());
    let work = crate::sync_host::scope::ScopeWork::new(Takes::new(), &d.collections);
    let work = work.leaving(d.job(said("u1", true, LATER)), &std::sync::Arc::default());
    let (catalog, _) = work.catalog(&mut d.lib).expect("catalog");
    assert!(!catalog.collections["Ingrid"].contains("u1"));
    assert!(catalog.collections["set"].contains("u1"));
    // That collection goes: nothing points to it any more.
    let index = d.collections.index_of_id("set").expect("there");
    d.collections = d.collections.deleted(index, &[]).expect("deleted");
    assert_eq!(d.left().trashed, 1);
}

/// One that stayed in the folder of a collection is an ordinary track of it
/// again once that collection is not shared.
#[test]
fn unsharing_the_collection_forgets_what_stayed_in_it() {
    let mut d = Disk::shared();
    d.with_collection("set", "Ingrid/Set");
    assert!(d.left().keeps);
    let alone = Job {
        shared: BTreeMap::new(),
        ticked: BTreeSet::new(),
        ..d.job(Left::new())
    };
    assert!(!d.run(&alone).keeps);
    // Neither collection listed any more: their files stay, all of them.
    d.collections = Collections::default();
    assert_eq!(d.run(&alone).trashed, 0);
    assert!(d.at("Ingrid/Set/u1.mp3").is_file() && d.row("u1").is_some());
}

/// A round where "all" is shared beside "c", and what is said of each.
fn both(d: &Disk, c: Left, all: Left) -> Job {
    let job = d.job(c);
    let shared = [job.shared, [("all".to_owned(), vec![all])].into()];
    Job {
        shared: shared.into_iter().flatten().collect(),
        ticked: ["c".to_owned(), "all".to_owned()].into(),
        ..job
    }
}

/// Both hold it in a folder of a third one: it stays there, out of both.
#[test]
fn a_track_that_left_two_collections_in_place_is_out_of_both() {
    let mut d = Disk::new();
    d.with_collection("all", "");
    d.with_collection("set", "Ingrid/Set");
    d.run(&both(&d, Left::new(), Left::new()));
    let (c, all) = (said("u1", true, 0), said("u1", true, 0));
    for _ in 0..3 {
        let done = d.run(&both(&d, c.clone(), all.clone()));
        assert_eq!((done.trashed, done.moved), (0, 0));
        assert_eq!((done.holds["c"].tracks, done.holds["all"].tracks), (1, 1));
        assert!(done.left["c"]["u1"].on && done.left["all"]["u1"].on);
    }
    // Put back in one of them there: in that one again, here too.
    let back = said("u1", false, 9_000);
    let done = d.run(&both(&d, back, all));
    assert_eq!((done.holds["c"].tracks, done.holds["all"].tracks), (2, 1));
    assert!(done.keeps && d.at("Ingrid/Set/u1.mp3").is_file());
}

#[test]
fn a_track_gone_from_two_shared_collections_is_kept_by_neither() {
    let mut d = Disk::new();
    d.with_collection("all", "");
    let job = both;
    d.run(&job(&d, Left::new(), Left::new()));
    let gone = || said("u1", true, LATER);
    let done = d.run(&job(&d, gone(), gone()));
    assert_eq!((done.trashed, done.moved), (1, 0));
    let again = d.run(&job(&d, gone(), gone()));
    assert_eq!((again.trashed, again.moved), (0, 0));
}

/// A device that still brings the track through something else would send it
/// again at once.
#[test]
fn what_another_device_still_brings_stays() {
    let mut d = Disk::shared();
    let uids = || ["u1".to_owned()].into();
    let list = CatalogList {
        key: "p".to_owned(),
        tracks: uids(),
        ..CatalogList::default()
    };
    let given = Given {
        scope: Scope::Parts(Parts {
            playlists: ["p".to_owned()].into(),
            ..Parts::default()
        }),
        kinds: Switches::NONE,
    };
    let published = Published {
        catalog: Catalog {
            lists: [("p".to_owned(), list)].into(),
            tracks: uids(),
            ..Catalog::default()
        },
        gives: Some([(fades_syncdata::shard::device_dir("MAC"), given)].into()),
        ..Published::default()
    };
    scope_file::write(&d.dir.path().join("records"), PAD, &published).expect("written");
    let job = Job {
        takes: [(PAD.to_owned(), Local::default())].into(),
        ..d.job(said("u1", true, LATER))
    };
    assert!(d.run(&job).again);
    let done = d.run(&job);
    assert_eq!((done.moved, done.trashed), (1, 0));
    assert_eq!(d.run(&job).trashed, 0);
}

impl Disk {
    /// u1 and u2 came from the other device.
    fn added_there() -> Self {
        let mut d = Self::shared();
        d.written_down();
        fades_syncdata::db::set_meta(d.lib.sync_connection(), "device", "MAC").expect("device");
        d.author(PAD);
        d
    }

    fn author(&mut self, device: &str) {
        self.lib
            .sync_connection()
            .execute("UPDATE sync_state SET author = ?1", [device])
            .expect("author");
    }

    /// The other device merged a file of track `other` into `uid`: the file
    /// here took that identity, which this device wrote down itself.
    fn merged(&mut self, uid: &str, other: &str) {
        let row = self.row(uid).expect("row");
        let conn = self.lib.sync_connection();
        conn.execute(
            "INSERT INTO uid_aliases (old_uid, track_id) VALUES (?1, ?2)",
            (other, row),
        )
        .expect("merged");
        conn.execute("UPDATE sync_state SET author = 'MAC' WHERE key = ?1", [uid])
            .expect("written here");
        let gone = format!(r#"{{"alive":false,"moved_to":"{uid}"}}"#);
        let said = conn.execute(
            "UPDATE sync_state SET value = ?1 WHERE key = ?2 AND grp = '@'",
            [&gone, other],
        );
        assert_eq!(said.expect("said there"), 1);
    }

    /// The other device has the tracks `shared` in the shared collection,
    /// and `unshared` in one of its own.
    fn publish(&self, shared: &[&str], unshared: &[&str]) {
        let set = |uids: &[&str]| uids.iter().map(|u| (*u).to_owned()).collect();
        let info = |id: &str, name: &str| CollectionInfo {
            id: id.to_owned(),
            name: name.to_owned(),
            ..CollectionInfo::default()
        };
        let given = Given {
            scope: Scope::Parts(Parts {
                collection_ids: set(&["c"]),
                ..Parts::default()
            }),
            kinds: Switches::NONE,
        };
        let published = Published {
            catalog: Catalog {
                collections: [
                    ("Ingrid".to_owned(), set(shared)),
                    ("All".to_owned(), set(unshared)),
                ]
                .into(),
                collection_info: vec![info("c", "Ingrid"), info("all", "All")],
                tracks: set(&["u1", "u2"]),
                ..Catalog::default()
            },
            gives: Some([(fades_syncdata::shard::device_dir("MAC"), given)].into()),
            ..Published::default()
        };
        scope_file::write(&self.dir.path().join("records"), PAD, &published).expect("written");
    }

    /// A round that takes what the other device shares.
    fn round(&mut self) -> Done {
        let job = Job {
            takes: [(PAD.to_owned(), Local::default())].into(),
            ..self.job(Left::new())
        };
        self.run(&job)
    }
}

/// The other device has u1 in a collection of its own that is not shared:
/// u1 counts as no track of the shared one here, and its file stays.
#[test]
fn a_track_of_an_unshared_collection_there_is_not_counted() {
    let mut d = Disk::added_there();
    d.publish(&["u2"], &["u1"]);
    let done = d.round();
    assert_eq!(done.holds["c"].tracks, 1);
    assert_eq!(done.holds["c"].bytes, 1024);
    assert_eq!((done.moved, done.trashed), (0, 0));
    assert!(done.left.is_empty() && d.at("Ingrid/Set/u1.mp3").is_file());
    d.publish(&["u1", "u2"], &[]);
    assert_eq!(d.round().holds["c"].tracks, 2, "shared there now");
    // One this device added counts, wherever the other has it.
    d.publish(&["u2"], &["u1"]);
    d.author("MAC");
    assert_eq!(d.round().holds["c"].tracks, 2);
}

/// u1 and u2 were merged there: u1 is in an unshared collection, u2 in the
/// shared one. Both files are here.
#[test]
fn a_second_copy_goes_to_the_trash_and_nothing_is_said_of_it() {
    let mut d = Disk::added_there();
    d.merged("u1", "u2");
    d.publish(&["u2"], &["u1"]);
    let done = d.round();
    assert_eq!((done.trashed, done.moved), (1, 0));
    assert_eq!(done.holds["c"].tracks, 1);
    assert!(!d.at("Ingrid/Set/u1.mp3").exists() && d.row("u1").is_none());
    assert!(d.at("Ingrid/Set/u2.mp3").is_file() && d.row("u2").is_some());
    let device = "iPad".to_owned();
    assert_eq!(d.in_trash()[0].reason, Reason::Sharing { device });
    for _ in 0..2 {
        let again = d.round();
        assert!(again.left.is_empty() && again.aside.is_empty());
        assert_eq!((again.trashed, again.holds["c"].tracks), (0, 1));
    }
}

#[test]
fn only_a_sure_second_copy_goes() {
    // The copy that is shared is not in the collection there.
    let mut d = Disk::added_there();
    d.merged("u1", "u2");
    d.publish(&[], &["u1", "u2"]);
    assert_eq!(d.round().trashed, 0);
    // Its file is not here.
    let mut d = Disk::added_there();
    d.merged("u1", "u2");
    d.publish(&["u2"], &["u1"]);
    std::fs::remove_file(d.at("Ingrid/Set/u2.mp3")).expect("removed");
    assert_eq!(d.round().trashed, 0);
    // This device added it.
    let mut d = Disk::added_there();
    d.merged("u1", "u2");
    d.publish(&["u2"], &["u1"]);
    d.author("MAC");
    assert_eq!(d.round().trashed, 0);
    // A deck has it.
    d.author(PAD);
    let job = Job {
        takes: [(PAD.to_owned(), Local::default())].into(),
        loaded: [d.path_of("u1")].into(),
        ..d.job(Left::new())
    };
    let done = d.run(&job);
    assert_eq!((done.trashed, done.waiting), (0, 1));
    // A playlist has it, until it does not.
    let list = d.playlist("Friday", "u1");
    for _ in 0..3 {
        let done = d.round();
        assert_eq!((done.trashed, done.moved), (0, 0));
    }
    assert!(d.at("Ingrid/Set/u1.mp3").is_file());
    d.lib.remove_from_playlist(list, 0).expect("taken off");
    assert_eq!(d.round().trashed, 1);
}

/// Said to have left, it would be taken out of the shared collection there
/// on the day it is put in it.
#[test]
fn one_the_person_deletes_is_not_said_to_have_left() {
    let mut d = Disk::added_there();
    d.publish(&["u2"], &["u1"]);
    d.round();
    d.delete(1..=1);
    assert!(d.round().left.is_empty());
    d.delete(2..=2);
    assert!(d.round().left["c"]["u2"].on, "a track of it still is");
}

#[test]
fn a_kept_file_goes_to_the_trash_after_its_last_pointer() {
    let (mut d, friday) = Disk::kept();
    let saturday = d.playlist("Saturday", "u1");
    d.lib.remove_from_playlist(friday, 0).expect("taken off");
    let done = d.left();
    assert!(done.trashed == 0 && done.keeps, "one still holds it");
    d.lib.remove_from_playlist(saturday, 0).expect("taken off");
    // The collection may not even be shared any more.
    let job = Job {
        shared: BTreeMap::new(),
        ticked: BTreeSet::new(),
        ..d.job(Left::new())
    };
    let done = d.run(&job);
    assert_eq!((done.trashed, done.keeps), (1, false));
    assert_eq!(d.row("u1"), None);
    let device = "iPad".to_owned();
    assert_eq!(d.in_trash()[0].reason, Reason::Sharing { device });
    // Put back, it is a file like any other: nothing takes it again.
    let back = d.trash().put_back(&d.in_trash()[0].id).expect("back");
    let kept = back.kept.expect("its track");
    d.lib.bring_back(&kept, &back.path).expect("row");
    for _ in 0..3 {
        assert_eq!(d.left().trashed, 0);
    }
    assert!(d.at("Kept from Ingrid/Set/u1.mp3").is_file());
}

/// Only a file in that state, at that place, with that track: taking any
/// other off its last playlist never deletes it.
#[test]
fn no_other_file_ever_goes_for_leaving_a_playlist() {
    // An ordinary track of the shared collection, and one of none.
    let mut d = Disk::shared();
    d.add("u3");
    d.repoint("u3", &d.at("Loose/u3.mp3"));
    for uid in ["u1", "u2", "u3"] {
        let list = d.playlist(uid, uid);
        d.run(&d.job(Left::new()));
        d.lib.remove_from_playlist(list, 0).expect("taken off");
        let done = d.run(&d.job(Left::new()));
        assert!(done.trashed == 0 && done.left.is_empty(), "{uid}");
        assert!(Path::new(&d.path_of(uid)).is_file(), "{uid}");
    }
    // Files the person put in that folder, one of them a copy of the kept
    // track; and the kept one once the person moved it.
    let (mut d, list) = Disk::kept();
    d.add("u4");
    d.repoint("u4", &d.at("Kept from Ingrid/Set/u4.mp3"));
    d.repoint("u1", &d.at("Mine/u1.mp3"));
    d.lib.remove_from_playlist(list, 0).expect("taken off");
    let done = d.left();
    assert_eq!((done.trashed, done.keeps), (0, false), "forgotten");
    assert!(d.at("Mine/u1.mp3").is_file() && d.row("u1").is_some());
    // Moved back to where it was kept: the person's all the same.
    d.repoint("u1", &d.at("Kept from Ingrid/Set/u1.mp3"));
    assert_eq!(d.left().trashed, 0);
    assert_eq!((d.in_trash().len(), d.row("u4").is_some()), (0, true));
    // Another track at that very place.
    let (mut d, list) = Disk::kept();
    d.lib.remove_from_playlist(list, 0).expect("taken off");
    d.lib
        .sync_connection()
        .execute("UPDATE tracks SET uid = 'u9' WHERE uid = 'u1'", [])
        .expect("another");
    assert_eq!(d.left().trashed, 0);
    assert!(d.at("Kept from Ingrid/Set/u1.mp3").is_file());
    // The state cannot be read: nothing is known of any file.
    let (mut d, list) = Disk::kept();
    d.lib.remove_from_playlist(list, 0).expect("taken off");
    std::fs::write(d.job(Left::new()).state, "broken").expect("state");
    assert_eq!(d.left().trashed, 0);
    assert!(d.at("Kept from Ingrid/Set/u1.mp3").is_file());
}

/// What an earlier version moved to "Left <collection>" stays there, in no
/// collection and never in the trash; put back there, it comes back.
#[test]
fn a_left_folder_of_an_earlier_version_stays_as_it_is() {
    let mut d = Disk::shared();
    let (home, left) = (d.at("Ingrid/Set/u1.mp3"), d.at("Left Ingrid/Set/u1.mp3"));
    d.repoint("u1", &left);
    d.collections = d
        .collections
        .with_left_folders([&d.at("Left Ingrid")].into_iter())
        .expect("known");
    let state = d.job(Left::new()).state;
    let mut before = Leaving::read(&state);
    let shared = before.collections.get_mut("c").expect("looked at");
    shared.left = said("u1", true, LATER);
    shared.gone.insert("u1".to_owned());
    shared.members.remove("u1");
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let way = (text(&home), text(&left));
    shared.moved.insert("u1".to_owned(), way);
    before.write(&state).expect("written");
    for _ in 0..3 {
        let done = d.left();
        assert_eq!((done.moved, done.trashed), (0, 0));
        assert_eq!(done.holds["c"].tracks, 1);
    }
    assert!(left.is_file());
    let back = d.run(&d.job(said("u1", false, 9_000)));
    assert_eq!((back.moved, back.holds["c"].tracks), (1, 2));
    assert!(home.is_file());
}

#[test]
fn a_trash_that_does_not_take_it_changes_nothing_and_is_tried_again() {
    let mut d = Disk::shared();
    let refusing = Job {
        // (The default one takes nothing.)
        bin: Bin::default(),
        ..d.job(said("u1", true, LATER))
    };
    for _ in 0..2 {
        let done = d.run(&refusing);
        assert!(done.trashed == 0 && done.refused.is_some());
        assert_eq!(done.holds["c"].tracks, 2, "as it was");
        assert!(d.at("Ingrid/Set/u1.mp3").is_file() && d.row("u1").is_some());
        assert!(!refusing.intent().exists());
    }
    assert_eq!(d.left().trashed, 1);
    // A kept one too.
    let (mut d, list) = Disk::kept();
    d.lib.remove_from_playlist(list, 0).expect("taken off");
    let done = d.run(&refusing_of(&d));
    assert!(done.trashed == 0 && done.keeps && d.row("u1").is_some());
    assert_eq!(d.left().trashed, 1);
}

fn refusing_of(d: &Disk) -> Job {
    Job {
        bin: Bin::default(),
        ..d.job(said("u1", true, LATER))
    }
}

#[test]
fn a_file_on_a_deck_waits_until_the_deck_lets_go() {
    let mut d = Disk::shared();
    let on_deck = |d: &mut Disk| Job {
        loaded: [d.path_of("u1")].into(),
        ..d.job(said("u1", true, LATER))
    };
    let job = on_deck(&mut d);
    let done = d.run(&job);
    assert_eq!((done.trashed, done.waiting), (0, 1));
    assert!(d.at("Ingrid/Set/u1.mp3").is_file());
    let done = d.left();
    assert_eq!((done.trashed, done.waiting), (1, 0));
    let (mut d, list) = Disk::kept();
    d.lib.remove_from_playlist(list, 0).expect("taken off");
    let job = on_deck(&mut d);
    let done = d.run(&job);
    assert_eq!((done.trashed, done.waiting, done.keeps), (0, 1, true));
    assert_eq!(d.left().trashed, 1);
}

#[test]
fn a_stop_halfway_is_finished_by_the_next_round() {
    let mut d = Disk::shared();
    let job = d.job(said("u1", true, LATER));
    let file = d.at("Ingrid/Set/u1.mp3");
    let row = d.row("u1").expect("row");
    let intent = serde_json::json!({ "row": row, "uid": "u1", "file": file });
    // Written down, and the file still there: it goes now.
    std::fs::write(job.intent(), intent.to_string()).expect("intent");
    to_trash::resume(&mut d.lib, "MAC", &job.intent());
    assert!(d.row("u1").is_some() && !job.intent().exists());
    // The drive is not there: not known yet.
    std::fs::write(job.intent(), intent.to_string()).expect("intent");
    std::fs::rename(d.at("Ingrid"), d.at("Away")).expect("gone");
    to_trash::resume(&mut d.lib, "MAC", &job.intent());
    assert!(d.row("u1").is_some() && job.intent().exists());
    std::fs::rename(d.at("Away"), d.at("Ingrid")).expect("back");
    // The file went, the row not yet.
    std::fs::remove_file(&file).expect("in the trash");
    let done = d.run(&job);
    assert_eq!(d.row("u1"), None);
    assert!(!job.intent().exists());
    assert!(done.refused.is_none() && done.asks.is_empty());
}

#[test]
fn put_back_from_the_trash_it_is_here_again_for_every_device() {
    let mut d = Disk::shared();
    let row = d.row("u1").expect("row");
    d.lib
        .sync_connection()
        .execute("UPDATE tracks SET title = 'Mine' WHERE id = ?1", [row])
        .expect("edit");
    // One word of the other device's, which it goes on saying.
    let job = d.job(said("u1", true, 0));
    assert_eq!(d.run(&job).trashed, 1);
    let back = d.trash().put_back(&d.in_trash()[0].id).expect("back");
    assert_eq!(back.path, d.at("Ingrid/Set/u1.mp3"));
    d.lib
        .bring_back(&back.kept.expect("its track"), &back.path)
        .expect("row");
    // The other device still says that it left.
    let done = d.run(&job);
    assert_eq!((done.trashed, done.holds["c"].tracks), (0, 2));
    let mine = &done.left["c"]["u1"];
    assert!(!mine.on && mine.at.device == "MAC", "{mine:?}");
    assert!(done.aside.is_empty());
    let title =
        d.lib
            .sync_connection()
            .query_row("SELECT title FROM tracks WHERE uid = 'u1'", [], |r| {
                r.get::<_, String>(0)
            });
    assert_eq!(title.as_deref(), Ok("Mine"), "with what it had here");
    assert_eq!(d.run(&job).trashed, 0);
}

#[test]
fn put_back_on_the_other_device_it_is_fetched_again() {
    let mut d = Disk::shared();
    d.written_down();
    d.left();
    let done = d.run(&d.job(said("u1", false, 9_000)));
    assert_eq!(done.wants["c"], ["u1".to_owned()].into());
    assert!(done.aside.is_empty());
    assert!(fades_syncdata::is_placeholder(&d.path_of("u1")));
}

/// Taken out of the library only, here: the file is the person's.
#[test]
fn a_file_with_no_track_is_left_alone() {
    let mut d = Disk::shared();
    d.lib
        .sync_connection()
        .execute("DELETE FROM tracks WHERE uid = 'u1'", [])
        .expect("deleted");
    for _ in 0..2 {
        let done = d.left();
        assert_eq!((done.trashed, done.moved), (0, 0));
        assert!(d.at("Ingrid/Set/u1.mp3").is_file());
        assert_eq!(done.aside, ["u1".to_owned()].into(), "nor fetched again");
    }
}

/// A computer's Trash, which keeps only the file: here, under another name
/// beside it.
fn system(file: &Path) -> Result<(), String> {
    std::fs::rename(file, file.with_extension("trashed")).map_err(|e| e.to_string())
}

fn refusing(_: &Path) -> Result<(), String> {
    Err("full".to_owned())
}

#[test]
fn a_computer_remembers_the_track_for_when_its_file_is_put_back() {
    let mut d = Disk::shared();
    // Audio a length can be told of.
    let file = d.at("Ingrid/Set/u1.mp3");
    std::fs::write(&file, [0xff, 0xfb, 0x90, 0x64].repeat(400)).expect("audio");
    let uid = fades_library::storage::hash_text(fades_library::audio_hash(&file).expect("hash"));
    d.lib
        .sync_connection()
        .execute("UPDATE tracks SET uid = ?1 WHERE uid = 'u1'", [&uid])
        .expect("row");
    d.run(&d.job(Left::new()));
    let memory = Memory::new(d.dir.path().join(".deleted"));
    let job = |d: &Disk, take| Job {
        bin: Bin {
            trash: Trash::System(take),
            memory: Some(memory.clone()),
        },
        ..d.job(said(&uid, true, LATER))
    };
    let found = || memory.index().find(&file);
    assert_eq!(d.run(&job(&d, refusing)).refused.as_deref(), Some("full"));
    assert!(found().is_none(), "not deleted, not remembered");
    assert_eq!(d.run(&job(&d, system)).trashed, 1);
    assert_eq!(d.row(&uid), None);
    std::fs::rename(file.with_extension("trashed"), &file).expect("put back");
    let found = found().expect("remembered");
    assert_eq!((found.kept.title(), found.uid.as_str()), ("u1", &*uid));
    d.lib
        .bring_back_found(&found.kept, &found.uid, &file)
        .expect("row");
    let done = d.run(&job(&d, system));
    assert_eq!((done.trashed, done.holds["c"].tracks), (0, 2));
    assert!(!done.left["c"][&uid].on);
}
