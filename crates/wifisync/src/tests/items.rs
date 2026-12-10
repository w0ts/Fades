//! Stage 4 over loopback: mappings, kits and preferences between a person's
//! own devices, and what a guest can and cannot reach. A real server and
//! clients on TLS, synthetic items only.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fades_library::Library;

use super::{Rig, new_client, peer_of};
use crate::Error;
use crate::client::{Client, Peer};
use crate::identity::Identity;
use crate::items::{
    CAT_KITS, CAT_MAPPINGS, CAT_PREFS, ItemInfo, ItemSource, Items, MAX_NAME_LEN, sha256_hex,
};
use crate::offers::{Outgoing, Scope};
use crate::pins::Pins;
use crate::server::{Gate, Server, ServerOptions};
use crate::stop::StopFlag;
use crate::wire::{Message, read_message, write_message};

/// An item's category and name.
type Slot = (String, String);

/// Items kept in memory, by category and name.
#[derive(Clone, Default)]
struct Shelf(Arc<Mutex<BTreeMap<Slot, Vec<u8>>>>);

impl Shelf {
    fn put(&self, cat: &str, name: &str, bytes: Vec<u8>) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((cat.to_owned(), name.to_owned()), bytes);
    }
}

impl ItemSource for Shelf {
    fn list(&self, cat: &str) -> Vec<ItemInfo> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|((c, _), _)| c == cat)
            .map(|((_, name), bytes)| ItemInfo::of(name, bytes, 1_000))
            .collect()
    }

    fn read(&self, cat: &str, name: &str) -> Option<Vec<u8>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(cat.to_owned(), name.to_owned()))
            .cloned()
    }

    /// For guests: what the shelf keeps under "shared" (the mappings made
    /// fit to share), never what it keeps under the real categories.
    fn list_shared(&self) -> Vec<ItemInfo> {
        self.list("shared")
    }

    fn read_shared(&self, name: &str) -> Option<Vec<u8>> {
        self.read("shared", name)
    }
}

fn bytes(len: usize, seed: usize) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from((i * 13 + seed * 7) % 251).unwrap())
        .collect()
}

struct Setup {
    rig: Rig,
    shelf: Shelf,
    outgoing: Outgoing,
    deck_playing: Arc<AtomicBool>,
}

fn setup() -> Setup {
    let shelf = Shelf::default();
    shelf.put(CAT_MAPPINGS, "midi\u{1f}Pad\u{1f}Mine", bytes(900, 1));
    shelf.put(
        CAT_MAPPINGS,
        "keyboard\u{1f}\u{1f}Shared one",
        bytes(500, 22),
    );
    shelf.put("shared", "keyboard\u{1f}\u{1f}Shared one", bytes(500, 2));
    // In the owner's list of shared names, but refused as personal: it is
    // not among the shared items, so a guest cannot have it.
    shelf.put(CAT_MAPPINGS, "midi\u{1f}Pad\u{1f}Personal", bytes(10, 5));
    shelf.put(CAT_KITS, "analog-kit", bytes(3 * 1024 * 1024 + 17, 3));
    shelf.put(CAT_KITS, "tiny-kit", bytes(40, 4));
    shelf.put(
        CAT_PREFS,
        "decks",
        br#"{"v":1,"values":{"tempo_range":0.16}}"#.to_vec(),
    );
    let outgoing = Outgoing::new();
    let deck_playing = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&deck_playing);
    let identity = Identity::generate().unwrap();
    let pins = Pins::new();
    let options = ServerOptions {
        name: "Owner Mac".into(),
        bind: SocketAddr::from(([127, 0, 0, 1], 0)),
        idle: Duration::from_secs(10),
        gate: Some(Gate::new(move || {
            flag.load(Ordering::SeqCst)
                .then(|| "a deck is playing".to_owned())
        })),
        outgoing: outgoing.clone(),
        items: Some(Items::new(shelf.clone())),
        ..ServerOptions::default()
    };
    let server = Server::start(
        identity.clone(),
        pins.clone(),
        Arc::new(Mutex::new(Library::open_in_memory().unwrap())),
        options,
        StopFlag::new(),
    )
    .unwrap();
    Setup {
        rig: Rig {
            server,
            server_pins: pins,
            host_identity: identity,
        },
        shelf,
        outgoing,
        deck_playing,
    }
}

