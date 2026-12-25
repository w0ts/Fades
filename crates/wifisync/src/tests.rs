//! Loopback tests: a real server and client over TLS on 127.0.0.1, between
//! two in-memory libraries with synthetic data only.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fades_library::remote::Table;
use fades_library::{CuePoint, FileFacts, Library, NodeKind};

use crate::client::{Client, Peer, PullOptions};
use crate::identity::Identity;
use crate::pairing::PairingPayload;
use crate::pins::Pins;
use crate::server::{Server, ServerOptions};
use crate::stop::StopFlag;
use crate::{Error, Fingerprint};

mod audio;
mod items;
mod offers;

const TRACKS: usize = 3000;
const LISTS: usize = 20;
const PER_LIST: usize = 100;

/// A desktop library of synthetic tracks (paths that do not exist), each
/// with an identity, one or two cues, and some playlists.
fn desktop(tracks: usize) -> (Library, usize, usize, usize) {
    let mut lib = Library::open_in_memory().unwrap();
    let files = (0..tracks)
        .map(|i| {
            (
                PathBuf::from(format!(
                    "/private-music/Synthetic Artist {i} - Synthetic Title {i}.flac"
                )),
                FileFacts::default(),
            )
        })
        .collect();
    let ids: Vec<i64> = lib
        .add_read_files(files)
        .unwrap()
        .into_iter()
        .flatten()
        .collect();
    let mut cues = 0;
    for (n, &id) in ids.iter().enumerate() {
        let uid = fades_library::storage::hash_text([u32::try_from(n).unwrap(), 7, 8, 9]);
        assert!(lib.set_track_uid(id, &uid).unwrap());
        lib.set_rating(id, u8::try_from(n % 6).unwrap()).unwrap();
        let wanted = 1 + n % 2;
        let list: Vec<CuePoint> = (0..wanted)
            .map(|h| CuePoint {
                kind: CuePoint::LOAD,
                name: format!("Cue {h}"),
                start_s: 10.0 + f64::from(u32::try_from(h).unwrap()),
                len_s: 0.0,
                hotcue: u8::try_from(h).ok(),
                display_order: 0,
                repeats: -1,
                color: None,
            })
            .collect();
        lib.save_cues(id, &list).unwrap();
        cues += wanted;
    }
    let folder = lib
        .create_node(None, NodeKind::Folder, "Sets", None)
        .unwrap();
    let mut entries = 0;
    for l in 0..LISTS {
        let node = lib
            .create_node(Some(folder), NodeKind::Playlist, &format!("List {l}"), None)
            .unwrap();
        let members: Vec<i64> = ids.iter().skip(l * 7).take(PER_LIST).copied().collect();
        entries += members.len();
        lib.add_to_playlist(node, &members).unwrap();
    }
    (lib, tracks, cues, entries)
}

fn tablet() -> Library {
    Library::open_in_memory().unwrap()
}

struct Rig {
    server: Server,
    server_pins: Pins,
    host_identity: Identity,
}

fn start(lib: Library) -> Rig {
    start_with(lib, Identity::generate().unwrap(), Pins::new())
}

fn start_with(lib: Library, identity: Identity, pins: Pins) -> Rig {
    let options = ServerOptions {
        name: "Studio Mac".into(),
        bind: SocketAddr::from(([127, 0, 0, 1], 0)),
        idle: Duration::from_secs(5),
        ..ServerOptions::default()
    };
    let server = Server::start(
        identity.clone(),
        pins.clone(),
        Arc::new(Mutex::new(lib)),
        options,
        StopFlag::new(),
    )
    .unwrap();
    Rig {
        server,
        server_pins: pins,
        host_identity: identity,
    }
}

fn new_client(pins: Pins) -> Client {
    Client::new(
        Identity::generate().unwrap(),
        pins,
        "My iPad",
        StopFlag::new(),
    )
}

