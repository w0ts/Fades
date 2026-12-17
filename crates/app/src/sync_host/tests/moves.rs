//! The files of one device move into the music folder while it shares a
//! collection with another, over loopback: nothing is said to have left, at
//! no point, and the other device keeps everything.

use std::path::{Path, PathBuf};

use super::pairs::{
    both_hold, delete, first_item, for_a_while, has_in, held_by, listed, path_of, paths, trash_of,
    until,
};
use super::*;
use crate::prefs::Settings;
use crate::storage::folders::{root_before, with_root};
use crate::storage::move_begin::{Order, begin};
use crate::storage::move_check::Ask;
use crate::storage::move_folders::{both, both_back};
use crate::storage::move_log::MoveLog;
use crate::storage::move_plan::Places;
use crate::storage::move_run::{Job, make};
use crate::storage::mover::{Shared, Way};
use crate::storage::root::RootKind;

const TRACKS: [&str; 3] = ["u1", "u2", "u3"];

/// A side whose library is a file, as the app's is: the move opens it too.
fn filed(name: &str) -> Side {
    let side = side(name);
    let file = side.dir.path().join("library.sqlite");
    *side.lib.lock().expect("lock") = Library::open(&file).expect("library");
    side
}

/// Two devices that share Ingrid, with three tracks on both, in a folder
/// Fades made on either.
fn sharing() -> (Side, Side) {
    let (mut a, mut b) = listed(filed("Mac").called("Ingrid"), filed("Pad").called("Beach"));
    let own = a.dir.path().join("music").join("Ingrid");
    a.collections = a.collections.with_folder(0, own).expect("folder");
    for uid in TRACKS {
        a.add_file_track("Ingrid", uid, uid);
    }
    let item = first_item(&a);
    a.tick_item(b.id(), &item, true);
    until(&mut a, &mut b, "the tracks came", |_, b| {
        TRACKS.iter().all(|u| has_in(b, u, "Ingrid"))
    });
    both_hold(&mut a, &mut b, 3);
    (a, b)
}

/// A move on one side, step by step as the app makes it.
struct Moving {
    settings: Settings,
    log: PathBuf,
}