fn peer(s: &Setup) -> Peer {
    peer_of(&s.rig, s.rig.server.addr().port())
}

fn device(s: &Setup) -> Client {
    let client = new_client(Pins::new());
    client
        .pair(&s.rig.server.offer_pairing("127.0.0.1"))
        .unwrap();
    client
}

/// A client that takes an offer of the one mapping `name`, as its receiver.
fn guest(s: &Setup) -> Client {
    taker(s, Scope::Mapping("keyboard\u{1f}\u{1f}Shared one".into()))
}

fn taker(s: &Setup, scope: Scope) -> Client {
    let identity = Identity::generate().unwrap();
    let (_, token) = s
        .outgoing
        .add(scope, identity.fingerprint(), std::time::Instant::now());
    let pins = Pins::new();
    pins.add(s.rig.host_identity.fingerprint(), "Owner Mac");
    Client::new(identity, pins, "My iPad", StopFlag::new()).with_token(&token)
}

fn ask(client: &Client, p: &Peer, message: &Message) -> Message {
    let mut session = client.open(&p.host, p.port, p.fingerprint).unwrap();
    write_message(&mut session.io, message).unwrap();
    read_message(&mut session.io, &session.ctl).unwrap()
}

fn items_of(cat: &str) -> Message {
    Message::Items { cat: cat.into() }
}

fn item(cat: &str, name: &str) -> Message {
    Message::Item {
        cat: cat.into(),
        name: name.into(),
    }
}

fn is_not_found(m: &Message) -> bool {
    matches!(m, Message::Error { code, .. } if code == "not_found")
}

#[test]
fn a_device_lists_and_fetches_every_category_verified() {
    let s = setup();
    let client = device(&s);
    let p = peer(&s);
    for cat in [CAT_MAPPINGS, CAT_KITS, CAT_PREFS] {
        let listed = client.list_items(&p, cat, 1).unwrap();
        assert!(!listed.is_empty(), "{cat}");
        let report = client.fetch_items(&p, cat, &listed, 1).unwrap();
        assert_eq!(report.failed, Vec::new(), "{cat}");
        assert_eq!(report.received.len(), listed.len(), "{cat}");
        for got in &report.received {
            let sent = s.shelf.read(cat, &got.info.name).unwrap();
            assert_eq!(got.bytes, sent, "{cat} {}", got.info.name);
            assert_eq!(got.info.sha256, sha256_hex(&sent));
        }
    }
    // The 3 MiB kit crossed in several 1 MiB blobs on one item.
    let kits = client.list_items(&p, CAT_KITS, 1).unwrap();
    assert!(kits.iter().any(|k| k.size > 3 * 1024 * 1024));
}

#[test]
fn an_item_that_changed_after_listing_is_reported_not_taken() {
    let s = setup();
    let client = device(&s);
    let p = peer(&s);
    let listed = client.list_items(&p, CAT_KITS, 1).unwrap();
    s.shelf.put(CAT_KITS, "tiny-kit", bytes(41, 9));
    let report = client.fetch_items(&p, CAT_KITS, &listed, 1).unwrap();
    assert_eq!(report.received.len(), 1, "the other kit still came");
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, "tiny-kit");
    // An item that vanished is reported too, and does not stop the rest.
    let gone = ItemInfo::of("no-such-kit", b"x", 0);
    let mut wanted = vec![gone];
    wanted.extend(listed.into_iter().filter(|k| k.name == "analog-kit"));
    let report = client.fetch_items(&p, CAT_KITS, &wanted, 1).unwrap();
    assert_eq!(report.received.len(), 1);
    assert_eq!(report.failed[0].0, "no-such-kit");
}

