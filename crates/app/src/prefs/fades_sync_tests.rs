//! The Fades Sync page, drawn headless at iPhone width and at full-screen
//! width: what the banner says, the Add device dialog (Enter adds, Escape
//! closes), a request's card, Music None / All / Some with the list inline,
//! and the one gate (the Sync checkbox, enabled once Music is chosen). Widgets
//! are found by their text through the accessibility tree egui builds.

use std::cell::RefCell;
use std::rc::Rc;

use eframe::egui::{self, accesskit};
use fades_syncdata::{Catalog, CatalogList, ListKind, Summary};

use super::Settings;
use crate::sync_host::settings::Music;
use crate::sync_host::{Config, Handle, SyncHost};

mod roles;

const PHONE: egui::Vec2 = egui::vec2(390.0, 4000.0);
const FULL: egui::Vec2 = egui::vec2(1600.0, 4000.0);

/// A widget as drawn: its text, where, and its state.
#[derive(Debug, Clone)]
struct Node {
    text: String,
    rect: egui::Rect,
    disabled: bool,
    on: Option<bool>,
}

struct Page {
    ctx: egui::Context,
    s: Settings,
    handle: Handle,
    size: egui::Vec2,
    nodes: Vec<Node>,
    /// The host's folder (the lists other devices shared land there).
    dir: std::path::PathBuf,
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn node_of(n: &accesskit::Node) -> Option<Node> {
    let text = n.label().or_else(|| n.value())?.to_owned();
    let b = n.bounds()?;
    let rect = egui::Rect::from_min_max(
        egui::pos2(b.x0 as f32, b.y0 as f32),
        egui::pos2(b.x1 as f32, b.y1 as f32),
    );
    Some(Node {
        text,
        rect,
        disabled: n.is_disabled(),
        on: n.toggled().map(|t| t == accesskit::Toggled::True),
    })
}

impl Page {
    fn new(size: egui::Vec2, name: &str) -> Self {
        Self::with(size, name, Config::offline())
    }

    fn with(size: egui::Vec2, name: &str, base: Config) -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let dir = std::env::temp_dir().join(format!(
            "fades-sync-page-{name}-{}-{}",
            std::process::id(),
            size.x
        ));
        let config = Config {
            dir: Some(dir.clone()),
            ..base
        };
        let mut page = Self {
            ctx,
            s: Settings::default(),
            handle: Rc::new(RefCell::new(SyncHost::new(config))),
            size,
            nodes: Vec::new(),
            dir,
        };
        page.frames(2);
        page
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            ..egui::RawInput::default()
        };
        let (s, handle) = (&mut self.s, &self.handle);
        let mut out = self
            .ctx
            .run_ui(input, |ui| super::fades_sync::section(ui, s, Some(handle)));
        out.textures_delta.clear();
        self.nodes = out
            .platform_output
            .accesskit_update
            .map_or_else(Vec::new, |u| {
                u.nodes.iter().filter_map(|(_, n)| node_of(n)).collect()
            });
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.frame(Vec::new());
        }
    }

    /// The widget whose text is `text` (translated), drawn last frame.
    fn node(&self, text: &str) -> Option<&Node> {
        let text = crate::i18n::tr(text);
        self.nodes.iter().find(|n| n.text == text)
    }

    /// Some text drawn last frame contains `part`.
    fn shows(&self, part: &str) -> bool {
        self.nodes.iter().any(|n| n.text.contains(part))
    }

    fn click(&mut self, text: &str) {
        let pos = self
            .node(text)
            .unwrap_or_else(|| panic!("{text} is not drawn: {:?}", self.texts()))
            .rect
            .center();
        self.click_at(pos);
    }

    /// Opens the Music dropdown and picks `label` in its list.
    fn pick_music(&mut self, label: &str) {
        let current = ["None", "All", "Some"]
            .into_iter()
            .find(|t| self.node(t).is_some())
            .unwrap_or_else(|| panic!("no Music dropdown: {:?}", self.texts()));
        let button = self.node(current).expect("dropdown").rect.center();
        self.click_at(button);
        let wanted = crate::i18n::tr(label);
        let item = self
            .nodes
            .iter()
            .rev()
            .find(|n| n.text == wanted)
            .unwrap_or_else(|| panic!("{label} is not in the list: {:?}", self.texts()))
            .rect
            .center();
        self.click_at(item);
    }

    fn click_at(&mut self, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.frames(2);
    }

    fn key(&mut self, key: egui::Key) {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![event(true)]);
        self.frame(vec![event(false)]);
        self.frames(2);
    }

    fn texts(&self) -> Vec<&str> {
        self.nodes.iter().map(|n| n.text.as_str()).collect()
    }

    fn own(&self) -> fades_bep::DeviceId {
        self.handle.borrow().device_id().expect("id")
    }

    /// Device `bytes` connects, as if the network had brought it.
    fn connect(&mut self, bytes: u8) {
        self.handle
            .borrow_mut()
            .hear(&fades_bep::NodeEvent::Connected {
                peer: fades_bep::DeviceId::from_bytes([bytes; 32]),
                name: "iPad".into(),
                route: fades_bep::Route::Relay {
                    relay: "relay://x".into(),
                    incoming: false,
                },
            });
        self.frames(2);
    }

    fn add_device(&mut self, bytes: u8) -> String {
        let id = fades_bep::DeviceId::from_bytes([bytes; 32]).to_string();
        let own = self.own();
        self.s.fades_sync = self.s.fades_sync.with_device(&id, own).expect("added");
        self.frames(2);
        id
    }
}