/// Sharing on `s` is at rest, as `App::settle` waits for.
fn rest(s: &mut Side) {
    let start = Instant::now();
    loop {
        s.tick();
        if s.host.files_at_rest()
            && let Some(out) = s.host.pause("Paused while files move")
        {
            let left = s.collections.with_left_folders(out.left_folders.iter());
            s.collections = left.unwrap_or_else(|| s.collections.clone());
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "never at rest");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The folder with Fades' own folders on `s` is `home`; its files are to go
/// to `New`.
fn begun(s: &mut Side, home: &str) -> Moving {
    rest(s);
    let root = s.dir.path().join("New");
    let before = Settings {
        collections: s.collections.clone(),
        ..Settings::default()
    };
    let settings = with_root(&before, &root, RootKind::Custom);
    s.collections = settings.collections.clone();
    s.host.use_root(Some(&root));
    let order = Order {
        ask: Ask {
            places: Places {
                homes: vec![s.dir.path().join(home)],
                imports: s.dir.path().join("Imported"),
                imports_are_copies: false,
                stay: false,
            },
            library: Some(s.dir.path().join("library.sqlite")),
            settings: Box::new(settings.clone()),
            root,
            loaded: std::collections::BTreeSet::new(),
        },
        logs: s.dir.path().join("music-move"),
    };
    let ready = begin(&order).expect("ready").expect("files to move");
    assert_eq!((ready.steps, ready.stay.len()), (3, 0));
    s.collections = ready.collections;
    Moving {
        settings,
        log: ready.log,
    }
}

/// Runs the move of `s` (`loaded` are on its decks, and stay), and has the
/// collections follow. Gives how many steps are made.
fn run(s: &mut Side, m: &Moving, way: Way, loaded: &[String]) -> usize {
    let log = MoveLog::open(&m.log).expect("the log");
    s.collections = match way {
        Way::There => both(&s.collections, &log.head.folders),
        Way::Back => both_back(&s.collections, &log.head.folders),
    };
    let shared = Shared::default();
    shared.set_loaded(loaded.iter().map(Path::new));
    let job = Job {
        log: m.log.clone(),
        way,
        library: Some(s.dir.path().join("library.sqlite")),
        sharing: s.host.leaving_file(),
        stay: Vec::new(),
    };
    let done = make(&job, &shared).expect("it ran");
    assert_eq!(done.end.failed, []);
    s.collections = s.collections.without_folders(&done.gone);
    done.end.moved
}

/// The side that paused listens on another port now, which the other is
/// told, as the search on a real network does.
fn reached_again(a: &mut Side, b: &mut Side) {
    // The node that paused has stopped before the next one starts.
    run_until(a, b, |a, b| {
        a.host.listen_port().is_some() && b.host.listen_port().is_some()
    });
    tell(a, b);
    tell(b, a);
}

/// `other` learns where `s` listens.
fn tell(s: &Side, other: &mut Side) {
    let port = s.host.listen_port().expect("it listens");
    let (id, address) = (s.id().to_string(), format!("127.0.0.1:{port}"));
    other.settings = other.settings.with_address(&id, &address).expect("listed");
}

/// Both go on for a while: nothing is lost, gone, asked about or put aside on
/// either.
fn nothing_left(a: &mut Side, b: &mut Side, when: &str) {
    reached_again(a, b);
    // An edit of either comes to the other: they do go on together.
    for (uid, way) in [("u2", 0), ("u3", 1)] {
        let (from, to): (&Side, &str) = if way == 0 { (a, "b") } else { (b, "a") };
        let title = format!("{uid} {when}");
        let set = "UPDATE tracks SET title = ?1 WHERE uid = ?2";
        let mut lib = from.lib.lock().expect("lock");
        let edited = lib.sync_connection().execute(set, [&title, uid]);
        assert_eq!(edited.expect("edited"), 1);
        drop(lib);
        until(a, b, &format!("{when}: an edit came to {to}"), |a, b| {
            let other = if way == 0 { b } else { a };
            other.titles().contains(&title)
        });
    }
    for_a_while(a, b, 5);
    let shared = |s: &Side| s.collections.index_of("Ingrid").expect("shared");
    let id = a.collections.list()[shared(a)].id.clone();
    let holds = |s: &Side| held_by(s).get(&id).map(|h| h.tracks) == Some(3);
    until(a, b, when, |a, b| holds(a) && holds(b));
    for (name, s) in [("a", &*a), ("b", &*b)] {
        for uid in TRACKS {
            assert!(
                Path::new(&path_of(s, uid)).is_file(),
                "{when}: {name} lost {uid}"
            );
        }
        assert_eq!(trash_of(s).1.len(), 0, "{when}: {name}'s trash");
        let state = fades_syncdata::leaving::Leaving::read(&s.host.leaving_file().expect("a file"));
        assert!(
            state.said().is_empty(),
            "{when}: {name} says {:?}",
            state.said()
        );
        assert!(state.asks().is_empty(), "{when}: {name} asks");
        assert!(
            state.kept.is_empty(),
            "{when}: {name} keeps {:?}",
            state.kept
        );
    }
}

/// The side in `home` of which the files move, and the other one.
fn moves_there_and_back(mover: &mut Side, other: &mut Side, home: &str) {
    let at_first = (paths(mover), paths(other));
    let m = begun(mover, home);
    let in_new = |s: &Side, uid: &str| has_in(s, uid, "New");
    // While it runs sharing rests there; the other device goes on alone.
    let alone = Instant::now();
    while alone.elapsed() < Duration::from_secs(2) {
        other.tick();
        std::thread::sleep(Duration::from_millis(50));
    }
    // One goes; the others are held, and sharing comes back halfway.
    let held = [path_of(mover, "u2"), path_of(mover, "u3")];
    assert_eq!(run(mover, &m, Way::There, &held), 1);
    assert!(in_new(mover, "u1") && !in_new(mover, "u2"));
    nothing_left(mover, other, "stopped halfway");
    rest(mover);
    assert_eq!(run(mover, &m, Way::There, &[]), 3);
    assert!(TRACKS.iter().all(|u| in_new(mover, u)));
    nothing_left(mover, other, "moved");
    // Back again, that too in two parts.
    rest(mover);
    run(mover, &m, Way::Back, &[path_of(mover, "u1")]);
    nothing_left(mover, other, "half undone");
    rest(mover);
    run(mover, &m, Way::Back, &[]);
    let undone = root_before(&m.settings);
    mover.host.use_root(undone.storage_root.as_deref());
    nothing_left(mover, other, "undone");
    assert_eq!((paths(mover), paths(other)), at_first);
}

#[test]
fn files_that_move_on_the_device_that_shares_them_leave_nowhere() {
    let (mut a, mut b) = sharing();
    moves_there_and_back(&mut a, &mut b, "music");
    // A track that does leave still goes: the state follows the files.
    let m = begun(&mut a, "music");
    run(&mut a, &m, Way::There, &[]);
    nothing_left(&mut a, &mut b, "moved again");
    delete(&a, &["u1".to_owned()]);
    until(&mut a, &mut b, "a real removal goes on", |_, b| {
        path_of(b, "u1").is_empty() && trash_of(b).1.len() == 1
    });
}

#[test]
fn files_that_move_on_the_device_that_received_them_leave_nowhere() {
    let (mut a, mut b) = sharing();
    moves_there_and_back(&mut b, &mut a, "Shared");
    let m = begun(&mut b, "Shared");
    run(&mut b, &m, Way::There, &[]);
    nothing_left(&mut b, &mut a, "moved again");
    // What arrives now goes into the music folder, under its artist.
    a.add_file_track("Ingrid", "u4", "Four");
    a.host.sync_now();
    until(&mut a, &mut b, "a new one came", |_, b| {
        has_in(b, "u4", "New") && has_in(b, "u4", "Ingrid")
    });
}
