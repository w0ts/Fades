//! What two own devices share, over loopback: one list for both, ticked on
//! either; edits go both ways; a track that leaves a shared collection
//! leaves it on the other device too, its file kept; unticking deletes
//! nothing; two collections of the same name wait for an answer; settings
//! settle.

use fades_syncdata::pair::{Answer, collection_item, list_item};

use super::share::{entries, playlist, query};
use super::*;

/// Two own devices on loopback, listed on each other, syncing, nothing
/// ticked. Each has one collection, its folder `music/home`.
pub(super) fn listed(mut a: Side, mut b: Side) -> (Side, Side) {
    for s in [&mut a, &mut b] {
        let home = s.dir.path().join("music").join("home");
        std::fs::create_dir_all(&home).expect("folder");
        s.collections = s.collections.with_folder(0, home).expect("folder");
    }
    let (a_id, b_id) = (a.id(), b.id());
    a.settings = a
        .settings
        .with_device(&b_id.to_string(), a_id)
        .expect("b on a")
        .with_music(Music::NoAudio);
    a.tick();
    let port = a.host.listen_port().expect("a listens");
    b.settings = b
        .settings
        .with_device(&a_id.to_string(), b_id)
        .and_then(|s| s.with_address(&a_id.to_string(), &format!("127.0.0.1:{port}")))
        .expect("a on b")
        .with_music(Music::NoAudio);
    (a, b)
}

