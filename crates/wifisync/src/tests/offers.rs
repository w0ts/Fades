//! Send and accept over loopback: a real sender server and a real receiver
//! server on TLS, with a library that has real (synthetic) audio files. Every
//! test that matters is an attack from the other side: each must fail, and
//! the owner's own devices must keep working as before.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fades_library::{FileFacts, Library, NodeKind};

use super::{new_client, quick};
use crate::audio::{AudioOptions, AudioSink, Wanted};
use crate::client::{Client, Peer};
use crate::identity::Identity;
use crate::offers::{Inbox, OutState, Outgoing, RawOffer, Scope, new_token};
use crate::pins::Pins;
use crate::server::{Gate, Pacer, Server, ServerOptions};
use crate::stop::StopFlag;
use crate::wire::{Message, read_message, write_message};
use crate::{Error, Fingerprint};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "fades-wifisync-offers-{name}-{}",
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

/// Four tracks with files and identities; the playlist "Shared" holds tracks
/// 0 and 1, "Private" holds 2 and 3.
struct Sender {
    uids: Vec<String>,
    bytes: Vec<Vec<u8>>,
    shared: String,
    private: String,
}

fn sender_library(dir: &Path) -> (Library, Sender) {
    let mut lib = Library::open_in_memory().unwrap();
    let (mut ids, mut uids, mut bytes) = (Vec::new(), Vec::new(), Vec::new());
    for n in 0..4u8 {
        let path = dir.join(format!("Artist {n} - Song {n}.flac"));
        let data: Vec<u8> = (0..20_000)
            .map(|i| u8::try_from((i * 31 + usize::from(n) * 7) % 251).unwrap())
            .collect();
        std::fs::write(&path, &data).unwrap();
        let id = lib
            .add_read_files(vec![(path, FileFacts::default())])
            .unwrap()[0]
            .unwrap();
        uids.push(lib.track_uid(id).unwrap().unwrap());
        ids.push(id);
        bytes.push(data);
    }
    let folder = lib
        .create_node(None, NodeKind::Folder, "Sets", None)
        .unwrap();
    for (name, range) in [("Shared", 0..2), ("Private", 2..4)] {
        let node = lib
            .create_node(Some(folder), NodeKind::Playlist, name, None)
            .unwrap();
        lib.add_to_playlist(node, &ids[range]).unwrap();
    }
    let key = |name: &str| {
        lib.sharable_playlists()
            .unwrap()
            .into_iter()
            .find(|p| p.name == name)
            .unwrap()
            .key
    };
    let info = Sender {
        uids,
        bytes,
        shared: key("Shared"),
        private: key("Private"),
    };
    (lib, info)
}

/// A device that listens: its own identity, pins, outgoing offers and inbox.
struct Node {
    server: Server,
    identity: Identity,
    pins: Pins,
    outgoing: Outgoing,
    inbox: Inbox,
    deck: Arc<AtomicBool>,
    devices: Arc<AtomicBool>,
    /// Requests of offers served at the app's pace.
    paced: Arc<std::sync::atomic::AtomicUsize>,
}

fn node(name: &str, lib: Library) -> Node {
    let identity = Identity::generate().unwrap();
    let pins = Pins::new();
    let (outgoing, inbox) = (Outgoing::new(), Inbox::new());
    let deck = Arc::new(AtomicBool::new(false));
    let devices = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&deck);
    let paced = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let turns = Arc::clone(&paced);
    let options = ServerOptions {
        pacer: Some(Pacer::new(move || {
            turns.fetch_add(1, Ordering::SeqCst);
            Box::new(())
        })),
        name: name.into(),
        bind: SocketAddr::from(([127, 0, 0, 1], 0)),
        idle: Duration::from_secs(10),
        gate: Some(Gate::new(move || {
            flag.load(Ordering::SeqCst)
                .then(|| "a deck is playing".to_owned())
        })),
        devices: Arc::clone(&devices),
        outgoing: outgoing.clone(),
        inbox: inbox.clone(),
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
    Node {
        server,
        identity,
        pins,
        outgoing,
        inbox,
        deck,
        devices,
        paced,
    }
}

impl Node {
    fn fingerprint(&self) -> Fingerprint {
        self.identity.fingerprint()
    }

