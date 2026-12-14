//! Sharing end to end over loopback: two people's devices, each with its own
//! folder and library, sharing in both directions: asked on arrival, then
//! Read and write.

use super::*;
use crate::sync_host::guests::Access;

/// The track Sam brings (identities are 32 hex digits).
const NEW: &str = "0123456789abcdef0123456789abcdef";

pub(super) fn query(side: &Side, sql: &str) -> Vec<String> {
    let mut lib = side.lib.lock().expect("lock");
    let Ok(mut stmt) = lib.sync_connection().prepare(sql) else {
        return Vec::new();
    };
    stmt.query_map([], |r| r.get::<_, String>(0))
        .expect("query")
        .map(|t| t.expect("row"))
        .collect()
}

/// The titles in the playlist `name`, in order.
pub(super) fn entries(side: &Side, name: &str) -> Vec<String> {
    query(
        side,
        &format!(
            "SELECT t.title FROM playlist_entries e JOIN nodes n ON n.id = e.node_id \
             JOIN tracks t ON t.id = e.track_id WHERE n.name = '{name}' ORDER BY e.position"
        ),
    )
}

fn path_of(side: &Side, uid: &str) -> String {
    query(
        side,
        &format!("SELECT path FROM tracks WHERE uid = '{uid}'"),
    )
    .concat()
}

/// Makes a playlist of `tracks` and gives its sync key.
pub(super) fn playlist(side: &Side, name: &str, tracks: &[i64]) -> String {
    let mut lib = side.lib.lock().expect("lock");
    let list = lib
        .create_node(None, fades_library::NodeKind::Playlist, name, None)
        .expect("list");
    lib.add_to_playlist(list, tracks).expect("add");
    let catalog = fades_syncdata::scope_db::catalog(&mut lib).expect("catalog");
    let found = catalog.lists.values().find(|l| l.name == name);
    found.expect("key").key.clone()
}

/// What `side` is asked about now.
pub(super) fn question_of(side: &Side) -> Option<String> {
    let offer = side.host.offer(&side.settings)?;
    Some(format!("{} shares {}", offer.from, offer.name))
}

pub(super) fn answer(side: &mut Side, yes: bool) {
    let o = side.host.offer(&side.settings).expect("a question");
    side.settings = side.settings.with_answer(&o.host, &o.list, o.since, yes);
}

/// The audio files `side` received in shares.
fn share_audio(side: &Side) -> usize {
    let Ok(dirs) = std::fs::read_dir(side.dir.path().join("audio")) else {
        return 0;
    };
    dirs.flatten()
        .filter_map(|d| std::fs::read_dir(d.path()).ok())
        .map(|uids| uids.flatten().filter(|u| u.path().is_dir()).count())
        .sum()
}

/// Ticks both sides until `done` holds, saying yes to any question of the
/// host (counted).
fn drive(
    a: &mut Side,
    b: &mut Side,
    what: &str,
    mut done: impl FnMut(&mut Side, &mut Side) -> bool,
) -> usize {
    let start = Instant::now();
    let mut asked = 0;
    while !done(a, b) {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "{what}: host {:?} {:?}, guest {:?}",
            query(a, "SELECT name FROM nodes"),
            a.host.view_plan(),
            query(b, "SELECT name FROM nodes"),
        );
        if a.host.view_plan().is_some_and(|p| p.friend.is_some()) {
            asked += 1;
            a.host.confirm();
        }
        a.tick();
        b.tick();
        std::thread::sleep(Duration::from_millis(50));
    }
    asked
}