/// One other device's list: two playlists and a collection.
fn summary() -> Summary {
    let list = |key: &str, name: &str, track: &str| CatalogList {
        key: key.to_owned(),
        id: 0,
        name: name.to_owned(),
        kind: ListKind::Playlist,
        parent: None,
        query: None,
        tracks: [track.to_owned()].into_iter().collect(),
        collections: Vec::new(),
    };
    let lists = [list("z", "Zed", "u1"), list("a", "Alpha", "u3")];
    let catalog = Catalog {
        lists: lists.into_iter().map(|l| (l.key.clone(), l)).collect(),
        collections: [("Home".to_owned(), ["u2".to_owned()].into())].into(),
        tracks: ["u1", "u2", "u3"].iter().map(|s| (*s).to_owned()).collect(),
    };
    let sizes = catalog.tracks.iter().map(|u| (u.clone(), 100)).collect();
    Summary::of(&catalog, &sizes)
}

#[test]
fn the_top_is_one_row_and_no_banner_sentence() {
    for size in [PHONE, FULL] {
        let mut p = Page::new(size, "banner");
        for gone in [
            "Not syncing yet",
            "Sync is off.",
            "Waiting for your devices",
        ] {
            assert!(!p.shows(gone), "{gone} drawn: {size:?} {:?}", p.texts());
        }
        assert!(
            p.node("Syncing and")
                .is_some_and(|n| !n.disabled && n.on == Some(false))
        );
        p.add_device(9);
        p.s.fades_sync = p.s.fades_sync.with_music(Music::All);
        p.frames(2);
        assert!(!p.shows("Waiting for your devices"), "{size:?}");
        assert!(
            p.node("Syncing and")
                .is_some_and(|n| !n.disabled && n.on == Some(true)),
            "on by itself once chosen"
        );
        assert!(p.node("Sync now").is_none(), "no manual button");
    }
}

#[test]
fn sync_discoverable_name_and_id_buttons_share_one_line() {
    let p = Page::new(FULL, "row");
    let y = |p: &Page, t: &str| {
        p.node(t)
            .unwrap_or_else(|| panic!("{t} not drawn: {:?}", p.texts()))
            .rect
            .center()
            .y
    };
    let system = p.handle.borrow().name_for("");
    let row = y(&p, "Syncing and");
    for t in [
        "discoverable",
        system.as_str(),
        "Rename this device",
        "Device ID:",
        "Copy ID",
        "QR code",
    ] {
        assert!((y(&p, t) - row).abs() < 6.0, "{t} is not on the row");
    }
    let id = p
        .handle
        .borrow()
        .view(&p.s.fades_sync)
        .id
        .clone()
        .expect("id");
    assert!(!p.shows(&id), "the ID is not shown");
    assert!(p.node("Name:").is_none(), "no Name label");
}