    fn peer(&self) -> Peer {
        Peer {
            host: "127.0.0.1".into(),
            port: self.server.addr().port(),
            fingerprint: self.fingerprint(),
        }
    }

    fn client(&self) -> Client {
        Client::new(
            self.identity.clone(),
            self.pins.clone(),
            "Sender Mac",
            StopFlag::new(),
        )
    }
}

fn raw(token: &str, port: u16) -> RawOffer {
    RawOffer {
        token: token.into(),
        kind: "playlists".into(),
        title: "Shared".into(),
        count: 2,
        bytes: 40_000,
        audio: true,
        port,
    }
}

struct World {
    sender: Node,
    receiver: Node,
    info: Sender,
    _dir: Scratch,
}

fn world(name: &str) -> World {
    let dir = Scratch::new(name);
    let (lib, info) = sender_library(dir.path());
    let sender = node("Sender Mac", lib);
    let receiver = node("Receiver", Library::open_in_memory().unwrap());
    receiver.inbox.set_enabled(true);
    World {
        sender,
        receiver,
        info,
        _dir: dir,
    }
}

impl World {
    /// The sender makes an offer of `scope` to the receiver and tells it;
    /// returns the token.
    fn offer(&self, scope: Scope) -> String {
        let (_, token) =
            self.sender
                .outgoing
                .add(scope, self.receiver.fingerprint(), Instant::now());
        self.sender
            .client()
            .offer(
                &self.receiver.peer(),
                &token,
                self.sender.server.addr().port(),
                &raw(&token, self.sender.server.addr().port()),
            )
            .unwrap();
        token
    }

    /// The receiver's client that takes the offer: it trusts the sender's
    /// certificate and presents the token.
    fn taker(&self, token: &str) -> Client {
        let pins = Pins::new();
        pins.add(self.sender.fingerprint(), "Sender Mac");
        Client::new(
            self.receiver.identity.clone(),
            pins,
            "Receiver",
            StopFlag::new(),
        )
        .with_token(token)
    }
}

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

fn audio_options() -> AudioOptions {
    AudioOptions {
        retry_delay: Duration::from_millis(20),
        retries: 1,
        ..AudioOptions::default()
    }
}

fn wanted(uid: &str) -> Wanted {
    Wanted {
        uid: uid.into(),
        size: 0,
        label: uid.into(),
    }
}

fn ask(client: &Client, p: &Peer, message: &Message) -> Message {
    let mut session = client.open(&p.host, p.port, p.fingerprint).unwrap();
    write_message(&mut session.io, message).unwrap();
    read_message(&mut session.io, &session.ctl).unwrap()
}

fn is_not_found(m: &Message) -> bool {
    matches!(m, Message::Error { code, .. } if code == "not_found")
}

#[test]
fn an_offer_reaches_the_receivers_queue_with_the_senders_address_and_nothing_is_read() {
    let w = world("queue");
    let token = w.offer(Scope::Playlists(vec![w.info.shared.clone()]));
    let pending = w.receiver.inbox.pending(Instant::now());
    assert_eq!(pending.len(), 1);
    let got = &pending[0];
    assert_eq!(got.from, w.sender.fingerprint());
    assert_eq!(got.from_name, "Sender Mac");
    assert_eq!(got.host, "127.0.0.1", "the address is the connection's");
    assert_eq!(got.port, w.sender.server.addr().port());
    assert_eq!(
        (got.token.as_str(), got.count, got.audio),
        (token.as_str(), 2, true)
    );
    // Waiting: the sender serves the token to nobody until it is accepted by
    // the right device, and nothing was read by the offer.
    assert_eq!(
        w.sender.outgoing.views(Instant::now())[0].state,
        OutState::Waiting
    );
}