fn peer_of(rig: &Rig, port: u16) -> Peer {
    Peer {
        host: "127.0.0.1".into(),
        port,
        fingerprint: rig.host_identity.fingerprint(),
    }
}

fn payload(rig: &Rig) -> PairingPayload {
    rig.server.offer_pairing("127.0.0.1")
}

fn quick() -> PullOptions {
    PullOptions {
        retry_delay: Duration::from_millis(20),
        ..PullOptions::default()
    }
}

#[test]
fn pairing_succeeds_and_both_sides_pin_each_other() {
    let rig = start(desktop(10).0);
    let client = new_client(Pins::new());
    let paired = client.pair(&payload(&rig)).unwrap();
    assert_eq!(paired.name, "Studio Mac");
    assert_eq!(paired.fingerprint, rig.server.fingerprint());
    assert!(client.pins().contains(&rig.server.fingerprint()));
    assert_eq!(rig.server_pins.list().len(), 1);
    assert_eq!(rig.server_pins.list()[0].1, "My iPad");
}

#[test]
fn a_wrong_secret_is_refused_and_pins_nothing() {
    let rig = start(desktop(3).0);
    let client = new_client(Pins::new());
    let mut p = payload(&rig);
    p.secret = crate::pairing::Secret::random();
    assert!(matches!(client.pair(&p), Err(Error::Refused(_))));
    assert_eq!(client.pins().list(), Vec::new());
    assert_eq!(rig.server_pins.list(), Vec::new());
}

#[test]
fn the_secret_works_once() {
    let rig = start(desktop(3).0);
    let p = payload(&rig);
    new_client(Pins::new()).pair(&p).unwrap();
    // The same QR code again, from another tablet.
    let second = new_client(Pins::new());
    assert!(matches!(second.pair(&p), Err(Error::Refused(_))));
    assert_eq!(rig.server_pins.list().len(), 1);
}

#[test]
fn three_wrong_tries_close_the_pairing_even_for_the_right_secret() {
    let rig = start(desktop(3).0);
    let good = payload(&rig);
    for _ in 0..3 {
        let mut bad = good.clone();
        bad.secret = crate::pairing::Secret::random();
        assert!(new_client(Pins::new()).pair(&bad).is_err());
    }
    let client = new_client(Pins::new());
    assert!(matches!(client.pair(&good), Err(Error::Refused(_))));
    assert_eq!(rig.server_pins.list(), Vec::new());
    // A new QR code (a new offer) works again.
    new_client(Pins::new()).pair(&payload(&rig)).unwrap();
}

#[test]
fn a_qr_with_the_wrong_fingerprint_is_a_man_in_the_middle_and_is_refused() {
    let rig = start(desktop(3).0);
    let client = new_client(Pins::new());
    let mut p = payload(&rig);
    p.fingerprint = Fingerprint::from_bytes([0x42; 32]);
    let err = client.pair(&p).unwrap_err();
    assert!(matches!(err, Error::Tls(_)), "got {err:?}");
    assert_eq!(rig.server_pins.list(), Vec::new());
}

#[test]
fn a_pinned_device_reconnects_without_a_secret_and_an_unpinned_one_is_refused() {
    let mut mac = desktop(20).0;
    for id in mac
        .tracks()
        .unwrap()
        .iter()
        .map(|t| t.id)
        .collect::<Vec<_>>()
    {
        mac.track_uid(id).unwrap();
    }
    let rig = start(mac);
    let port = rig.server.addr().port();
    let client = new_client(Pins::new());
    client.pair(&payload(&rig)).unwrap();

    // Later, no secret: the pins are enough.
    let mut pad = tablet();
    let report = client
        .pull(&peer_of(&rig, port), &mut pad, &quick())
        .unwrap();
    assert_eq!(report.stored["tracks"], 20);

    // A stranger with the right address and fingerprint but no pairing.
    let stranger = new_client(Pins::new());
    stranger.pins().add(rig.server.fingerprint(), "Studio Mac");
    let err = stranger
        .pull(&peer_of(&rig, port), &mut tablet(), &quick())
        .unwrap_err();
    assert!(matches!(err, Error::Unpaired), "got {err:?}");

    // "Forget this device" on the desktop: the tablet is refused again.
    let tablet_fp = rig.server_pins.list()[0].0;
    assert!(rig.server_pins.forget(&tablet_fp));
    let err = client
        .pull(&peer_of(&rig, port), &mut tablet(), &quick())
        .unwrap_err();
    assert!(matches!(err, Error::Unpaired), "got {err:?}");

    // "Forget this device" on the tablet: it will not connect at all.
    assert!(client.forget(&rig.server.fingerprint()));
    let err = client
        .pull(&peer_of(&rig, port), &mut tablet(), &quick())
        .unwrap_err();
    assert!(matches!(err, Error::Unpaired));
}