#[test]
fn the_pencil_renames_with_enter_and_escape_cancels() {
    let mut p = Page::new(FULL, "rename");
    p.click("Rename this device");
    p.frame(vec![egui::Event::Text("Booth".to_owned())]);
    p.frames(2);
    p.key(egui::Key::Enter);
    assert_eq!(p.s.wifi_sync.name, "Booth");
    assert!(p.shows("Booth"), "shown as plain text: {:?}", p.texts());
    p.click("Rename this device");
    p.frame(vec![egui::Event::Text("X".to_owned())]);
    p.frames(2);
    p.key(egui::Key::Escape);
    assert_eq!(p.s.wifi_sync.name, "Booth", "Escape cancels");
}

#[test]
fn the_qr_button_toggles_the_qr_below_the_row() {
    let mut p = Page::new(FULL, "qr");
    let shown = |p: &Page| {
        p.ctx
            .data(|d| d.get_temp::<bool>(super::fades_sync::qr_id()))
            .unwrap_or(false)
    };
    assert!(!shown(&p));
    p.click("QR code");
    assert!(shown(&p), "toggled on");
    p.click("QR code");
    assert!(!shown(&p), "toggled off");
}

/// Nothing syncs before the first choice: the checkbox stays off until
/// Music is chosen, and only ticking it saves the choice.
#[test]
fn the_checkbox_waits_for_music_and_only_it_saves_the_choice() {
    let mut p = Page::new(PHONE, "start");
    p.add_device(9);
    assert!(p.node("None").is_some(), "None to begin with");
    p.pick_music("All");
    assert!(!p.s.fades_sync.chosen(), "not before the tick");
    assert!(p.s.fades_sync.active().is_empty(), "nothing syncs");
    assert!(p.node("All").is_some(), "shown as chosen");
    p.click("Syncing and");
    assert_eq!(p.s.fades_sync.music, Some(Music::All));
    assert_eq!(p.s.fades_sync.active().len(), 1, "syncs now");
    p.click("Syncing and");
    assert!(
        p.s.fades_sync.off && p.s.fades_sync.chosen(),
        "off keeps the choice"
    );
    assert!(
        p.s.fades_sync.active().is_empty(),
        "nothing flows while off"
    );
    p.frames(2);
    p.click("Syncing and");
    assert!(!p.s.fades_sync.off);
    assert_eq!(p.s.fades_sync.active().len(), 1, "on again");
}

/// The items are listed whatever Music says: unticked with None (a tick
/// makes it Some), all ticked and locked with All.
#[test]
fn the_items_are_always_listed() {
    let mut p = Page::new(PHONE, "items");
    let id = p.add_device(9);
    p.connect(9);
    p.handle.borrow_mut().hear_catalog(&id, &summary());
    p.handle.borrow_mut().scope.edit = None;
    p.frames(2);
    assert!(p.node("None").is_some(), "None to begin with");
    assert!(p.shows("Zed") && p.shows("Home"), "{:?}", p.texts());
    assert_eq!(p.node("Zed").and_then(|n| n.on), Some(false));
    p.click("Zed");
    assert!(matches!(
        p.handle.borrow().scope.draft,
        Some(Music::Picked(_))
    ));
    assert!(p.node("Some").is_some(), "the dropdown follows");
    p.pick_music("All");
    let zed = p.node("Zed").expect("Zed");
    assert!(zed.disabled && zed.on == Some(true), "all ticked, locked");
}

/// The first tick with nothing picked saves None: the records, no audio.
#[test]
fn the_first_tick_without_a_pick_saves_none() {
    let mut p = Page::new(PHONE, "first");
    p.add_device(9);
    p.click("Syncing and");
    assert_eq!(p.s.fades_sync.music, Some(Music::NoAudio));
    assert!(p.s.fades_sync.chosen() && !p.s.fades_sync.off);
}