#[test]
fn sharing_both_ways_between_two_people() {
    let (mut a, mut b) = (side("Ana"), side("Sam"));
    let (a_id, b_id) = (a.id(), b.id());
    for s in [&mut a, &mut b] {
        s.collections =
            crate::collections::Collections::from_folders(vec![s.dir.path().join("music")]);
    }
    let one = a.add_file_track("home", "u1", "One");
    let two = a.add_file_track("home", "u2", "Two");
    a.add_file_track("home", "u3", "Private");
    let key = playlist(&a, "P1", &[one, two]);
    let guest = b_id.to_string();
    a.settings = a
        .settings
        .with_guest_accepted(b_id, "Sam", a_id)
        .expect("guest")
        .with_share(&guest, &key)
        .with_access(&guest, &key, Access::ReadWrite);
    a.tick();
    let port = a.host.listen_port().expect("a listens");
    b.settings = b
        .settings
        .with_guest_accepted(a_id, "Ana", b_id)
        .expect("host");
    b.settings.guests[0].address = format!("127.0.0.1:{port}");

    drive(&mut a, &mut b, "the offer arrives", |_, b| {
        question_of(b).is_some()
    });
    assert_eq!(question_of(&b).as_deref(), Some("Ana shares P1"));
    let start = Instant::now();
    drive(&mut a, &mut b, "waiting", |_, _| {
        start.elapsed() > Duration::from_secs(8)
    });
    assert!(b.list_names().is_empty() && b.titles().is_empty(), "no yes");
    assert_eq!(share_audio(&b), 0, "no audio before a yes");
    let received = b.dir.path().join("share-in").join(a_id.short_text());
    assert!(received.join("share.json").is_file());
    assert!(!received.join("records").exists(), "only the offer came");
    answer(&mut b, true);

    drive(&mut a, &mut b, "the share arrives", |_, b| {
        entries(b, "P1") == ["One", "Two"] && !path_of(b, "u2").starts_with("fades-sync:")
    });
    // Filed under Ana in Sam's received folder, where Ana keeps them.
    // (Sam's one collection has one folder, `music`: it takes it.)
    let at_sam = b.dir.path().join("music").join("Ana").join("home");
    drive(&mut a, &mut b, "the share is placed", |_, b| {
        path_of(b, "u2") == at_sam.join("u2.mp3").to_string_lossy()
    });
    assert!(at_sam.join("u1.mp3").is_file());

    // The other way round: Sam shares a playlist of his own with Ana.
    let sams = b.add_file_track("own", "s1", "Sample");
    let sams = playlist(&b, "Sams", &[sams]);
    let host = a_id.to_string();
    b.settings = b.settings.with_share(&host, &sams);
    drive(&mut a, &mut b, "Ana is asked", |a, _| {
        question_of(a).is_some()
    });
    assert_eq!(question_of(&a).as_deref(), Some("Sam shares Sams"));
    assert_eq!(entries(&a, "Sams"), Vec::<String>::new());
    answer(&mut a, true);
    drive(&mut a, &mut b, "it arrives at Ana", |a, _| {
        entries(a, "Sams") == ["Sample"] && !path_of(a, "s1").starts_with("fades-sync:")
    });

    // Sam renames it, adds a track of his own and takes "One" out.
    let mine = b.add_file_track("own", NEW, "Mine");
    {
        let mut lib = b.lib.lock().expect("lock");
        let list = lib.nodes().expect("nodes");
        let list = list.iter().find(|n| n.name == "P1").expect("P1").id;
        lib.add_to_playlist(list, &[mine]).expect("add");
        lib.remove_from_playlist(list, 0).expect("remove");
        lib.rename_node(list, "Friday").expect("rename");
    }
    b.host.sync_now();
    let asked = drive(&mut a, &mut b, "it comes back", |a, _| {
        entries(a, "Friday") == ["Two", "Mine"]
            && !path_of(a, NEW).is_empty()
            && !path_of(a, NEW).starts_with("fades-sync:")
    });
    assert_eq!(asked, 0, "a handful of removals is not asked");
    // What Sam brought is filed under Sam, where Sam keeps it.
    let brought = a
        .dir
        .path()
        .join("music")
        .join("Sam")
        .join("own")
        .join(format!("{NEW}.mp3"));
    drive(&mut a, &mut b, "what Sam brought is placed", |a, _| {
        path_of(a, NEW) == brought.to_string_lossy()
    });
    assert!(a.dir.path().join("music/home/u1.mp3").is_file(), "kept");
    assert!(!path_of(&a, "u1").is_empty(), "the track stays");
    assert_eq!(entries(&b, "Friday"), ["Two", "Mine"]);
    // Nothing of the host's other tracks went to Sam.
    assert_eq!(path_of(&b, "u3"), "");

    // Lowered to Read only: Sam's list goes back to being locked, and
    // nothing of his is taken any more.
    a.settings = a.settings.with_access(&guest, &key, Access::Read);
    drive(&mut a, &mut b, "locked again", |_, b| {
        query(b, "SELECT access FROM sync_share_in") == ["read"]
    });
    let mut lib = b.lib.lock().expect("lock");
    let nodes = lib.nodes().expect("nodes");
    let list = nodes.iter().find(|n| n.name == "Friday").expect("list").id;
    assert!(lib.rename_node(list, "Mine now").is_err(), "locked");
    drop(lib);
    assert_eq!(entries(&a, "Friday"), ["Two", "Mine"]);

    declined_then_shared_anew(&mut a, &mut b);
}

/// A no is remembered; unshared and shared anew, Sam is asked again.
fn declined_then_shared_anew(a: &mut Side, b: &mut Side) {
    let guest = b.id().to_string();
    let three = a.add_file_track("home", "u4", "Four");
    let later = playlist(a, "Later", &[three]);
    a.settings = a.settings.with_share(&guest, &later);
    drive(a, b, "asked about the second", |_, b| {
        question_of(b).is_some()
    });
    assert_eq!(question_of(b).as_deref(), Some("Ana shares Later"));
    answer(b, false);
    a.host.sync_now();
    let start = Instant::now();
    drive(a, b, "declined", |_, _| {
        start.elapsed() > Duration::from_secs(8)
    });
    assert_eq!(question_of(b), None);
    assert!(!b.list_names().contains(&"Later".to_owned()));
    assert_eq!(path_of(b, "u4"), "");
    a.settings = a.settings.without_share(&guest, &later);
    drive(a, b, "the no is forgotten", |_, b| {
        b.settings.guests[0].answers.len() == 1
    });
    std::thread::sleep(Duration::from_millis(2));
    a.settings = a.settings.with_share(&guest, &later);
    drive(a, b, "asked anew", |_, b| question_of(b).is_some());
}