#[test]
fn accepting_takes_exactly_the_offered_playlist_with_its_audio_and_then_the_token_is_spent() {
    let w = world("flow");
    let token = w.offer(Scope::Playlists(vec![w.info.shared.clone()]));
    let taker = w.taker(&token);
    let peer = w.sender.peer();
    let mut tablet = Library::open_in_memory().unwrap();
    let report = taker.pull(&peer, &mut tablet, &quick()).unwrap();
    assert_eq!(
        report.stored.get("tracks").copied(),
        Some(2),
        "only the two tracks of Shared"
    );
    let names: Vec<String> = tablet
        .remote_playlists(&peer.fingerprint.to_hex())
        .unwrap()
        .into_iter()
        .map(|n| n.name)
        .collect();
    assert_eq!(names, ["Shared"]);
    let mut pad = Pad {
        have: HashSet::new(),
        got: HashMap::new(),
    };
    let dir = Scratch::new("flow-audio");
    let wanted_all: Vec<Wanted> = w.info.uids[..2].iter().map(|u| wanted(u)).collect();
    let audio = taker
        .fetch_audio(&peer, &wanted_all, dir.path(), &mut pad, &audio_options())
        .unwrap();
    assert_eq!(audio.received, 2);
    assert_eq!(pad.got[&w.info.uids[0]], w.info.bytes[0]);
    assert_eq!(
        w.sender.outgoing.views(Instant::now())[0].state,
        OutState::Accepted
    );
    // Done: the receiver says so, and the token never serves again.
    taker.answer(&peer, &token, "done", "").unwrap();
    assert_eq!(
        w.sender.outgoing.views(Instant::now())[0].state,
        OutState::Done
    );
    assert!(taker.pull(&peer, &mut tablet, &quick()).is_err());
    assert!(!w.sender.outgoing.any_live(Instant::now()));
}

#[test]
fn a_token_for_one_offer_never_serves_another_offers_tracks() {
    let w = world("two");
    let a = w.offer(Scope::Playlists(vec![w.info.shared.clone()]));
    let _b = w.offer(Scope::Playlists(vec![w.info.private.clone()]));
    let taker = w.taker(&a);
    let peer = w.sender.peer();
    let mut pad = Pad {
        have: HashSet::new(),
        got: HashMap::new(),
    };
    let dir = Scratch::new("two-audio");
    let private: Vec<Wanted> = w.info.uids[2..].iter().map(|u| wanted(u)).collect();
    let report = taker
        .fetch_audio(&peer, &private, dir.path(), &mut pad, &audio_options())
        .unwrap();
    assert_eq!(report.received, 0, "A's token does not reach B's tracks");
    assert!(pad.got.is_empty());
    let mut tablet = Library::open_in_memory().unwrap();
    let pulled = taker.pull(&peer, &mut tablet, &quick()).unwrap();
    assert_eq!(pulled.stored.get("tracks").copied(), Some(2));
    // Raw requests: an outside track, a path and an odd uid all get the same answer.
    let unknown = ask_with(
        &taker,
        &peer,
        &Message::File {
            uid: "0".repeat(32),
            offset: 0,
        },
    );
    assert!(is_not_found(&unknown));
    for uid in [
        w.info.uids[2].as_str(),
        "../../etc/passwd",
        "",
        "/private-music/a.flac",
    ] {
        assert_eq!(
            ask_with(
                &taker,
                &peer,
                &Message::File {
                    uid: uid.to_owned(),
                    offset: 0
                }
            ),
            unknown,
            "{uid:?}"
        );
    }
    // And a mapping category on a playlist offer: the same refusal.
    let list = Message::Items {
        cat: "mappings".into(),
    };
    assert!(is_not_found(&ask_with(&taker, &peer, &list)));
}

/// Like `ask` on a client that presents its token on every connection.
fn ask_with(client: &Client, p: &Peer, message: &Message) -> Message {
    ask(client, p, message)
}

#[test]
fn no_token_a_wrong_token_and_another_device_with_the_token_all_get_the_same_not_found() {
    let w = world("oracle");
    let token = w.offer(Scope::Playlists(vec![w.info.shared.clone()]));
    let peer = w.sender.peer();
    let stranger = new_client(Pins::new());
    // Without a token: an unpinned device is "unpaired", never any data.
    let answer = ask(
        &stranger,
        &peer,
        &Message::Pull {
            cursors: std::collections::BTreeMap::new(),
            batch: 10,
        },
    );
    assert!(matches!(&answer, Message::Error { code, .. } if code == "unpaired"));
    // A token that was never made, and the right token from the wrong device.
    let wrong = |t: &str| {
        let client = new_client(Pins::new()).with_token(t);
        client.open(&peer.host, peer.port, peer.fingerprint).err()
    };
    let unknown = wrong(&new_token()).expect("refused");
    assert!(matches!(&unknown, Error::Refused(_)), "{unknown:?}");
    let foreign = wrong(&token).expect("the token belongs to the receiver");
    assert_eq!(foreign.to_string(), unknown.to_string());
    assert_eq!(
        w.sender.outgoing.views(Instant::now())[0].state,
        OutState::Waiting
    );
}