/// Music None before the start, then Some: with no device connected it
/// says to connect one, with a device connected whose list has not come it
/// waits for it, and once the list is there a tick is the choice.
#[test]
fn music_some_shows_the_other_devices_lists_inline() {
    let mut p = Page::new(PHONE, "some");
    assert!(p.node("None").is_some(), "None to begin with");
    p.pick_music("Some");
    assert!(p.shows("Connect a device first"), "{:?}", p.texts());
    let id = p.add_device(9);
    p.connect(9);
    p.handle.borrow_mut().scope.edit = None;
    p.frames(2);
    assert!(p.shows("to share its list"), "{:?}", p.texts());
    p.handle.borrow_mut().hear_catalog(&id, &summary());
    p.handle.borrow_mut().scope.edit = None;
    p.frames(2);
    assert!(p.shows("Zed") && p.shows("Home"), "{:?}", p.texts());
    p.click("Zed");
    let draft = p.handle.borrow().scope.draft.clone();
    let Some(Music::Picked(parts)) = draft else {
        panic!("Some with Zed: {draft:?}");
    };
    assert_eq!(parts.playlists.len(), 1, "Zed ticked");
    assert!(!p.s.fades_sync.chosen(), "still not before the tick");
    p.click("Syncing and");
    assert!(matches!(p.s.fades_sync.music, Some(Music::Picked(_))));
}

/// After the start, a smaller choice that leaves lists out asks first;
/// Keep them applies it and keeps what came before.
#[test]
fn a_smaller_choice_after_the_start_asks_first() {
    let mut p = Page::new(PHONE, "smaller");
    let id = p.add_device(9);
    p.handle.borrow_mut().hear_catalog(&id, &summary());
    p.handle.borrow_mut().scope.edit = None;
    p.s.fades_sync = p.s.fades_sync.with_music(Music::All);
    p.frames(2);
    p.pick_music("Some");
    assert_eq!(
        p.s.fades_sync.music,
        Some(Music::All),
        "Some alone changes nothing"
    );
    p.click("Zed");
    assert!(
        p.handle.borrow().scope.ask.is_some(),
        "asked: {:?}",
        p.texts()
    );
    assert_eq!(p.s.fades_sync.music, Some(Music::All), "not yet");
    p.key(egui::Key::Enter); // Keep them, the first answer
    assert!(matches!(p.s.fades_sync.music, Some(Music::Picked(_))));
    assert!(p.handle.borrow().scope.ask.is_none(), "answered");
    let removes = &p.s.fades_sync.devices[0].remove;
    assert!(removes.is_empty(), "kept: {removes:?}");
}

/// The add button (plus) opens the dialog; Escape closes it with
/// nothing added; Enter adds the typed ID, which then takes what to sync from the page.
#[test]
fn the_add_dialog_adds_with_enter_and_closes_with_escape() {
    for size in [PHONE, FULL] {
        let mut p = Page::new(size, "add");
        p.click("Add a device by its device ID.");
        assert!(p.handle.borrow().scope.adding, "open");
        assert!(p.shows("as Device ID"), "the dialog: {:?}", p.texts());
        p.key(egui::Key::Enter);
        assert!(p.handle.borrow().scope.adding, "no ID yet: still open");
        assert!(p.s.fades_sync.devices.is_empty(), "nothing added");
        p.key(egui::Key::Escape);
        assert!(!p.handle.borrow().scope.adding, "closed");
        assert!(p.s.fades_sync.devices.is_empty(), "nothing added");
        p.click("Add a device by its device ID.");
        p.click("My own device");
        let id = fades_bep::DeviceId::from_bytes([9; 32]).to_string();
        p.handle.borrow_mut().typed_id.clone_from(&id);
        p.frames(2);
        p.key(egui::Key::Enter);
        assert!(!p.handle.borrow().scope.adding, "closed after adding");
        assert_eq!(p.s.fades_sync.devices.len(), 1, "{size:?}");
        assert_eq!(p.s.fades_sync.devices[0].id, id);
        assert!(p.s.fades_sync.active().is_empty(), "not before the choice");
        assert!(p.handle.borrow().log().text().contains("Added"));
    }
}