#[test]
fn an_unpaired_device_gets_nothing() {
    let s = setup();
    let stranger = new_client(Pins::new());
    let p = peer(&s);
    // Unpinned on the server: refused after the TLS handshake. The client
    // side must have the server pinned to get that far, so pin it by hand.
    stranger.pins().add(p.fingerprint, "Owner Mac");
    let answer = ask(&stranger, &p, &items_of(CAT_KITS));
    assert!(matches!(&answer, Message::Error { code, .. } if code == "unpaired"));
    assert!(matches!(
        stranger.list_items(&p, CAT_PREFS, 0),
        Err(Error::Unpaired)
    ));
}

#[test]
fn a_deck_playing_refuses_items_like_it_refuses_a_pull() {
    let s = setup();
    let client = device(&s);
    let p = peer(&s);
    s.deck_playing.store(true, Ordering::SeqCst);
    assert!(matches!(
        client.list_items(&p, CAT_KITS, 0),
        Err(Error::Busy(_))
    ));
    let listed = vec![ItemInfo::of("tiny-kit", &bytes(40, 4), 0)];
    assert!(matches!(
        client.fetch_items(&p, CAT_KITS, &listed, 0),
        Err(Error::Busy(_))
    ));
    s.deck_playing.store(false, Ordering::SeqCst);
    assert_eq!(client.list_items(&p, CAT_KITS, 0).unwrap().len(), 2);
}

#[test]
fn an_offer_lists_only_its_mapping_and_nothing_of_the_other_categories() {
    let s = setup();
    let client = guest(&s);
    let p = peer(&s);
    let listed = client.list_items(&p, CAT_MAPPINGS, 0).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "keyboard\u{1f}\u{1f}Shared one");
    // Kits, preferences and a category nobody has: the same refusal.
    let unknown = ask(&client, &p, &items_of("no-such-category"));
    assert!(is_not_found(&unknown));
    for cat in [CAT_KITS, CAT_PREFS, "settings", "library", ""] {
        assert_eq!(ask(&client, &p, &items_of(cat)), unknown, "{cat:?}");
    }
    // Reading a kit or a pref by its right name: the same refusal, no data.
    for (cat, name) in [
        (CAT_KITS, "tiny-kit"),
        (CAT_KITS, "analog-kit"),
        (CAT_PREFS, "decks"),
    ] {
        assert_eq!(ask(&client, &p, &item(cat, name)), unknown, "{cat}/{name}");
    }
}

#[test]
fn an_offer_reads_its_mapping_and_any_other_name_is_answered_like_an_unknown_one() {
    let s = setup();
    let client = guest(&s);
    let p = peer(&s);
    let shared_name = "keyboard\u{1f}\u{1f}Shared one";
    let listed = client.list_items(&p, CAT_MAPPINGS, 0).unwrap();
    let report = client.fetch_items(&p, CAT_MAPPINGS, &listed, 0).unwrap();
    assert_eq!(report.received.len(), 1);
    assert_eq!(report.received[0].bytes, bytes(500, 2));
    // A mapping that exists but is not in the offer, one that does not
    // exist, and odd names: all the same answer, connection still usable.
    let private = ask(&client, &p, &item(CAT_MAPPINGS, "midi\u{1f}Pad\u{1f}Mine"));
    let unknown = ask(
        &client,
        &p,
        &item(CAT_MAPPINGS, "midi\u{1f}Pad\u{1f}Nothing"),
    );
    assert!(is_not_found(&private));
    assert_eq!(private, unknown);
    let long = "x".repeat(MAX_NAME_LEN + 1);
    for odd in ["", "../mappings.json", "/etc/passwd", "a\0b", long.as_str()] {
        assert_eq!(
            ask(&client, &p, &item(CAT_MAPPINGS, odd)),
            unknown,
            "{odd:?}"
        );
    }
    assert!(matches!(
        ask(&client, &p, &item(CAT_MAPPINGS, shared_name)),
        Message::ItemData { size: 500, .. }
    ));
}