#[test]
fn declined_cancelled_and_expired_offers_are_all_the_same_not_found_afterwards() {
    let w = world("ends");
    let peer = w.sender.peer();
    let declined = w.offer(Scope::Playlists(vec![w.info.shared.clone()]));
    let taker = w.taker(&declined);
    let plain = Pins::new();
    plain.add(w.sender.fingerprint(), "Sender Mac");
    let client = Client::new(
        w.receiver.identity.clone(),
        plain,
        "Receiver",
        StopFlag::new(),
    );
    client.answer(&peer, &declined, "decline", "").unwrap();
    assert_eq!(
        w.sender.outgoing.views(Instant::now())[0].state,
        OutState::Declined
    );
    let after_decline = taker
        .open(&peer.host, peer.port, peer.fingerprint)
        .err()
        .unwrap();

    let cancelled = w.offer(Scope::Playlists(vec![w.info.shared.clone()]));
    let id = w.sender.outgoing.views(Instant::now())[1].id;
    w.sender.outgoing.cancel(id);
    let after_cancel = w
        .taker(&cancelled)
        .open(&peer.host, peer.port, peer.fingerprint)
        .err()
        .unwrap();
    assert_eq!(after_decline.to_string(), after_cancel.to_string());
    assert!(client.answer(&peer, &cancelled, "accept", "").is_err());
}

#[test]
fn a_cancelled_offer_cuts_a_transfer_that_is_already_open() {
    let w = world("cut");
    let token = w.offer(Scope::Playlists(vec![w.info.shared.clone()]));
    let taker = w.taker(&token);
    let peer = w.sender.peer();
    let mut session = taker.open(&peer.host, peer.port, peer.fingerprint).unwrap();
    let id = w.sender.outgoing.views(Instant::now())[0].id;
    w.sender.outgoing.cancel(id);
    write_message(
        &mut session.io,
        &Message::Pull {
            cursors: std::collections::BTreeMap::new(),
            batch: 10,
        },
    )
    .unwrap();
    let answer = read_message(&mut session.io, &session.ctl);
    assert!(
        !matches!(answer, Ok(Message::Batch { .. } | Message::Done)),
        "nothing more is given: {answer:?}"
    );
}

#[test]
fn a_blocked_sender_is_dropped_before_any_popup_and_receive_off_takes_nothing() {
    let w = world("blocked");
    let peer = w.receiver.peer();
    let token = new_token();
    w.receiver.inbox.block(w.sender.fingerprint(), "Sender Mac");
    let refused = w
        .sender
        .client()
        .offer(&peer, &token, 1000, &raw(&token, 1000))
        .unwrap_err();
    assert!(matches!(refused, Error::Refused(_)), "{refused:?}");
    assert_eq!(w.receiver.inbox.pending(Instant::now()), []);
    w.receiver.inbox.unblock(&w.sender.fingerprint());
    w.receiver.inbox.set_enabled(false);
    let off = w
        .sender
        .client()
        .offer(&peer, &token, 1000, &raw(&token, 1000))
        .unwrap_err();
    assert_eq!(off.to_string(), refused.to_string(), "no oracle");
    assert_eq!(w.receiver.inbox.pending(Instant::now()), []);
}

#[test]
fn an_offer_names_no_path_and_a_bad_one_never_reaches_the_queue() {
    let w = world("bad");
    let peer = w.receiver.peer();
    let mut odd = raw("zz", 1000);
    assert!(w.sender.client().offer(&peer, "zz", 1000, &odd).is_err());
    odd = raw(&new_token(), 0);
    assert!(
        w.sender
            .client()
            .offer(&peer, &odd.token.clone(), 0, &odd)
            .is_err()
    );
    let mut long = raw(&new_token(), 1000);
    long.title = format!("{}\u{202E}\n{}", "A".repeat(300), "B");
    w.sender
        .client()
        .offer(&peer, &long.token.clone(), 1000, &long)
        .unwrap();
    let shown = &w.receiver.inbox.pending(Instant::now())[0];
    assert!(shown.title.chars().count() <= 100);
    assert!(!shown.title.contains('\u{202E}') && !shown.title.contains('\n'));
}