/// The dialog asks whose device it is, nothing picked (again at every
/// opening); typed, pasted and scanned IDs are added in the role picked.
#[test]
fn the_add_dialog_adds_someone_elses_device_with_nothing_shared() {
    for size in [PHONE, FULL] {
        let mut p = Page::new(size, "add-guest");
        let chosen = |p: &Page, t: &str| p.node(t).and_then(|n| n.on);
        let id = fades_bep::DeviceId::from_bytes([9; 32]).to_string();
        p.click("Add a device by its device ID.");
        assert_eq!(chosen(&p, "My own device"), Some(false), "{:?}", p.texts());
        assert_eq!(chosen(&p, "Someone else's"), Some(false));
        p.click("Someone else's");
        assert_eq!(chosen(&p, "Someone else's"), Some(true));
        assert!(p.shows("It gets nothing until you tick"), "{:?}", p.texts());
        p.key(egui::Key::Escape);
        p.click("Add a device by its device ID.");
        assert_eq!(chosen(&p, "Someone else's"), Some(false), "none again");
        p.click("Someone else's");
        // What Paste ID and a scan do: they fill the field.
        p.handle.borrow_mut().paste_id(&id);
        p.frames(2);
        p.key(egui::Key::Enter);
        assert!(!p.handle.borrow().scope.adding, "closed after adding");
        assert!(p.s.fades_sync.devices.is_empty(), "not one of my own");
        assert_eq!(p.s.fades_sync.guests.len(), 1, "{size:?}");
        assert_eq!(p.s.fades_sync.guests[0].id, id);
        assert!(p.s.fades_sync.sharing().is_empty(), "nothing shared");
        assert!(p.shows("Nothing is shared with this device yet."));
    }
}

/// A device asking to connect is a card at the top of Devices; Accept
/// lists it (with its name), and it still gets nothing before the choice.
#[test]
fn a_request_card_accepts_and_nothing_syncs_before_the_choice() {
    let mut p = Page::new(PHONE, "request");
    let other = fades_bep::DeviceId::from_bytes([9; 32]);
    let settings = p.s.fades_sync.clone();
    p.handle.borrow_mut().hear_request(
        &fades_bep::NodeEvent::PendingDevice {
            device: other,
            name: "iPad".into(),
            address: "192.168.1.20:50000".into(),
        },
        &settings,
    );
    p.frames(2);
    assert!(p.shows("wants to connect"), "{:?}", p.texts());
    p.click("Accept as my own device");
    let devices = &p.s.fades_sync.devices;
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].name, "iPad");
    assert!(
        p.s.fades_sync.active().is_empty(),
        "nothing before the choice"
    );
    assert!(p.handle.borrow().request().is_none());
    assert!(!p.shows("wants to connect"));
}