/// Ticks both until `done`, or fails saying `what`.
pub(super) fn until(
    a: &mut Side,
    b: &mut Side,
    what: &str,
    mut done: impl FnMut(&Side, &Side) -> bool,
) {
    let start = Instant::now();
    while !done(a, b) {
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "{what}: a {:?} {:?} {:?}, b {:?} {:?} {:?}",
            paths(a),
            a.collections.list(),
            held_by(a),
            paths(b),
            b.collections.list(),
            held_by(b),
        );
        a.tick();
        b.tick();
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Ticks both for `seconds`.
pub(super) fn for_a_while(a: &mut Side, b: &mut Side, seconds: u64) {
    let start = Instant::now();
    run_until(a, b, |_, _| start.elapsed() > Duration::from_secs(seconds));
}

/// What `side` says it holds of each shared collection.
pub(super) fn held_by(side: &Side) -> std::collections::BTreeMap<String, fades_syncdata::Holds> {
    let own = side.host.peer_summary(&side.id().to_string());
    own.ok().flatten().map_or_default(|s| s.holds)
}

pub(super) fn paths(side: &Side) -> Vec<String> {
    query(side, "SELECT path FROM tracks ORDER BY uid")
}

pub(super) fn path_of(side: &Side, uid: &str) -> String {
    query(
        side,
        &format!("SELECT path FROM tracks WHERE uid = '{uid}'"),
    )
    .concat()
}

/// `side` has track `uid` with its audio, inside a folder called `name`.
pub(super) fn has_in(side: &Side, uid: &str, name: &str) -> bool {
    let path = path_of(side, uid);
    let path = std::path::Path::new(&path);
    path.is_file() && path.iter().any(|p| p == name)
}

pub(super) fn first_item(side: &Side) -> String {
    collection_item(&side.collections.list()[0].id)
}

#[test]
fn a_tick_on_one_device_is_a_tick_on_both_and_unticking_deletes_nothing() {
    let (mut a, mut b) = listed(side("Mac").called("Ingrid"), side("Pad").called("Beach"));
    a.add_file_track("home", "u1", "One");
    b.add_file_track("home", "v1", "Vee");
    let (a_id, b_id) = (a.id(), b.id());
    let (ingrid, beach) = (first_item(&a), first_item(&b));
    for_a_while(&mut a, &mut b, 4);
    assert_eq!(
        (a.titles(), b.titles()),
        (vec!["One".to_owned()], vec!["Vee".to_owned()])
    );
    // Ticked on A, both A's collection and B's: each comes to the other.
    a.tick_item(b_id, &ingrid, true);
    a.tick_item(b_id, &beach, true);
    until(&mut a, &mut b, "both came", |a, b| {
        has_in(b, "u1", "Ingrid") && has_in(a, "v1", "Beach")
    });
    let pair = |s: &Side| s.settings.devices[0].pair.clone();
    until(&mut a, &mut b, "the same list", |a, b| pair(a) == pair(b));
    // A track added on B to A's collection comes back to A.
    let folder = b.collections.list()[b.collections.list().len() - 1].folders[0].clone();
    assert!(folder.ends_with("Ingrid"), "{folder:?}");
    let added = b.add_file_track("home", "v2", "Vee two");
    let file = folder.join("v2.mp3");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::rename(b.dir.path().join("music/home/v2.mp3"), &file).expect("moved");
    b.lib
        .lock()
        .expect("lock")
        .repoint(&[(added, file.to_string_lossy().into_owned())])
        .expect("row");
    until(&mut a, &mut b, "B's addition came to A", |a, _| {
        let path = path_of(a, "v2");
        std::path::Path::new(&path).is_file()
    });
    // Unticked on B: both know, and everything stays where it is.
    let (at_a, at_b) = (paths(&a), paths(&b));
    b.tick_item(a_id, &ingrid, false);
    b.tick_item(a_id, &beach, false);
    until(&mut a, &mut b, "unticked on both", |a, _| {
        !pair(a).on(&ingrid) && !pair(a).on(&beach)
    });
    for_a_while(&mut a, &mut b, 6);
    assert_eq!((paths(&a), paths(&b)), (at_a, at_b));
    for path in paths(&a).iter().chain(&paths(&b)) {
        assert!(std::path::Path::new(path).is_file(), "{path}");
    }
}

/// Moves the file and the row of `uid` on `side` into `folder`.
fn move_to(side: &Side, uid: &str, folder: &std::path::Path) {
    std::fs::create_dir_all(folder).expect("folder");
    let to = folder.join(format!("{uid}.mp3"));
    std::fs::rename(path_of(side, uid), &to).expect("moved");
    let mut lib = side.lib.lock().expect("lock");
    let row = lib.track_by_uid(uid).expect("query").expect("row");
    let to = to.to_string_lossy().into_owned();
    lib.repoint(&[(row, to)]).expect("row");
}

/// What is in `side`'s trash, one of its own in its folder.
pub(super) fn trash_of(side: &Side) -> (crate::trash::Own, Vec<crate::trash::Item>) {
    let trash = crate::trash::Own::new(side.dir.path().join("trash"));
    let items = trash.list().items;
    (trash, items)
}

/// Puts the one file in `side`'s trash back, as its page does.
fn put_back(side: &Side) {
    let (trash, items) = trash_of(side);
    assert_eq!(items.len(), 1, "{items:?}");
    let back = trash.put_back(&items[0].id).expect("put back");
    let kept = back.kept.expect("its track");
    let mut lib = side.lib.lock().expect("lock");
    lib.bring_back(&kept, &back.path).expect("row");
    trash.forget(&items[0].id);
}

pub(super) fn both_hold(a: &mut Side, b: &mut Side, tracks: usize) {
    let id = a.collections.list()[0].id.clone();
    let seen = |s: &Side| held_by(s).get(&id).map(|h| h.tracks) == Some(tracks);
    until(a, b, "both looked", |a, b| seen(a) && seen(b));
}

#[test]
fn a_track_that_leaves_a_shared_collection_leaves_it_on_both() {
    let (mut a, mut b) = listed(side("Mac").called("Ingrid"), side("Pad").called("Beach"));
    for uid in ["u1", "u2", "u3"] {
        a.add_file_track("home", uid, uid);
    }
    let item = first_item(&a);
    a.tick_item(b.id(), &item, true);
    until(&mut a, &mut b, "the tracks came", |_, b| {
        ["u1", "u2", "u3"].iter().all(|u| has_in(b, u, "Ingrid"))
    });
    both_hold(&mut a, &mut b, 3);
    // B uses one of them in a playlist of its own.
    let copy = std::fs::read(path_of(&b, "u3")).expect("audio");
    let row = b.lib.lock().expect("lock").track_by_uid("u3");
    playlist(&b, "Mine", &[row.expect("query").expect("row")]);
    // A moves two to another collection (the first one also holds what is in
    // none).
    let out = a.dir.path().join("elsewhere");
    a.collections = a
        .collections
        .created("Elsewhere")
        .expect("created")
        .with_folder(1, out.clone())
        .expect("folder");
    move_to(&a, "u1", &out);
    move_to(&a, "u3", &out);
    a.host.sync_now();
    until(&mut a, &mut b, "they left on B", |_, b| {
        path_of(b, "u1").is_empty() && has_in(b, "u3", "Kept from Ingrid")
    });
    assert_eq!(std::fs::read(path_of(&b, "u3")).expect("audio"), copy);
    assert!(has_in(&b, "u2", "Ingrid"), "the other one stays");
    let (_, items) = trash_of(&b);
    assert_eq!(items.len(), 1, "{items:?}");
    let device = "Mac".to_owned();
    assert_eq!(items[0].reason, crate::trash::Reason::Sharing { device });
    for_a_while(&mut a, &mut b, 5);
    assert!(path_of(&b, "u1").is_empty() && has_in(&b, "u3", "Kept from Ingrid"));
    for uid in ["u1", "u3"] {
        assert!(
            has_in(&a, uid, "elsewhere"),
            "A's own stay where it put them"
        );
    }
    // Put back on B it stays there, and A's stays where A put it.
    put_back(&b);
    // A round of B's at once: the one that would take it out again.
    b.host.sync_now();
    for_a_while(&mut a, &mut b, 5);
    assert!(has_in(&b, "u1", "Ingrid") && has_in(&a, "u1", "elsewhere"));
    assert_eq!(trash_of(&b).1.len(), 0);
}

/// Deleted on one device, from a shared collection and a shared playlist
/// with it: the playlist keeps nothing on the other one. Put back there, it
/// comes back to both.
#[test]
fn a_track_deleted_there_goes_to_the_trash_here_and_put_back_returns_to_both() {
    let (mut a, mut b) = listed(side("Mac").called("Ingrid"), side("Pad").called("Beach"));
    let one = a.add_file_track("home", "u1", "One");
    let two = a.add_file_track("home", "u2", "Two");
    let key = playlist(&a, "Friday", &[one, two]);
    let item = first_item(&a);
    a.tick_item(b.id(), &item, true);
    a.tick_item(b.id(), &list_item(&key), true);
    until(&mut a, &mut b, "the tracks and the list came", |_, b| {
        ["u1", "u2"].iter().all(|u| has_in(b, u, "Ingrid")) && entries(b, "Friday").len() == 2
    });
    both_hold(&mut a, &mut b, 2);
    delete(&a, &["u1".to_owned()]);
    until(&mut a, &mut b, "it went to B's trash", |_, b| {
        path_of(b, "u1").is_empty() && trash_of(b).1.len() == 1
    });
    for_a_while(&mut a, &mut b, 5);
    assert_eq!(
        (a.titles(), b.titles()),
        (vec!["Two".into()], vec!["Two".into()])
    );
    assert_eq!(entries(&b, "Friday"), ["Two"]);
    put_back(&b);
    until(&mut a, &mut b, "it is back on both", |a, b| {
        let there = |s: &Side| std::path::Path::new(&path_of(s, "u1")).is_file();
        there(a) && there(b)
    });
    for_a_while(&mut a, &mut b, 5);
    assert!(has_in(&b, "u1", "Ingrid"));
    assert_eq!(trash_of(&b).1.len(), 0);
    assert_eq!(a.titles(), ["One", "Two"]);
}

#[test]
fn two_collections_of_the_same_name_wait_for_an_answer_then_are_one() {
    let (mut a, mut b) = listed(side("Mac").called("House"), side("Pad").called("house"));
    a.add_file_track("home", "u1", "One");
    b.add_file_track("home", "v1", "Vee");
    let item = first_item(&a);
    a.tick_item(b.id(), &item, true);
    let asked = |s: &mut Side, peer: &str| {
        let settings = s.settings.clone();
        s.host.conflicts_with(&settings, peer)
    };
    let (a_text, b_text) = (a.id().to_string(), b.id().to_string());
    run_until(&mut a, &mut b, |a, b| {
        !asked(a, &b_text).is_empty() && !asked(b, &a_text).is_empty()
    });
    assert_eq!(asked(&mut a, &b_text).len(), 1, "both devices ask");
    assert_eq!(asked(&mut b, &a_text).len(), 1);
    for_a_while(&mut a, &mut b, 4);
    assert_eq!(a.titles(), ["One"], "nothing travels before the answer");
    assert_eq!(b.titles(), ["Vee"]);
    // B answers Merge: A's question goes, and both have both tracks in the
    // one collection.
    let c = asked(&mut b, &a_text).remove(0);
    let now = crate::collections::now_ms();
    b.settings = b
        .settings
        .with_pair(&a_text, |p| p.answered(&c, Answer::Merge, now, &b_text));
    until(&mut a, &mut b, "both have both", |a, b| {
        let there = |s: &Side, uid| std::path::Path::new(&path_of(s, uid)).is_file();
        there(a, "v1") && there(b, "u1")
    });
    assert!(asked(&mut a, &b_text).is_empty() && asked(&mut b, &a_text).is_empty());
    assert_eq!(a.collections.list().len(), 1, "{:?}", a.collections.list());
    assert_eq!(b.collections.list().len(), 1, "{:?}", b.collections.list());
    assert_eq!(a.collections.list()[0].id, b.collections.list()[0].id);
}

#[test]
fn a_playlist_is_edited_on_both_and_lists_of_one_name_merge() {
    let (mut a, mut b) = listed(side("Mac").called("Ingrid"), side("Pad").called("Beach"));
    let one = a.add_file_track("home", "u1", "One");
    let vee = b.add_file_track("home", "v1", "Vee");
    let key = playlist(&a, "Friday", &[one]);
    playlist(&b, "Friday", &[vee]);
    a.tick_item(b.id(), &list_item(&key), true);
    let (a_text, b_text) = (a.id().to_string(), b.id().to_string());
    let asked = |s: &mut Side, peer: &str| {
        let settings = s.settings.clone();
        s.host.conflicts_with(&settings, peer)
    };
    run_until(&mut a, &mut b, |a, _| !asked(a, &b_text).is_empty());
    let c = asked(&mut a, &b_text).remove(0);
    let now = crate::collections::now_ms();
    a.settings = a
        .settings
        .with_pair(&b_text, |p| p.answered(&c, Answer::Merge, now, &a_text));
    let both = |s: &Side| {
        let mut e = entries(s, "Friday");
        e.sort();
        e == ["One", "Vee"]
    };
    until(&mut a, &mut b, "one list with both tracks", |a, b| {
        both(a) && both(b) && a.list_names() == ["Friday"] && b.list_names() == ["Friday"]
    });
    let copies = [&a, &b].map(|s| {
        std::fs::read_dir(super::super::safety_copies_dir(s.dir.path()))
            .map_or(0, |d| d.flatten().count())
    });
    assert!(copies.iter().sum::<usize>() > 0, "a copy before the merge");
}

/// Changes the playlist `name` of `side`.
fn change_list(side: &Side, name: &str, change: impl Fn(&mut fades_library::Library, i64)) {
    let id = query(
        side,
        &format!("SELECT CAST(id AS TEXT) FROM nodes WHERE name = '{name}'"),
    );
    let id = id.concat().parse().expect("the list");
    change(&mut side.lib.lock().expect("lock"), id);
}

/// As `until`, saying yes where a round asks: in so small a library one
/// entry that goes is a large part of it.
fn agreeing(a: &mut Side, b: &mut Side, what: &str, done: impl Fn(&Side, &Side) -> bool) {
    run_until(a, b, |a, b| {
        a.host.confirm();
        b.host.confirm();
        done(a, b)
    });
    assert!(done(a, b), "{what}");
}

#[test]
fn a_shared_collection_brings_its_playlists_and_no_track_from_outside() {
    let (mut a, mut b) = listed(side("Mac").called("Ingrid"), side("Pad").called("Beach"));
    let one = a.add_file_track("home", "u1", "One");
    let two = a.add_file_track("home", "u2", "Two");
    // In a collection of its own, which is not shared.
    let far = a.add_file_track("far", "x1", "Far");
    let folder = a.dir.path().join("music").join("far");
    a.collections = a
        .collections
        .adopted("far", "Far away", 1, folder)
        .expect("a second collection");
    playlist(&a, "Mixed", &[one, far, two]);
    playlist(&a, "Single", &[two]);
    playlist(&a, "Elsewhere", &[far]);
    let unwanted = playlist(&a, "Unwanted", &[one]);
    let item = first_item(&a);
    a.tick_item(b.id(), &list_item(&unwanted), false);
    a.tick_item(b.id(), &item, true);
    until(&mut a, &mut b, "the playlists came", |_, b| {
        ["u1", "u2"].iter().all(|u| has_in(b, u, "Ingrid"))
            && entries(b, "Mixed") == ["One", "Two"]
            && entries(b, "Single") == ["Two"]
    });
    for_a_while(&mut a, &mut b, 4);
    assert_eq!(b.list_names(), ["Mixed", "Single"]);
    assert_eq!(b.titles(), ["One", "Two"], "nothing from outside");
    // An edit on B comes back, and the track B never had stays on A.
    change_list(&b, "Mixed", |lib, id| {
        lib.remove_from_playlist(id, 0).expect("removed");
    });
    agreeing(&mut a, &mut b, "B's edit came to A", |a, _| {
        entries(a, "Mixed") == ["Far", "Two"]
    });
    // The last of the collection's tracks taken out: it goes on B too.
    change_list(&a, "Single", |lib, id| {
        lib.remove_from_playlist(id, 0).expect("removed");
    });
    agreeing(&mut a, &mut b, "it is empty on both", |_, b| {
        entries(b, "Single").is_empty()
    });
    // A playlist made later with a track of it comes too.
    playlist(&b, "Later", &[]);
    let id = query(&b, "SELECT CAST(id AS TEXT) FROM tracks WHERE uid = 'u1'");
    let id: i64 = id.concat().parse().expect("row");
    change_list(&b, "Later", |lib, list| {
        lib.add_to_playlist(list, &[id]).expect("add");
    });
    until(&mut a, &mut b, "B's new playlist came", |a, _| {
        entries(a, "Later") == ["One"]
    });
    // Unticked: nothing is deleted.
    a.tick_item(b.id(), &item, false);
    for_a_while(&mut a, &mut b, 4);
    assert_eq!(b.list_names(), ["Later", "Mixed", "Single"]);
    assert_eq!(b.titles(), ["One", "Two"]);
}

/// Deletes the tracks `uids` of `side`, rows and files.
pub(super) fn delete(side: &Side, uids: &[String]) {
    for uid in uids {
        std::fs::remove_file(path_of(side, uid)).expect("file");
        let mut lib = side.lib.lock().expect("lock");
        lib.sync_connection()
            .execute("DELETE FROM tracks WHERE uid = ?1", [uid])
            .expect("row");
    }
}

/// Most of a shared collection deleted on one device: nothing goes anywhere
/// before the answer, Keep brings all of it back, whoever added it, and
/// Remove passes it on.
#[test]
fn most_of_a_collection_gone_waits_for_an_answer_on_that_device() {
    use crate::sync_host::pair_line::On;
    use fades_syncdata::leaving::Reply;
    let (mut a, mut b) = listed(side("Mac").called("Ingrid"), side("Pad").called("Beach"));
    let uids: Vec<String> = (0..24).map(|n| format!("u{n:02}")).collect();
    for uid in &uids[..12] {
        a.add_file_track("home", uid, uid);
    }
    let item = first_item(&a);
    let id = a.collections.list()[0].id.clone();
    a.tick_item(b.id(), &item, true);
    let has = |s: &Side, n: usize| held_by(s).get(&id).map(|h| h.tracks) == Some(n);
    until(&mut a, &mut b, "A's tracks came", |_, b| has(b, 12));
    // The other half is B's own, put in the shared collection there.
    let there = b.collections.index_of_id(&id).expect("here");
    let folder = b.collections.list()[there].folders[0].clone();
    for uid in &uids[12..] {
        let row = b.add_file_track("new", uid, uid);
        let to = folder.join(format!("{uid}.mp3"));
        std::fs::rename(path_of(&b, uid), &to).expect("moved");
        let place = to.to_string_lossy().into_owned();
        b.lib
            .lock()
            .expect("lock")
            .repoint(&[(row, place)])
            .expect("row");
    }
    until(&mut a, &mut b, "both have all", |a, b| {
        has(a, 24) && has(b, 24)
    });
    let (a_text, b_text) = (a.id().to_string(), b.id().to_string());
    let asked = |a: &mut Side| {
        let (d, c) = (a.settings.devices[0].clone(), a.collections.clone());
        a.host.removals_with(&d, &c)
    };
    let gone = &uids[1..23];
    for (reply, time) in [(Reply::Keep, "first"), (Reply::Remove, "second")] {
        delete(&a, gone);
        let start = Instant::now();
        while asked(&mut a).is_empty() {
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "{time}: A did not ask: {}{}",
                a.host
                    .leaving_file()
                    .and_then(|f| std::fs::read_to_string(f).ok())
                    .unwrap_or_default(),
                super::logs(&a, &b)
            );
            a.tick();
            b.tick();
            std::thread::sleep(Duration::from_millis(50));
        }
        let q = asked(&mut a).remove(0);
        assert_eq!((q.gone, q.of), (22, 24), "{time}");
        // The other card says so too, and nothing goes or comes meanwhile.
        run_until(&mut a, &mut b, |_, b| {
            b.host.pair_facts(&b.settings, &a_text).removal.is_some()
        });
        let facts = |s: &mut Side, id: &str| s.host.pair_facts(&s.settings, id).removal;
        assert_eq!(facts(&mut a, &b_text), Some(On::Here));
        assert_eq!(facts(&mut b, &a_text), Some(On::There));
        for_a_while(&mut a, &mut b, 8);
        assert_eq!(
            b.titles().len(),
            24,
            "{time}: nothing left B: {:?}",
            b.titles()
        );
        assert!(uids.iter().all(|u| has_in(&b, u, "Ingrid")), "{time}");
        assert_eq!(a.titles().len(), 2, "{time}: nor came back");
        a.host.reply_removal(&q, reply);
        if reply == Reply::Keep {
            until(&mut a, &mut b, "all came back", |a, b| {
                has(a, 24) && has(b, 24)
            });
            let here = |u: &String| std::path::Path::new(&path_of(&a, u)).is_file();
            assert!(uids.iter().all(here));
        }
    }
    until(&mut a, &mut b, "they left B", |_, b| has(b, 2));
    until(&mut a, &mut b, "to its trash", |_, b| {
        trash_of(b).1.len() == gone.len()
    });
    assert_eq!(b.titles().len(), 2);
    assert!(facts_none(&mut a, &b_text) && facts_none(&mut b, &a_text));
}