#[test]
fn a_changed_desktop_certificate_is_refused_by_the_pin() {
    let rig = start(desktop(3).0);
    let client = new_client(Pins::new());
    client.pair(&payload(&rig)).unwrap();
    // Another desktop (new key) answers at the address the tablet knows.
    let impostor = start(desktop(3).0);
    let peer = Peer {
        host: "127.0.0.1".into(),
        port: impostor.server.addr().port(),
        fingerprint: rig.server.fingerprint(),
    };
    let err = client.pull(&peer, &mut tablet(), &quick()).unwrap_err();
    assert!(matches!(err, Error::Tls(_)), "got {err:?}");
}

#[test]
fn a_full_loopback_pull_of_thousands_of_rows_matches_the_desktop() {
    let (mac, tracks, cues, entries) = desktop(TRACKS);
    let rig = start(mac);
    let port = rig.server.addr().port();
    let client = new_client(Pins::new());
    client.pair(&payload(&rig)).unwrap();

    // The tablet already has two of the same files (same uid).
    let mut pad = tablet();
    let owned: Vec<i64> = pad
        .add_read_files(vec![
            (PathBuf::from("/pad/one.flac"), FileFacts::default()),
            (PathBuf::from("/pad/two.flac"), FileFacts::default()),
        ])
        .unwrap()
        .into_iter()
        .flatten()
        .collect();
    for (id, n) in owned.iter().zip([5u32, 6]) {
        pad.set_track_uid(*id, &fades_library::storage::hash_text([n, 7, 8, 9]))
            .unwrap();
    }

    let started = std::time::Instant::now();
    let report = client
        .pull(&peer_of(&rig, port), &mut pad, &quick())
        .unwrap();
    eprintln!(
        "pull of {tracks} tracks, {cues} cues, {entries} entries: {:?}, {report:?}",
        started.elapsed()
    );
    assert_eq!(report.attempts, 1);
    assert_eq!(report.stored["tracks"], tracks);
    assert_eq!(report.stored["cues"], cues);
    assert_eq!(report.stored["playlists"], LISTS + 1);
    assert_eq!(report.stored["entries"], entries);
    assert_eq!(report.skipped, 0);
    assert!(report.batches >= tracks / 300);

    let device = report.device;
    assert_eq!(pad.remote_complete(&device).unwrap(), Some(true));
    assert_eq!(pad.remote_match_counts(&device).unwrap(), (2, tracks));
    let listing = pad.remote_tracks(&device, 0, tracks + 10).unwrap();
    assert_eq!(listing.len(), tracks);
    assert_eq!(listing.iter().filter(|l| l.local_id.is_some()).count(), 2);
    // Nothing local was touched.
    assert_eq!(pad.tracks().unwrap().len(), 2);
    assert_eq!(pad.cues(owned[0]).unwrap(), Vec::new());
    // A track's cues and a playlist arrived whole.
    let one = listing
        .iter()
        .find(|l| l.track.rating == 3 && l.track.title.contains("Title 3"))
        .unwrap();
    assert_eq!(pad.remote_cues(&device, &one.track.uid).unwrap().len(), 2);
    let nodes = pad.remote_playlists(&device).unwrap();
    let list0 = nodes.iter().find(|n| n.name == "List 0").unwrap();
    assert_eq!(
        pad.remote_playlist_uids(&device, &list0.key).unwrap().len(),
        PER_LIST
    );
}