/// The Add dialog lists the devices heard nearby, and only while it is
/// open; one tap lists the device with the address it was heard at (the
/// other side is still asked); a stranger's own name is only a label.
#[test]
fn the_add_dialog_lists_nearby_devices_and_a_tap_adds_one() {
    use crate::sync_host::nearby_browse::{Feed, Scripted};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let mut p = Page::new(FULL, "nearby");
    let feed = Arc::new(Scripted::default());
    p.handle
        .borrow_mut()
        .browse_with(Arc::new(Feed(Arc::clone(&feed))));
    let tick = |p: &mut Page| {
        let settings = p.s.fades_sync.clone();
        p.handle
            .borrow_mut()
            .tick(&settings, "This", Instant::now());
        p.frames(1);
    };
    tick(&mut p);
    assert!(!p.handle.borrow().browsing(), "nothing runs while closed");
    assert_eq!(feed.starts.load(std::sync::atomic::Ordering::Relaxed), 0);

    p.click("Add a device by its device ID.");
    tick(&mut p);
    assert!(p.handle.borrow().browsing(), "starts with the dialog");
    assert!(p.shows("No devices found yet"), "{:?}", p.texts());

    let other = fades_bep::DeviceId::from_bytes([7; 32]);
    let own = p.own();
    let heard = |device, name: &str| fades_bep::mdns::Found {
        device,
        addresses: vec!["192.168.1.20".parse().expect("ip")],
        port: 22000,
        name: Some(name.to_owned()),
    };
    {
        let mut queue = feed.found.lock().expect("queue");
        queue.push_back(heard(own, "Myself"));
        queue.push_back(heard(other, "Studio iPad"));
    }
    for _ in 0..100 {
        if p.shows("Studio iPad") {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        tick(&mut p);
    }
    assert!(p.shows("Studio iPad"), "{:?}", p.texts());
    assert!(p.shows(&other.short_text()), "the short ID is next to it");
    assert!(!p.shows("Myself"), "this device is not offered");
    assert!(p.shows("Check that the ID matches"));
    // The list of nearby devices stands above the ID field and its hint.
    let top = |p: &Page, t: &str| {
        p.nodes
            .iter()
            .find(|n| n.text.contains(t))
            .unwrap_or_else(|| panic!("{t} not drawn: {:?}", p.texts()))
            .rect
            .top()
    };
    assert!(
        top(&p, "Studio iPad") < top(&p, "The device ID is on the other device"),
        "the nearby list comes first"
    );
    assert!(top(&p, "NEARBY") < top(&p, "Studio iPad"));

    let at = p
        .nodes
        .iter()
        .find(|n| n.text.contains("Studio iPad"))
        .expect("row")
        .rect
        .center();
    // Whose device it is comes first: a tap before it adds nothing.
    p.click_at(at);
    assert!(p.handle.borrow().scope.adding, "still open");
    assert!(p.s.fades_sync.devices.is_empty() && p.s.fades_sync.guests.is_empty());
    assert!(p.shows("Choose whose device it is."), "{:?}", p.texts());
    p.click("My own device");
    let at = p
        .nodes
        .iter()
        .find(|n| n.text.contains("Studio iPad"))
        .expect("row")
        .rect
        .center();
    p.click_at(at);
    assert!(!p.handle.borrow().scope.adding, "closed after adding");
    let devices = &p.s.fades_sync.devices;
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].id, other.to_string());
    assert_eq!(devices[0].address, "192.168.1.20:22000", "the dial hint");
    tick(&mut p);
    assert!(!p.handle.borrow().browsing(), "stops with the dialog");
}