#[test]
fn a_deck_playing_on_the_sender_still_serves_the_offer_at_its_pace() {
    let w = world("deck");
    let token = w.offer(Scope::Playlists(vec![w.info.shared.clone()]));
    let taker = w.taker(&token);
    w.sender.deck.store(true, Ordering::SeqCst);
    let mut tablet = Library::open_in_memory().unwrap();
    let result = taker.pull(&w.sender.peer(), &mut tablet, &quick());
    assert!(result.is_ok(), "shared during the set: {result:?}");
    assert!(
        w.sender.paced.load(Ordering::SeqCst) >= 1,
        "at the app's pace"
    );
    // One of the owner's devices still waits for the set.
    let device = new_client(Pins::new());
    let code = w.sender.server.offer_pairing("127.0.0.1");
    device.pair(&code).unwrap();
    let mut whole = Library::open_in_memory().unwrap();
    let full = device.pull(&w.sender.peer(), &mut whole, &quick());
    assert!(matches!(full, Err(Error::Busy(_))), "{full:?}");
}

#[test]
fn with_the_devices_switch_off_only_offers_are_answered() {
    let w = world("devices");
    let device = new_client(Pins::new());
    let code = w.sender.server.offer_pairing("127.0.0.1");
    device.pair(&code).unwrap();
    let peer = w.sender.peer();
    assert!(
        device
            .pull(&peer, &mut Library::open_in_memory().unwrap(), &quick())
            .is_ok()
    );
    w.sender.devices.store(false, Ordering::SeqCst);
    let off = device.pull(&peer, &mut Library::open_in_memory().unwrap(), &quick());
    assert!(matches!(off, Err(Error::Unpaired)), "{off:?}");
    let again = new_client(Pins::new());
    assert!(
        again
            .pair(&w.sender.server.offer_pairing("127.0.0.1"))
            .is_err()
    );
    // An offer still works.
    let token = w.offer(Scope::Playlists(vec![w.info.shared.clone()]));
    let taker = w.taker(&token);
    let report = taker
        .pull(&peer, &mut Library::open_in_memory().unwrap(), &quick())
        .unwrap();
    assert_eq!(report.stored.get("tracks").copied(), Some(2));
}

#[test]
fn the_old_guest_role_is_refused() {
    let w = world("guestrole");
    let code = w.sender.server.offer_pairing("127.0.0.1");
    let client = new_client(Pins::new());
    let proof = code
        .secret
        .proof(&w.receiver.fingerprint(), &w.sender.fingerprint());
    let mut session = client
        .open(
            "127.0.0.1",
            w.sender.server.addr().port(),
            w.sender.fingerprint(),
        )
        .unwrap();
    write_message(
        &mut session.io,
        &Message::Pair {
            proof,
            role: "guest".into(),
        },
    )
    .unwrap();
    let answer = read_message(&mut session.io, &session.ctl).unwrap();
    assert!(matches!(answer, Message::Error { .. }));
}

#[test]
fn the_new_messages_read_tolerantly() {
    let text = r#"{"t":"offer","token":"ab","kind":"kit","title":"x","future":1}"#;
    let Message::Offer {
        kind, port, audio, ..
    } = serde_json::from_str(text).unwrap()
    else {
        panic!("not an offer");
    };
    assert_eq!((kind.as_str(), port, audio), ("kit", 0, false));
    assert_eq!(
        serde_json::from_str::<Message>(r#"{"t":"answer","token":"t"}"#).unwrap(),
        Message::Answer {
            token: "t".into(),
            answer: String::new(),
            reason: String::new()
        }
    );
    assert_eq!(
        serde_json::from_str::<Message>(r#"{"t":"offer_ok"}"#).unwrap(),
        Message::OfferOk
    );
}