/// Forwards bytes from the server to the client for each connection, and
/// cuts the first connection after `cut_after` bytes.
fn cutting_proxy(to: SocketAddr, cut_after: usize) -> (u16, StopFlag) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = StopFlag::new();
    let flag = stop.clone();
    std::thread::spawn(move || {
        let mut first = true;
        while !flag.is_stopped() {
            let Ok((client, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            let limit = if std::mem::take(&mut first) {
                cut_after
            } else {
                usize::MAX
            };
            let server = TcpStream::connect(to).unwrap();
            client.set_nonblocking(false).unwrap();
            let (mut c_read, mut s_write) =
                (client.try_clone().unwrap(), server.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut c_read, &mut s_write);
            });
            std::thread::spawn(move || {
                let (mut s_read, mut c_write) = (server, client);
                let mut sent = 0;
                let mut buf = [0u8; 4096];
                while let Ok(n) = s_read.read(&mut buf) {
                    if n == 0 || sent + n > limit {
                        break;
                    }
                    if c_write.write_all(&buf[..n]).is_err() {
                        break;
                    }
                    sent += n;
                }
                let _ = c_write.shutdown(std::net::Shutdown::Both);
                let _ = s_read.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    (port, stop)
}

#[test]
fn a_cut_connection_resumes_from_the_cursors_without_duplicates() {
    let (mac, tracks, cues, entries) = desktop(TRACKS);
    let rig = start(mac);
    let client = new_client(Pins::new());
    client.pair(&payload(&rig)).unwrap();

    // The first connection dies after 40 KB, in the middle of the tracks.
    let (proxy_port, proxy_stop) = cutting_proxy(rig.server.addr(), 40_000);
    let mut pad = tablet();
    let report = client
        .pull(&peer_of(&rig, proxy_port), &mut pad, &quick())
        .unwrap();
    proxy_stop.stop();

    assert!(
        report.attempts >= 2,
        "the first connection should have been cut: {report:?}"
    );
    // Cues have no key: a resume from the beginning would have doubled them.
    assert_eq!(report.stored["tracks"], tracks);
    assert_eq!(report.stored["cues"], cues);
    assert_eq!(report.stored["entries"], entries);
    assert_eq!(pad.remote_match_counts(&report.device).unwrap().1, tracks);
    let all: usize = pad
        .remote_tracks(&report.device, 0, tracks + 1)
        .unwrap()
        .iter()
        .map(|l| pad.remote_cues(&report.device, &l.track.uid).unwrap().len())
        .sum();
    assert_eq!(all, cues);
    assert_eq!(pad.remote_complete(&report.device).unwrap(), Some(true));
}

#[test]
fn a_pull_with_no_retries_fails_on_a_cut_and_an_incomplete_pull_resumes_later() {
    let (mac, tracks, _, _) = desktop(TRACKS);
    let rig = start(mac);
    let client = new_client(Pins::new());
    client.pair(&payload(&rig)).unwrap();
    let (proxy_port, proxy_stop) = cutting_proxy(rig.server.addr(), 40_000);
    let mut pad = tablet();
    let none = PullOptions {
        retries: 0,
        ..quick()
    };
    let err = client
        .pull(&peer_of(&rig, proxy_port), &mut pad, &none)
        .unwrap_err();
    proxy_stop.stop();
    assert!(err.is_retryable(), "got {err:?}");
    let device = rig.server.fingerprint().to_hex();
    assert_eq!(pad.remote_complete(&device).unwrap(), Some(false));
    let partial = pad.remote_match_counts(&device).unwrap().1;
    assert!(partial > 0 && partial < tracks, "partial = {partial}");

    // Later (the app was closed in between): continue from the cursors.
    let resume = PullOptions {
        resume_incomplete: true,
        ..quick()
    };
    let report = client
        .pull(&peer_of(&rig, rig.server.addr().port()), &mut pad, &resume)
        .unwrap();
    assert_eq!(pad.remote_match_counts(&device).unwrap().1, tracks);
    assert_eq!(report.stored["tracks"] + partial, tracks);
}

#[test]
fn what_leaves_the_desktop_never_holds_a_path() {
    let (mac, _, _, _) = desktop(50);
    for table in Table::ALL {
        let mut cursor = 0;
        loop {
            let batch = mac.export_batch(table, cursor, 20).unwrap();
            if batch.rows.is_empty() {
                break;
            }
            let text = serde_json::to_string(&batch.rows).unwrap();
            assert!(
                !text.contains("private-music")
                    && !text.contains(".flac")
                    && !text.contains("path"),
                "{table:?} leaks a path"
            );
            cursor = batch.next;
        }
    }
}

/// A server whose gate follows `busy`.
fn start_gated(lib: Library, busy: &Arc<std::sync::atomic::AtomicBool>) -> Rig {
    let flag = Arc::clone(busy);
    start_with_gate(lib, move || flag.load(std::sync::atomic::Ordering::SeqCst))
}

/// A server that asks `busy` at the start of a pull and before each batch.
fn start_with_gate(lib: Library, busy: impl Fn() -> bool + Send + Sync + 'static) -> Rig {
    let identity = Identity::generate().unwrap();
    let pins = Pins::new();
    let options = ServerOptions {
        name: "Studio Mac".into(),
        bind: SocketAddr::from(([127, 0, 0, 1], 0)),
        idle: Duration::from_secs(5),
        gate: Some(crate::Gate::new(move || {
            busy().then(|| "A deck is playing.".to_string())
        })),
        ..ServerOptions::default()
    };
    let server = Server::start(
        identity.clone(),
        pins.clone(),
        Arc::new(Mutex::new(lib)),
        options,
        StopFlag::new(),
    )
    .unwrap();
    Rig {
        server,
        server_pins: pins,
        host_identity: identity,
    }
}

#[test]
fn a_playing_deck_refuses_the_pull_and_the_stats_say_so() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (mut mac, ..) = desktop(30);
    for id in mac
        .tracks()
        .unwrap()
        .iter()
        .map(|t| t.id)
        .collect::<Vec<_>>()
    {
        mac.track_uid(id).unwrap();
    }
    let busy = Arc::new(AtomicBool::new(true));
    let rig = start_gated(mac, &busy);
    let port = rig.server.addr().port();
    let client = new_client(Pins::new());
    client.pair(&payload(&rig)).unwrap();
    assert_eq!(rig.server.stats().pairings, 1);

    let mut pad = tablet();
    let err = client
        .pull(&peer_of(&rig, port), &mut pad, &quick())
        .unwrap_err();
    assert!(
        matches!(&err, Error::Busy(m) if m == "A deck is playing."),
        "got {err:?}"
    );
    assert_eq!(rig.server.stats().pulls_refused, 1);
    assert_eq!(rig.server.stats().pulls_served, 0);
    assert_eq!(pad.remote_match_counts("none").unwrap(), (0, 0));

    // The set is over: the same tablet pulls.
    busy.store(false, Ordering::SeqCst);
    let report = client
        .pull(&peer_of(&rig, port), &mut pad, &quick())
        .unwrap();
    assert_eq!(report.stored["tracks"], 30);
    let stats = rig.server.stats();
    assert_eq!(stats.pulls_served, 1);
    assert_eq!(stats.last_pull.unwrap().1, "My iPad");
}

#[test]
fn a_deck_started_in_the_middle_ends_the_pull_with_the_busy_error() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (mut mac, ..) = desktop(600);
    for id in mac
        .tracks()
        .unwrap()
        .iter()
        .map(|t| t.id)
        .collect::<Vec<_>>()
    {
        mac.track_uid(id).unwrap();
    }
    // The deck starts once the server has asked three times: counted there, as
    // on a busy machine it has sent every batch before the client reads two.
    let asked = AtomicUsize::new(0);
    let rig = start_with_gate(mac, move || asked.fetch_add(1, Ordering::SeqCst) >= 3);
    let port = rig.server.addr().port();
    let client = new_client(Pins::new());
    client.pair(&payload(&rig)).unwrap();
    let options = PullOptions {
        batch: 100,
        ..quick()
    };
    let mut pad = tablet();
    let err = client
        .pull(&peer_of(&rig, port), &mut pad, &options)
        .unwrap_err();
    assert!(matches!(err, Error::Busy(_)), "got {err:?}");
    // What came stays, marked incomplete: a later pull resumes or restarts.
    assert_eq!(
        pad.remote_complete(&rig.host_identity.fingerprint().to_hex())
            .unwrap(),
        Some(false)
    );
}

#[test]
fn progress_is_told_after_every_batch_with_rows_per_table() {
    use std::sync::Mutex as Lock;
    let (mut mac, ..) = desktop(250);
    for id in mac
        .tracks()
        .unwrap()
        .iter()
        .map(|t| t.id)
        .collect::<Vec<_>>()
    {
        mac.track_uid(id).unwrap();
    }
    let rig = start(mac);
    let port = rig.server.addr().port();
    let client = new_client(Pins::new());
    client.pair(&payload(&rig)).unwrap();
    let seen = Arc::new(Lock::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let options = PullOptions {
        batch: 100,
        progress: crate::ProgressFn::new(move |p| sink.lock().unwrap().push(p.clone())),
        ..quick()
    };
    let report = client
        .pull(&peer_of(&rig, port), &mut tablet(), &options)
        .unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), report.batches);
    let tracks: Vec<usize> = seen
        .iter()
        .filter(|p| p.table == "tracks")
        .map(|p| p.table_rows)
        .collect();
    assert_eq!(tracks, vec![100, 200, 250]);
    assert_eq!(
        seen.last().unwrap().total_rows,
        report.stored.values().sum::<usize>()
    );
    assert!(seen.windows(2).all(|w| w[0].total_rows < w[1].total_rows));
}

#[test]
fn smart_lists_arrive_as_lists_with_their_members() {
    let (mut mac, ..) = desktop(40);
    for id in mac
        .tracks()
        .unwrap()
        .iter()
        .map(|t| t.id)
        .collect::<Vec<_>>()
    {
        mac.track_uid(id).unwrap();
        mac.set_rating(id, 204).unwrap();
    }
    mac.create_node(
        None,
        fades_library::NodeKind::Smartlist,
        "Good",
        Some("$RATING >= 4"),
    )
    .unwrap();
    let rig = start(mac);
    let port = rig.server.addr().port();
    let client = new_client(Pins::new());
    client.pair(&payload(&rig)).unwrap();
    let mut pad = tablet();
    let report = client
        .pull(&peer_of(&rig, port), &mut pad, &quick())
        .unwrap();
    assert_eq!(report.stored["smart_entries"], 40);
    let device = rig.host_identity.fingerprint().to_hex();
    let nodes = pad.remote_playlists(&device).unwrap();
    let good = nodes.iter().find(|n| n.name == "Good").unwrap();
    assert_eq!(good.kind, "smartlist");
    assert_eq!(
        pad.remote_playlist_uids(&device, &good.key).unwrap().len(),
        40
    );
}

#[test]
fn the_server_stops_on_its_flag_and_frees_its_port() {
    let rig = start(desktop(3).0);
    let addr = rig.server.addr();
    rig.server.shutdown();
    assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_err());
}