fn facts_none(s: &mut Side, id: &str) -> bool {
    s.host.pair_facts(&s.settings, id).removal.is_none()
}

/// The app's preferences beside a side: what a round takes along, and what
/// arrived put in as the app does.
struct Prefs {
    settings: crate::prefs::Settings,
    taken: usize,
}

impl Prefs {
    /// One frame of `side` with these preferences; how many changes came.
    fn beat(&mut self, side: &mut Side) -> usize {
        use crate::wifi_sync::portable;
        use fades_syncdata::{Change, Seen, settings::hash_of};
        let now = self.settings.clone();
        side.tick_with(|| {
            items::Snapshot::new(fades_syncdata::Switches::default(), None, None, now)
        });
        let (arrived, _) = side.host.take_arrived();
        for a in &arrived {
            let Change::Put(item) = &a.change else {
                panic!("nothing is deleted: {:?}", a.change);
            };
            let page = portable::page(&item.name).expect("a page");
            let values = portable::decode(&item.bytes, page).expect("readable");
            self.settings = portable::applied(&self.settings, page, &values).0;
            let own = hash_of(Some(&portable::encode(&self.settings, page)));
            side.host.note_seen(&[Seen::new(&a.change, own, false)]);
        }
        self.taken += arrived.len();
        arrived.len()
    }
}