#[test]
fn a_cancelled_offer_gives_nothing_at_once() {
    let s = setup();
    let client = guest(&s);
    let p = peer(&s);
    assert_eq!(client.list_items(&p, CAT_MAPPINGS, 0).unwrap().len(), 1);
    let id = s.outgoing.views(std::time::Instant::now())[0].id;
    s.outgoing.cancel(id);
    assert!(client.list_items(&p, CAT_MAPPINGS, 0).is_err());
}

#[test]
fn a_server_without_a_source_gives_nothing_to_anyone() {
    let identity = Identity::generate().unwrap();
    let pins = Pins::new();
    let options = ServerOptions {
        bind: SocketAddr::from(([127, 0, 0, 1], 0)),
        ..ServerOptions::default()
    };
    let server = Server::start(
        identity.clone(),
        pins.clone(),
        Arc::new(Mutex::new(Library::open_in_memory().unwrap())),
        options,
        StopFlag::new(),
    )
    .unwrap();
    let rig = Rig {
        server,
        server_pins: pins,
        host_identity: identity,
    };
    let client = new_client(Pins::new());
    client.pair(&rig.server.offer_pairing("127.0.0.1")).unwrap();
    let p = peer_of(&rig, rig.server.addr().port());
    assert!(is_not_found(&ask(&client, &p, &items_of(CAT_PREFS))));
}

#[test]
fn the_new_messages_read_tolerantly() {
    let text =
        r#"{"t":"item_list","cat":"kits","items":[{"name":"a","size":3,"future":1}],"more":true}"#;
    let Message::ItemList { items, .. } = serde_json::from_str(text).unwrap() else {
        panic!("not an item list");
    };
    assert_eq!(items[0].name, "a");
    assert_eq!(items[0].sha256, "");
    assert_eq!(
        serde_json::from_str::<Message>(r#"{"t":"items"}"#).unwrap(),
        Message::Items { cat: String::new() }
    );
}

#[test]
fn an_offer_gets_the_version_made_fit_to_share_never_the_owners_own_bytes() {
    let s = setup();
    let (guest, own) = (guest(&s), device(&s));
    let p = peer(&s);
    let name = "keyboard\u{1f}\u{1f}Shared one";
    let listed = guest.list_items(&p, CAT_MAPPINGS, 0).unwrap();
    assert_eq!(listed.len(), 1, "only the table in the offer: {listed:?}");
    let got = guest.fetch_items(&p, CAT_MAPPINGS, &listed, 0).unwrap();
    assert_eq!(got.received[0].bytes, bytes(500, 2));
    // The owner's own device gets the owner's own bytes for the same name.
    let mine = own.list_items(&p, CAT_MAPPINGS, 0).unwrap();
    let mine = mine.into_iter().find(|i| i.name == name).unwrap();
    let got = own.fetch_items(&p, CAT_MAPPINGS, &[mine], 0).unwrap();
    assert_eq!(got.received[0].bytes, bytes(500, 22));
    // A table that is not in the offer, even if it is shelved as shared: the
    // same answer as a name nobody has.
    s.shelf
        .put("shared", "midi\u{1f}Pad\u{1f}Personal", bytes(10, 6));
    let other = ask(
        &guest,
        &p,
        &item(CAT_MAPPINGS, "midi\u{1f}Pad\u{1f}Personal"),
    );
    let unknown = ask(&guest, &p, &item(CAT_MAPPINGS, "midi\u{1f}Pad\u{1f}Nobody"));
    assert!(is_not_found(&other));
    assert_eq!(other, unknown);
}
