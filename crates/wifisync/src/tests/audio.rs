//! Stage 2 over loopback: a real server and client on TLS, a library of real
//! (synthetic) files in a folder of the test's own.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fades_library::{FileFacts, Library};

use super::{Rig, cutting_proxy, new_client, payload, peer_of};
use crate::Error;
use crate::audio::{
    AudioOptions, AudioProgressFn, AudioSink, CHUNK, Wanted, partial_path, valid_uid,
};
use crate::client::Client;
use crate::identity::Identity;
use crate::pins::Pins;
use crate::server::{Gate, Server, ServerOptions};
use crate::stop::StopFlag;
use crate::wire::{MAX_PAYLOAD, Message, read_message, write_message};

/// A folder of the test's own, emptied first and removed by `Scratch`'s drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "fades-wifisync-audio-{name}-{}",
            std::process::id()
        ));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// Bytes that look like nothing in particular, the same for the same seed.
fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (0..len)
        .map(|_| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as u8
        })
        .collect()
}

/// A track on the computer: its identity, file and bytes.
struct Song {
    uid: String,
    path: PathBuf,
    bytes: Vec<u8>,
}

impl Song {
    fn wanted(&self) -> Wanted {
        Wanted {
            uid: self.uid.clone(),
            size: self.bytes.len() as u64,
            label: self
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        }
    }
}

/// A library of files with these sizes, each with its identity.
fn library_of(dir: &Path, sizes: &[usize]) -> (Library, Vec<Song>) {
    let mut lib = Library::open_in_memory().unwrap();
    let mut songs = Vec::new();
    for (n, &len) in sizes.iter().enumerate() {
        let path = dir.join(format!("Artist {n} - Song {n}.flac"));
        let bytes = noise(n as u64 + 1, len);
        std::fs::write(&path, &bytes).unwrap();
        let id = lib
            .add_read_files(vec![(path.clone(), FileFacts::default())])
            .unwrap()[0]
            .unwrap();
        let uid = lib.track_uid(id).unwrap().unwrap();
        songs.push(Song { uid, path, bytes });
    }
    (lib, songs)
}