/// Preferences ticked on one device go both ways, and then nothing is taken
/// in any more, round after round.
#[test]
fn ticked_preferences_settle_and_are_not_taken_in_again_and_again() {
    let (mut a, mut b) = listed(side("Mac").called("Ingrid"), side("Pad").called("Beach"));
    let prefs = |quantize| Prefs {
        settings: crate::prefs::Settings {
            quantize,
            ..crate::prefs::Settings::default()
        },
        taken: 0,
    };
    let (mut mac, mut pad) = (prefs(true), prefs(false));
    let own = a.id().to_string();
    a.settings =
        a.settings
            .with_kind_ticked(&b.id().to_string(), fades_syncdata::pair::PREFS, true, &own);
    // Both sync again every two seconds, as edits elsewhere would have it.
    let beats = |a: &mut Side, b: &mut Side, mac: &mut Prefs, pad: &mut Prefs, seconds| {
        let start = Instant::now();
        let (mut came, mut rounds) = (0, 0);
        while start.elapsed() < Duration::from_secs(seconds) {
            came += mac.beat(a) + pad.beat(b);
            if start.elapsed().as_secs() / 2 > rounds {
                rounds += 1;
                a.host.sync_now();
                b.host.sync_now();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        came
    };
    let start = Instant::now();
    while mac.settings.quantize != pad.settings.quantize {
        assert!(start.elapsed() < Duration::from_secs(60), "nothing came");
        beats(&mut a, &mut b, &mut mac, &mut pad, 2);
    }
    beats(&mut a, &mut b, &mut mac, &mut pad, 6);
    // An edit on the Mac goes over once, and is the only thing that does.
    mac.settings.quantize = !mac.settings.quantize;
    let wanted = mac.settings.quantize;
    let (start, mut came) = (Instant::now(), 0);
    while pad.settings.quantize != wanted {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the edit never came: here it is {}, {came} pages came",
            mac.settings.quantize
        );
        // Long enough for each side to sync again.
        came += beats(&mut a, &mut b, &mut mac, &mut pad, 3);
    }
    came += beats(&mut a, &mut b, &mut mac, &mut pad, 10);
    assert_eq!(pad.settings.quantize, wanted);
    assert_eq!(mac.settings.quantize, wanted, "not put back");
    assert_eq!(came, 1, "one page, once");
    assert_eq!(beats(&mut a, &mut b, &mut mac, &mut pad, 10), 0);
}