/// A nearby tap adds in the role chosen above the list.
#[test]
fn a_nearby_tap_adds_in_the_chosen_role() {
    use crate::sync_host::nearby_browse::{Feed, Scripted};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let mut p = Page::new(FULL, "nearby-guest");
    let feed = Arc::new(Scripted::default());
    p.handle
        .borrow_mut()
        .browse_with(Arc::new(Feed(Arc::clone(&feed))));
    p.click("Add a device by its device ID.");
    p.click("Someone else's");
    let other = fades_bep::DeviceId::from_bytes([7; 32]);
    feed.found
        .lock()
        .expect("queue")
        .push_back(fades_bep::mdns::Found {
            device: other,
            addresses: vec!["192.168.1.20".parse().expect("ip")],
            port: 22000,
            name: Some("Sam's Mac".to_owned()),
        });
    for _ in 0..100 {
        if p.shows("Sam's Mac") {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        let settings = p.s.fades_sync.clone();
        p.handle
            .borrow_mut()
            .tick(&settings, "This", Instant::now());
        p.frames(1);
    }
    let at = p
        .nodes
        .iter()
        .find(|n| n.text.contains("Sam's Mac"))
        .expect("row")
        .rect
        .center();
    p.click_at(at);
    assert!(!p.handle.borrow().scope.adding, "closed after adding");
    assert!(p.s.fades_sync.devices.is_empty(), "not one of my own");
    let guest = &p.s.fades_sync.guests[0];
    assert_eq!(guest.id, other.to_string());
    assert_eq!(guest.address, "192.168.1.20:22000", "the dial hint");
    assert_eq!(guest.shares.len(), 0);
}

/// The page order: Devices above What to sync.
#[test]
fn devices_come_above_what_to_sync() {
    let mut p = Page::new(PHONE, "order");
    p.add_device(9);
    let devices = p.node("DEVICES").map(|n| n.rect.top());
    let what = p.node("WHAT TO SYNC").map(|n| n.rect.top());
    let (Some(devices), Some(what)) = (devices, what) else {
        panic!("headings not drawn: {:?}", p.texts());
    };
    assert!(devices < what, "{devices} above {what}");
    assert!(p.shows("(1)"), "the count in the heading: {:?}", p.texts());
}

/// A device card is its header row (name left, status right, in one row
/// when it fits) until it is clicked; then it opens with the footer buttons,
/// one card at a time.
#[test]
fn a_device_card_opens_on_a_click_with_its_buttons_inside() {
    let mut p = Page::new(FULL, "card");
    p.add_device(9);
    p.add_device(8);
    p.connect(9);
    let head = p.nodes.iter().find(|n| n.text == "iPad").cloned();
    let status = p.nodes.iter().find(|n| n.text.contains("Relay ·")).cloned();
    let (Some(head), Some(status)) = (head, status) else {
        panic!("header not drawn: {:?}", p.texts());
    };
    assert!(
        status.rect.left() > head.rect.right(),
        "status right of the name"
    );
    assert!(
        p.node("Pause").is_none() && p.node("Remove").is_none(),
        "collapsed: no buttons"
    );
    p.click("iPad");
    p.frames(2);
    assert!(
        p.node("Pause").is_some() && p.node("Remove").is_some(),
        "{:?}",
        p.texts()
    );
    assert!(p.shows("Connection"), "details rows: {:?}", p.texts());
    p.click("Pause");
    assert!(p.s.fades_sync.devices.iter().any(|d| d.paused));
    p.frames(2);
    assert!(p.node("Resume").is_some(), "{:?}", p.texts());
    p.click("Remove");
    p.frames(2);
    assert!(p.handle.borrow().scope.forget.is_some(), "asks first");
    p.click("iPad");
    p.frames(2);
    assert!(p.node("Resume").is_none(), "closed again");
}

/// Someone else's device: the request card offers the role once, a guest
/// gets nothing until playlists are ticked, and a tick shares one playlist
/// Read only (an untick takes it back).
#[test]
fn a_request_accepted_as_someone_else_shares_only_what_is_ticked() {
    use crate::sync_host::LibrarySource;
    use std::sync::{Arc, Mutex};

    let mut library = fades_library::Library::open_in_memory().expect("library");
    let list = library
        .create_node(None, fades_library::NodeKind::Playlist, "Road mix", None)
        .expect("playlist");
    library
        .sync_connection()
        .execute(
            "INSERT INTO tracks (path, title, uid) VALUES ('/m/a.mp3', 'A', 'u1')",
            [],
        )
        .expect("track");
    let track = library.track_by_uid("u1").expect("q").expect("row");
    library.add_to_playlist(list, &[track]).expect("add");
    let base = Config {
        library: LibrarySource::Shared(Arc::new(Mutex::new(library))),
        ..Config::offline()
    };
    let mut p = Page::with(PHONE, "guest", base);
    let other = fades_bep::DeviceId::from_bytes([9; 32]);
    let settings = p.s.fades_sync.clone();
    p.handle.borrow_mut().hear_request(
        &fades_bep::NodeEvent::PendingDevice {
            device: other,
            name: "Sam".into(),
            address: "192.168.1.20:50000".into(),
        },
        &settings,
    );
    p.frames(2);
    assert!(
        p.node("Accept as my own device").is_some(),
        "{:?}",
        p.texts()
    );
    p.click("Accept as someone else's");
    assert!(p.s.fades_sync.devices.is_empty(), "not one of my own");
    assert_eq!(p.s.fades_sync.guests.len(), 1);
    assert_eq!(p.s.fades_sync.guests[0].shares.len(), 0);
    assert!(p.shows("Someone else"), "{:?}", p.texts());
    assert!(p.shows("Nothing is shared with this device yet."));
    // The card opens with its tick list; nothing is ticked.
    p.click("Sam");
    assert!(p.shows("You share"), "{:?}", p.texts());
    assert!(!p.shows("Sam shares"), "it shares nothing: {:?}", p.texts());
    assert!(p.node("Road mix").is_some_and(|n| n.on == Some(false)));
    p.click("Road mix");
    let shares = &p.s.fades_sync.guests[0].shares;
    assert_eq!(shares.len(), 1, "{:?}", p.texts());
    assert_eq!(shares[0].access, crate::sync_host::guests::Access::Read);
    assert!(p.shows("1 playlist shared"), "{:?}", p.texts());
    assert!(p.node("Road mix").is_some_and(|n| n.on == Some(true)));
    // The level of a ticked list.
    p.click("Read and write");
    assert_eq!(
        p.s.fades_sync.guests[0].shares[0].access,
        crate::sync_host::guests::Access::ReadWrite
    );
    p.click("Read only");
    assert_eq!(
        p.s.fades_sync.guests[0].shares[0].access,
        crate::sync_host::guests::Access::Read
    );
    p.click("Road mix");
    assert!(p.s.fades_sync.guests[0].shares.is_empty(), "unticked");
}

/// What someone else shares shows on its card; what was declined can be
/// accepted there.
#[test]
fn a_declined_share_is_marked_and_can_be_accepted_on_the_card() {
    let mut p = Page::new(PHONE, "theirs");
    let sam = fades_bep::DeviceId::from_bytes([9; 32]);
    let own = p.handle.borrow().device_id().expect("id");
    p.s.fades_sync =
        p.s.fades_sync
            .with_guest_accepted(sam, "Sam", own)
            .expect("guest");
    let from = p.dir.join("share-in").join(sam.short_text());
    std::fs::create_dir_all(&from).expect("dir");
    let manifest = format!(
        r#"{{"fades_share":1,"host":"{sam}","host_name":"Sam","lists":[{{"key":"k","name":"Warm up","access":"read","since":3}}]}}"#
    );
    std::fs::write(from.join("share.json"), manifest).expect("manifest");
    let next = p
        .handle
        .borrow_mut()
        .follow_offers(&p.s.fades_sync, std::time::Instant::now());
    assert!(next.is_none(), "nothing is settled without an answer");
    p.s.fades_sync = p.s.fades_sync.with_answer(&sam.to_string(), "k", 3, false);
    p.frames(2);
    p.click("Sam");
    assert!(p.shows("Sam shares"), "{:?}", p.texts());
    assert!(p.shows("Warm up") && p.shows("Declined"), "{:?}", p.texts());
    p.click("Accept");
    assert!(p.s.fades_sync.guests[0].answers[0].accepted);
    p.frames(2);
    assert!(!p.shows("Declined"), "{:?}", p.texts());
    assert!(p.node("Accept").is_none(), "{:?}", p.texts());
}

/// Accept as my own device is what Accept always was.
#[test]
fn a_request_accepted_as_my_own_device_is_listed_as_before() {
    let mut p = Page::new(PHONE, "own-role");
    let other = fades_bep::DeviceId::from_bytes([8; 32]);
    let settings = p.s.fades_sync.clone();
    p.handle.borrow_mut().hear_request(
        &fades_bep::NodeEvent::PendingDevice {
            device: other,
            name: "iPad".into(),
            address: "192.168.1.20:50000".into(),
        },
        &settings,
    );
    p.frames(2);
    p.click("Accept as my own device");
    assert_eq!(p.s.fades_sync.devices.len(), 1);
    assert_eq!(p.s.fades_sync.guests.len(), 0);
}

/// This device's stored list is the picture of its last round: a
/// collection it no longer has is not offered under "This device".
#[test]
fn a_collection_this_device_no_longer_has_is_not_listed() {
    let mut p = Page::new(PHONE, "own-gone");
    let other = p.add_device(9);
    p.connect(9);
    p.handle
        .borrow_mut()
        .hear_catalog(&other, &Summary::default());
    let own = p.own().to_string();
    p.handle.borrow_mut().hear_catalog(&own, &summary());
    p.s.collections = crate::collections::Collections::default();
    p.handle.borrow_mut().scope.edit = None;
    p.frames(2);
    assert!(p.shows("Zed"), "its lists stay: {:?}", p.texts());
    assert!(!p.shows("Home"), "the removed collection: {:?}", p.texts());
    p.s.collections = p.s.collections.created("Home").expect("created");
    p.handle.borrow_mut().scope.edit = None;
    p.frames(2);
    assert!(p.shows("Home"), "a collection it has: {:?}", p.texts());
}