fn start_gated(lib: Library, gate: Option<Gate>) -> Rig {
    let identity = Identity::generate().unwrap();
    let pins = Pins::new();
    let options = ServerOptions {
        name: "Studio Mac".into(),
        bind: SocketAddr::from(([127, 0, 0, 1], 0)),
        idle: Duration::from_secs(10),
        gate,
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

/// A paired tablet and the folder it receives in.
fn paired_client(rig: &Rig) -> Client {
    let client = new_client(Pins::new());
    client.pair(&payload(rig)).unwrap();
    client
}

/// Takes the files as they come: remembers their bytes, and has what it was
/// told it has.
#[derive(Default)]
struct Pad {
    have: HashSet<String>,
    got: HashMap<String, Vec<u8>>,
}

impl AudioSink for Pad {
    fn have(&mut self, uid: &str) -> bool {
        self.have.contains(uid)
    }

    fn accept(&mut self, wanted: &Wanted, path: &Path) -> std::io::Result<()> {
        self.got.insert(wanted.uid.clone(), std::fs::read(path)?);
        std::fs::remove_file(path)
    }
}

struct Full;
impl AudioSink for Full {
    fn have(&mut self, _: &str) -> bool {
        false
    }
    fn accept(&mut self, _: &Wanted, _: &Path) -> std::io::Result<()> {
        Err(std::io::ErrorKind::StorageFull.into())
    }
}

fn options() -> AudioOptions {
    AudioOptions {
        retry_delay: Duration::from_millis(20),
        ..AudioOptions::default()
    }
}

#[test]
fn a_file_over_the_frame_cap_crosses_in_chunks_and_arrives_whole() {
    let dir = Scratch::new("big");
    let (lib, songs) = library_of(dir.path(), &[MAX_PAYLOAD + 17, 5_000]);
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let told = Arc::clone(&seen);
    let opts = AudioOptions {
        progress: AudioProgressFn::new(move |p| told.lock().unwrap().push(p.clone())),
        ..options()
    };
    let inbox = Scratch::new("big-in");
    let mut pad = Pad::default();
    let wanted: Vec<Wanted> = songs.iter().map(Song::wanted).collect();
    let report = client
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &wanted,
            inbox.path(),
            &mut pad,
            &opts,
        )
        .unwrap();
    assert_eq!(
        (report.received, report.skipped, report.attempts),
        (2, 0, 1)
    );
    assert_eq!(report.failed.len(), 0);
    for song in &songs {
        assert_eq!(pad.got[&song.uid], song.bytes, "{}", song.uid);
    }
    assert_eq!(
        report.bytes,
        songs.iter().map(|s| s.bytes.len() as u64).sum::<u64>()
    );
    // Nothing is left in the folder: the partial file became the final one,
    // which the pad took.
    assert_eq!(std::fs::read_dir(inbox.path()).unwrap().count(), 0);
    // Progress moved in steps of at most a chunk and ended at the total.
    let seen = seen.lock().unwrap();
    let last = seen.last().unwrap();
    assert_eq!((last.index, last.files), (1, 2));
    assert_eq!(last.bytes_done, last.bytes_total);
    let steps: Vec<u64> = seen
        .windows(2)
        .filter(|w| w[0].index == w[1].index)
        .map(|w| w[1].file_bytes - w[0].file_bytes)
        .collect();
    assert!(steps.iter().all(|s| *s <= CHUNK as u64));
    assert!(steps.len() > 8, "the big file should take several chunks");
}

#[test]
fn a_track_the_device_has_is_skipped_and_an_unknown_one_fails_alone() {
    let dir = Scratch::new("skip");
    let (lib, songs) = library_of(dir.path(), &[3_000, 4_000, 5_000]);
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let inbox = Scratch::new("skip-in");
    let mut pad = Pad::default();
    pad.have.insert(songs[0].uid.clone());
    let unknown = Wanted {
        uid: "0".repeat(32),
        size: 10,
        label: "Nobody".into(),
    };
    let wanted = vec![
        songs[0].wanted(),
        unknown,
        songs[1].wanted(),
        // Not an identity at all: a path. It never goes on the wire.
        Wanted {
            uid: "../../etc/passwd".into(),
            size: 0,
            label: "Path".into(),
        },
        songs[2].wanted(),
    ];
    let report = client
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &wanted,
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap();
    assert_eq!((report.received, report.skipped), (2, 1));
    assert_eq!(report.failed.len(), 2);
    assert_eq!(report.failed[0].label, "Nobody");
    assert_eq!(report.failed[1].label, "Path");
    assert!(!pad.got.contains_key(&songs[0].uid));
    assert_eq!(pad.got[&songs[1].uid], songs[1].bytes);
    assert_eq!(pad.got[&songs[2].uid], songs[2].bytes);
}

#[test]
fn the_desktop_serves_only_identities_of_its_library_never_a_path() {
    let dir = Scratch::new("trav");
    let (lib, songs) = library_of(dir.path(), &[2_000]);
    let secret = dir.path().join("secret.txt");
    std::fs::write(&secret, b"private").unwrap();
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let peer = peer_of(&rig, rig.server.addr().port());
    let mut session = client
        .open(&peer.host, peer.port, peer.fingerprint)
        .unwrap();
    for asked in [
        secret.to_string_lossy().into_owned(),
        "../secret.txt".to_owned(),
        songs[0].path.to_string_lossy().into_owned(),
        String::new(),
        "g".repeat(200),
    ] {
        assert!(!valid_uid(&asked) || asked.len() > 64, "{asked}");
        write_message(
            &mut session.io,
            &Message::File {
                uid: asked.clone(),
                offset: 0,
            },
        )
        .unwrap();
        match read_message(&mut session.io, &session.ctl).unwrap() {
            Message::Error { code, .. } => assert_eq!(code, "not_found", "{asked}"),
            other => panic!("{asked} was answered with {other:?}"),
        }
    }
    // The connection is still good for a real identity.
    write_message(
        &mut session.io,
        &Message::File {
            uid: songs[0].uid.clone(),
            offset: 0,
        },
    )
    .unwrap();
    assert!(matches!(
        read_message(&mut session.io, &session.ctl).unwrap(),
        Message::FileInfo {
            size: 2_000,
            offset: 0,
            ..
        }
    ));
}

#[test]
fn a_partial_file_goes_on_from_its_length() {
    let dir = Scratch::new("resume");
    let (lib, songs) = library_of(dir.path(), &[CHUNK * 2 + 123]);
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let inbox = Scratch::new("resume-in");
    let song = &songs[0];
    let have = CHUNK + 77;
    std::fs::write(partial_path(inbox.path(), &song.uid), &song.bytes[..have]).unwrap();
    let mut pad = Pad::default();
    let report = client
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &[song.wanted()],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap();
    assert_eq!(report.received, 1);
    assert_eq!(pad.got[&song.uid], song.bytes);
    assert_eq!(report.bytes, (song.bytes.len() - have) as u64);
}

#[test]
fn a_damaged_partial_file_is_thrown_away_and_the_file_comes_again_from_the_start() {
    let dir = Scratch::new("damaged");
    let (lib, songs) = library_of(dir.path(), &[CHUNK + 500]);
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let inbox = Scratch::new("damaged-in");
    let song = &songs[0];
    std::fs::write(partial_path(inbox.path(), &song.uid), vec![0xAB; 1000]).unwrap();
    let mut pad = Pad::default();
    let report = client
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &[song.wanted()],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap();
    assert_eq!((report.received, report.failed.len()), (1, 0));
    assert_eq!(pad.got[&song.uid], song.bytes);
    // The wrong try crossed the rest, then the whole file.
    assert_eq!(
        report.bytes,
        (song.bytes.len() - 1000 + song.bytes.len()) as u64
    );
}

#[test]
fn a_file_changed_on_the_computer_after_it_was_identified_is_refused() {
    let dir = Scratch::new("changed");
    let (lib, songs) = library_of(dir.path(), &[4_000]);
    let mut longer = songs[0].bytes.clone();
    longer.push(1);
    std::fs::write(&songs[0].path, longer).unwrap();
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let inbox = Scratch::new("changed-in");
    let mut pad = Pad::default();
    let report = client
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &[songs[0].wanted()],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap();
    assert_eq!(report.received, 0);
    assert_eq!(report.failed.len(), 1);
    assert!(report.failed[0].reason.contains("edited"));
    assert!(pad.got.is_empty());
    // Nothing is kept of it.
    assert_eq!(std::fs::read_dir(inbox.path()).unwrap().count(), 0);
}

/// The smallest FLAC file the tag reader accepts.
fn tiny_flac() -> Vec<u8> {
    let mut out = b"fLaC".to_vec();
    out.extend_from_slice(&[0x80, 0, 0, 34]);
    out.extend_from_slice(&4096u16.to_be_bytes());
    out.extend_from_slice(&4096u16.to_be_bytes());
    out.extend_from_slice(&[0; 6]);
    let packed: u64 = (0xAC44u64 << 44) | (1u64 << 41) | (15u64 << 36) | 0xAC44;
    out.extend_from_slice(&packed.to_be_bytes());
    out.extend_from_slice(&[0u8; 16]);
    out.extend_from_slice(&[0xff, 0xf8, 0, 0, 0, 0, 0, 0]);
    out
}

/// A library of one real FLAC file and its track.
fn tagged_song(dir: &Path) -> (Library, i64, PathBuf) {
    let path = dir.join("Tagged - Song.flac");
    std::fs::write(&path, tiny_flac()).unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let id = lib
        .add_read_files(vec![(path.clone(), FileFacts::default())])
        .unwrap()[0]
        .unwrap();
    (lib, id, path)
}

/// Writes the track's tags into its file with a new title.
fn edit_tags(lib: &mut Library, id: i64) {
    lib.set_text(id, fades_library::TextField::Title, "Edited later")
        .unwrap();
    lib.write_tags(id, fades_formats::nml::KeyNotation::OpenKey)
        .unwrap();
}

/// A track whose identity is the hash of every byte of its file, as earlier
/// versions stored it; its file is then edited. Gives that identity.
fn whole_file_song(dir: &Path) -> (Library, PathBuf, String) {
    let (mut lib, id, path) = tagged_song(dir);
    let whole =
        fades_library::storage::hash_text(fades_library::storage::file_hash(&path).unwrap());
    assert!(lib.set_track_uid(id, &whole).unwrap());
    edit_tags(&mut lib, id);
    (lib, path, whole)
}

#[test]
fn a_file_is_accepted_after_its_tags_were_edited_on_the_computer() {
    let dir = Scratch::new("edited");
    let (mut lib, id, path) = tagged_song(dir.path());
    let uid = lib.track_uid(id).unwrap().unwrap();
    // Listed with its identity, then edited: the bytes are not the ones
    // listed, the audio is.
    edit_tags(&mut lib, id);
    let bytes = std::fs::read(&path).unwrap();
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let inbox = Scratch::new("edited-in");
    let mut pad = Pad::default();
    let wanted = Wanted {
        uid: uid.clone(),
        size: bytes.len() as u64,
        label: "Tagged - Song.flac".into(),
    };
    let report = client
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &[wanted],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap();
    assert_eq!((report.received, report.failed.len()), (1, 0));
    assert_eq!(pad.got[&uid], bytes);
}

#[test]
fn an_earlier_whole_file_identity_of_an_edited_file_is_refused_as_edited() {
    let dir = Scratch::new("whole-old");
    let (lib, path, hash) = whole_file_song(dir.path());
    let size = std::fs::metadata(&path).unwrap().len();
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let inbox = Scratch::new("whole-old-in");
    let mut pad = Pad::default();
    let wanted = Wanted {
        uid: hash,
        size,
        label: "Tagged - Song.flac".into(),
    };
    let report = client
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &[wanted],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap();
    assert_eq!((report.received, report.failed.len()), (0, 1));
    assert!(report.failed[0].reason.contains("edited"));
    assert_eq!(std::fs::read_dir(inbox.path()).unwrap().count(), 0);
}

#[test]
fn an_identity_no_track_has_is_not_served() {
    // Nothing is served for an identity that is neither a track's nor an old one of it.
    let dir = Scratch::new("unknown-uid");
    let (lib, _, path) = tagged_song(dir.path());
    let size = std::fs::metadata(&path).unwrap().len();
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let inbox = Scratch::new("unknown-uid-in");
    let mut pad = Pad::default();
    let wanted = Wanted {
        uid: "0123456789abcdef0123456789abcdef".into(),
        size,
        label: "x.flac".into(),
    };
    let report = client
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &[wanted],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap();
    assert_eq!((report.received, report.failed.len()), (0, 1));
    assert!(pad.got.is_empty());
}

#[test]
fn a_cut_connection_goes_on_from_the_bytes_already_written() {
    let dir = Scratch::new("cut");
    let (lib, songs) = library_of(dir.path(), &[CHUNK * 3 + 9]);
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let (port, proxy) = cutting_proxy(rig.server.addr(), CHUNK + CHUNK / 2);
    let inbox = Scratch::new("cut-in");
    let mut pad = Pad::default();
    let report = client
        .fetch_audio(
            &peer_of(&rig, port),
            &[songs[0].wanted()],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap();
    proxy.stop();
    assert_eq!(report.received, 1);
    assert_eq!(
        report.attempts, 2,
        "the first connection should have been cut"
    );
    assert_eq!(pad.got[&songs[0].uid], songs[0].bytes);
    // Every byte crossed once: what was written before the cut was kept.
    assert_eq!(report.bytes, songs[0].bytes.len() as u64);
}

#[test]
fn a_stop_keeps_the_partial_file_and_the_next_run_finishes_it() {
    let dir = Scratch::new("stop");
    let (lib, songs) = library_of(dir.path(), &[CHUNK * 4]);
    let rig = start_gated(lib, None);
    let pins = Pins::new();
    let identity = Identity::generate().unwrap();
    let stop = StopFlag::new();
    let client = Client::new(identity.clone(), pins.clone(), "My iPad", stop.clone());
    client.pair(&payload(&rig)).unwrap();
    let inbox = Scratch::new("stop-in");
    let flag = stop.clone();
    let opts = AudioOptions {
        progress: AudioProgressFn::new(move |p| {
            if p.file_bytes >= CHUNK as u64 {
                flag.stop();
            }
        }),
        ..options()
    };
    let mut pad = Pad::default();
    let peer = peer_of(&rig, rig.server.addr().port());
    let err = client
        .fetch_audio(&peer, &[songs[0].wanted()], inbox.path(), &mut pad, &opts)
        .unwrap_err();
    assert!(matches!(err, Error::Stopped), "{err}");
    let kept = std::fs::metadata(partial_path(inbox.path(), &songs[0].uid))
        .unwrap()
        .len();
    assert!(
        kept >= CHUNK as u64 && kept < songs[0].bytes.len() as u64,
        "{kept}"
    );
    assert!(pad.got.is_empty());

    // The same device, a new run (the stop was the user's, not lasting).
    let second = Client::new(identity, pins, "My iPad", StopFlag::new());
    let report = second
        .fetch_audio(
            &peer,
            &[songs[0].wanted()],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap();
    assert_eq!(report.received, 1);
    assert_eq!(pad.got[&songs[0].uid], songs[0].bytes);
    assert_eq!(report.bytes, songs[0].bytes.len() as u64 - kept);
}

#[test]
fn a_deck_playing_refuses_the_audio_before_and_during_a_transfer() {
    // How many more times the gate says "quiet" before a deck plays: the
    // server asks it before the file and before every chunk, so the deck
    // starts at the moment the test picks, whatever the client has read.
    let dir = Scratch::new("gate");
    let (lib, songs) = library_of(dir.path(), &[CHUNK * 3]);
    let quiet = Arc::new(AtomicUsize::new(0));
    let left = Arc::clone(&quiet);
    let gate = Gate::new(move || {
        left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_err()
            .then(|| "a deck is playing".into())
    });
    let rig = start_gated(lib, Some(gate));
    let client = paired_client(&rig);
    let peer = peer_of(&rig, rig.server.addr().port());
    let inbox = Scratch::new("gate-in");
    let mut pad = Pad::default();
    let err = client
        .fetch_audio(
            &peer,
            &[songs[0].wanted()],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap_err();
    assert!(matches!(err, Error::Busy(_)), "{err}");
    assert!(pad.got.is_empty());

    // A deck that starts after the first chunk ends it, with the partial
    // kept: quiet before the file and before the first chunk, then playing.
    quiet.store(2, Ordering::SeqCst);
    let err = client
        .fetch_audio(
            &peer,
            &[songs[0].wanted()],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap_err();
    assert!(matches!(err, Error::Busy(_)), "{err}");
    assert!(partial_path(inbox.path(), &songs[0].uid).exists());
    // Stopped: the next try, when the deck is quiet, finishes it.
    quiet.store(usize::MAX, Ordering::SeqCst);
    let report = client
        .fetch_audio(
            &peer,
            &[songs[0].wanted()],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap();
    assert_eq!(report.received, 1);
    assert_eq!(pad.got[&songs[0].uid], songs[0].bytes);
}

#[test]
fn a_device_the_computer_does_not_know_gets_no_audio() {
    let dir = Scratch::new("unpaired");
    let (lib, songs) = library_of(dir.path(), &[1_000]);
    let rig = start_gated(lib, None);
    // Pinned the computer on its side only: the computer never paired it.
    let pins = Pins::new();
    pins.add(rig.server.fingerprint(), "Studio Mac");
    let client = new_client(pins);
    let inbox = Scratch::new("unpaired-in");
    let mut pad = Pad::default();
    let err = client
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &[songs[0].wanted()],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap_err();
    assert!(matches!(err, Error::Unpaired), "{err}");
    assert!(pad.got.is_empty());
    // And a computer that is not pinned at all is refused before any connection.
    let stranger = new_client(Pins::new());
    let err = stranger
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &[songs[0].wanted()],
            inbox.path(),
            &mut pad,
            &options(),
        )
        .unwrap_err();
    assert!(matches!(err, Error::Unpaired));
}

#[test]
fn a_full_disk_stops_the_transfer_without_retrying() {
    let dir = Scratch::new("full");
    let (lib, songs) = library_of(dir.path(), &[1_000]);
    let rig = start_gated(lib, None);
    let client = paired_client(&rig);
    let inbox = Scratch::new("full-in");
    let err = client
        .fetch_audio(
            &peer_of(&rig, rig.server.addr().port()),
            &[songs[0].wanted()],
            inbox.path(),
            &mut Full,
            &options(),
        )
        .unwrap_err();
    assert!(matches!(err, Error::StorageFull), "{err}");
    assert!(!Error::StorageFull.is_retryable());
}
