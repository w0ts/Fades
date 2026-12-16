//! Two devices of one person that exchange their settings round after round:
//! after one exchange both are quiet, whatever the one cannot read or use of
//! what the other has. The apps are whole and offline; the settings files
//! are copied between two folders in place of the network.

use std::path::{Path, PathBuf};

use fades_control::table::{Owner, Table};
use fades_control::{Action, Input, Interaction, Mapping};
use fades_syncdata::settings::{CAT_MAPPINGS, CAT_PREFS, clear_seen, take_seen};
use fades_syncdata::{Change, Item, Ledger, SettingsPack, SettingsStore, Switches};

use super::Harness;
use crate::features::Feature;
use crate::sync_host::items;

const NATIVE: &str = "Kontrol S4 MK2";

struct Device {
    h: Harness,
    id: &'static str,
    ledger: Ledger,
    /// What the round that runs took along.
    taken: items::Snapshot,
}

impl Device {
    fn new(id: &'static str) -> Self {
        let mut d = Self {
            h: Harness::new(id),
            id,
            ledger: Ledger::default(),
            taken: items::Snapshot::default(),
        };
        d.h.frame();
        d.keyboard();
        d
    }

    fn root(&self) -> PathBuf {
        self.h.dir.join("fades-settings")
    }

    fn pack(&self) -> SettingsPack {
        SettingsPack::new(self.id, self.root(), Switches::default())
    }

    /// The first half of a round: how many files were written.
    fn export(&mut self, now: u64) -> usize {
        self.taken = self.h.app.sync_snapshot();
        take_seen(&self.root(), &mut self.ledger);
        let done = self
            .pack()
            .export(&self.taken, &mut self.ledger, now)
            .unwrap();
        clear_seen(&self.root());
        // As it is stored: nothing of it may depend on what is in memory.
        let stored = serde_json::to_string(&self.ledger).unwrap();
        self.ledger = serde_json::from_str(&stored).unwrap();
        done.written + done.deleted
    }

    /// The second half: what arrived waits for the next frame.
    fn import(&mut self) -> usize {
        let got = self.pack().import(&mut self.ledger).unwrap();
        self.taken.apply(&got.changes).unwrap();
        let arrived = self.taken.take();
        let (backups, root) = (self.h.dir.join("Backups"), self.root());
        let mut host = self.h.app.sync.borrow_mut();
        host.arrive_from(arrived, backups, Some(root));
        got.changes.len()
    }

    /// The item files this device wrote, or has from the other.
    fn file(&self, from: &str, category: &str, name: &str) -> Option<serde_json::Value> {
        let name = items::mapping_name(name);
        let dir = self.root().join("settings").join(from).join(category);
        let text = std::fs::read(dir.join(format!("{name}.json"))).ok()?;
        serde_json::from_slice(&text).ok()
    }

    fn tables(&self) -> Vec<String> {
        let set = &self.h.app.controls.as_ref().unwrap().set;
        let own = set.tables.iter().filter(|t| !t.untouched);
        own.map(|t| t.name.clone()).collect()
    }

    fn add_table(&mut self, owner: Owner, name: &str) {
        let set = &mut self.h.app.controls.as_mut().unwrap().set;
        let id = set.tables.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        set.tables.push(Table {
            id,
            owner,
            name: name.to_owned(),
            stock: None,
            untouched: false,
            active: false,
            mappings: vec![Mapping::new(
                Input::Key("Z".into()),
                Action::PlayPause { deck: 0 },
                Interaction::Trigger,
            )],
            outputs: Vec::new(),
        });
    }

    fn keyboard(&mut self) -> Owner {
        let controls = self.h.app.controls.as_mut().unwrap();
        controls.set.sync_tables(&[]);
        controls.set.owner_of(0).unwrap()
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(e.file_name());
        if e.path().is_dir() {
            copy(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

fn exchange(a: &Device, b: &Device) {
    for (from, to) in [(a, b), (b, a)] {
        let own = Path::new("settings").join(from.id);
        copy(&from.root().join(&own), &to.root().join(&own));
    }
}

/// `rounds` rounds of both devices at once, from `now` on; how many files
/// each round wrote. `at_once`: the next round begins in the frame the last
/// one ended, before what arrived was put in.
fn rounds(a: &mut Device, b: &mut Device, now: u64, n: u64, at_once: bool) -> Vec<usize> {
    let mut wrote = Vec::new();
    for i in 0..n {
        let now = now + i * 7_000;
        wrote.push(a.export(now) + b.export(now + 10));
        if at_once && i > 0 {
            a.h.frame();
            b.h.frame();
        }
        exchange(a, b);
        a.import();
        b.import();
        if !at_once {
            a.h.frame();
            b.h.frame();
        }
    }
    a.h.frame();
    b.h.frame();
    wrote
}

fn pair() -> (Device, Device) {
    let (mut a, mut b) = (Device::new("MAC"), Device::new("PAD"));
    rounds(&mut a, &mut b, 1_000, 2, false);
    (a, b)
}

/// The next round begins in the same frame the last one ended: what it takes
/// along is from before the arrived changes, and is no edit.
#[test]
fn rounds_one_after_another_settle() {
    let (mut a, mut b) = pair();
    a.h.app.settings.quantize = !b.h.app.settings.quantize;
    let keyboard = b.keyboard();
    b.add_table(keyboard, "Keys");
    let wanted = a.h.app.settings.quantize;
    let wrote = rounds(&mut a, &mut b, 100_000, 5, true);
    assert_eq!(wrote[1..], [0, 0, 0, 0], "{wrote:?}");
    assert_eq!(b.h.app.settings.quantize, wanted);
    assert_eq!(a.h.app.settings.quantize, wanted);
    assert!(a.tables().contains(&"Keys".to_owned()));
}

/// A mapping for a controller only one of the two knows stays on the one
/// that has it, and is not deleted by the one that has no use for it.
#[test]
fn a_mapping_the_other_device_has_no_controller_for_is_not_deleted() {
    let (mut a, mut b) = pair();
    a.add_table(Owner::Native(NATIVE.into()), "Mine");
    let wrote = rounds(&mut a, &mut b, 100_000, 4, false);
    assert_eq!(wrote, [1, 0, 0, 0]);
    assert!(a.tables().contains(&"Mine".to_owned()));
    assert!(!b.tables().contains(&"Mine".to_owned()));
}

/// The cards of Next are kept by the library's view: what arrived reaches
/// it, instead of being written back as it was.
#[test]
fn every_preferences_page_is_taken_as_it_came() {
    let (mut a, mut b) = pair();
    let s = &mut a.h.app.settings;
    s.features = s.features.with(Feature::Timecode, false);
    s.bend_sensitivity = 73.3;
    s.row_height += 1.0;
    let cards = &mut a.h.app.browser.suggestions.matching.settings;
    cards.card_mut("bpm").strength = 37;
    b.h.app
        .browser
        .suggestions
        .matching
        .settings
        .card_mut("key")
        .strength = 12;
    b.h.frame();
    a.h.frame();
    let wrote = rounds(&mut a, &mut b, 100_000, 4, false);
    assert_eq!(wrote[1..], [0, 0, 0], "{wrote:?}");
    for page in &crate::wifi_sync::portable::PORTABLE {
        assert_eq!(
            crate::wifi_sync::portable::values(&a.h.app.settings, page),
            crate::wifi_sync::portable::values(&b.h.app.settings, page),
            "{}",
            page.id
        );
    }
}

/// Rows and values of a later version: the device that cannot read them
/// does not write the item again without them.
#[test]
fn what_one_device_cannot_read_is_not_written_back_without_it() {
    let (mut a, mut b) = pair();
    let keyboard = a.keyboard();
    a.add_table(keyboard, "Keys");
    a.export(100_000);
    exchange(&a, &b);
    let key = a.h.app.controls.as_ref().unwrap().sync_items()[0]
        .key
        .clone();
    let name = items::mapping_name(&key);
    let mut text: serde_json::Value = serde_json::from_slice(&payload(&a, "MAC", &name)).unwrap();
    let later = serde_json::json!({"input": {"Key": "Y"}, "action": {"action": "SomethingNew"}});
    text["mappings"].as_array_mut().unwrap().push(later);
    let item = Item {
        category: CAT_MAPPINGS.into(),
        name: name.clone(),
        bytes: serde_json::to_vec_pretty(&text).unwrap(),
    };
    // A third device with a later version wrote both.
    let page = serde_json::json!({"v": 1, "page": "features",
        "values": {"features": ["Timecode", "SomethingNew"]}});
    let prefs = Item {
        category: CAT_PREFS.into(),
        name: "features".into(),
        bytes: page.to_string().into_bytes(),
    };
    let mut ledger = Ledger::default();
    SettingsPack::new("NEW", b.root(), Switches::default())
        .export(&Later(vec![item, prefs]), &mut ledger, 200_000)
        .unwrap();
    b.import();
    b.h.frame();
    assert!(!b.h.app.settings.features.on(Feature::Timecode));
    assert!(b.tables().contains(&"Keys".to_owned()));
    assert_eq!(b.export(300_000), 0, "nothing was edited here");
    // An edit here goes out with what this version cannot read, unchanged.
    let s = &mut b.h.app.settings;
    s.features = s.features.with(Feature::LiveKey, false);
    let keys = b.h.app.controls.as_mut().unwrap();
    let table = keys.set.tables.iter_mut().find(|t| t.name == "Keys");
    table.unwrap().mappings[0].input = Input::Key("X".into());
    assert_eq!(b.export(400_000), 2);
    let sent: serde_json::Value = serde_json::from_slice(&payload(&b, "PAD", &name)).unwrap();
    assert_eq!(sent["mappings"].as_array().unwrap().len(), 2);
    assert_eq!(sent["mappings"][0]["input"]["Key"], "X");
    assert_eq!(sent["mappings"][1]["input"]["Key"], "Y", "the unread row");
    let page = b.file("PAD", CAT_PREFS, "features").unwrap();
    let page: serde_json::Value = serde_json::from_slice(&data(&page)).unwrap();
    assert_eq!(
        page["values"]["features"],
        serde_json::json!(["LiveKey", "Timecode", "SomethingNew"])
    );
    assert_eq!(b.export(500_000), 0, "and once");
}

/// The items of a device with a later version.
struct Later(Vec<Item>);

impl SettingsStore for Later {
    fn items(&self) -> Vec<Item> {
        self.0.clone()
    }

    fn apply(&self, _: &[Change]) -> Result<(), String> {
        Ok(())
    }
}

/// A preference edited while a round runs is later than what the round
/// brings: it stays, and goes to the other device.
#[test]
fn an_edit_made_while_a_round_runs_is_kept_and_sent() {
    let (mut a, mut b) = pair();
    a.h.app.settings.bend_sensitivity = 50.0;
    a.export(100_000);
    b.export(100_010);
    exchange(&a, &b);
    b.h.app.settings.bend_sensitivity = 80.0;
    b.import();
    b.h.frame();
    let kept = |d: &Device| d.h.app.settings.bend_sensitivity.to_bits();
    assert_eq!(kept(&b), 80f64.to_bits());
    let wrote = rounds(&mut a, &mut b, 200_000, 3, false);
    assert_eq!(wrote, [1, 0, 0]);
    assert_eq!(kept(&a), 80f64.to_bits());
}

/// Edited on both while apart: the later export wins on both, once.
#[test]
fn edits_on_both_sides_end_in_the_later_one() {
    let (mut a, mut b) = pair();
    a.h.app.settings.bend_sensitivity = 50.0;
    b.h.app.settings.bend_sensitivity = 80.0;
    let wrote = rounds(&mut a, &mut b, 200_000, 4, true);
    assert_eq!(wrote, [2, 0, 0, 0]);
    for d in [&a, &b] {
        assert_eq!(d.h.app.settings.bend_sensitivity.to_bits(), 80f64.to_bits());
    }
}

/// The person deletes a mapping: it goes on the other device too, once.
#[test]
fn a_mapping_the_person_deletes_goes_everywhere() {
    let (mut a, mut b) = pair();
    let keyboard = a.keyboard();
    a.add_table(keyboard, "Keys");
    rounds(&mut a, &mut b, 100_000, 2, false);
    assert!(b.tables().contains(&"Keys".to_owned()));
    let set = &mut a.h.app.controls.as_mut().unwrap().set;
    set.tables.retain(|t| t.name != "Keys");
    let wrote = rounds(&mut a, &mut b, 200_000, 3, true);
    assert_eq!(wrote, [1, 0, 0]);
    assert!(!a.tables().contains(&"Keys".to_owned()));
    assert!(!b.tables().contains(&"Keys".to_owned()));
}

/// Two tables of one name under one controller cannot be told apart by the
/// other device: one travels, and it is not written again each round.
#[test]
fn two_tables_of_one_name_settle() {
    let (mut a, mut b) = pair();
    let keyboard = a.keyboard();
    a.add_table(keyboard.clone(), "Keys");
    a.add_table(keyboard, "Keys");
    let set = &mut a.h.app.controls.as_mut().unwrap().set;
    set.tables.last_mut().unwrap().mappings.clear();
    let wrote = rounds(&mut a, &mut b, 100_000, 3, false);
    assert_eq!(wrote, [1, 0, 0]);
}

/// The settings as they read back after a restart are the ones said to be
/// taken in: an effect list of another version is brought to this one's at
/// once, not at the next start.
#[test]
fn a_restart_after_taking_in_a_change_is_no_edit() {
    let mut b = Device::new("PAD");
    let page = serde_json::json!({"v": 1, "page": "effects",
        "values": {"fx_selection": ["Delay", "Delay"], "fx_catalogue": ["Delay"]}});
    let item = Item {
        category: CAT_PREFS.into(),
        name: "effects".into(),
        bytes: page.to_string().into_bytes(),
    };
    b.export(1_000);
    SettingsPack::new("OLD", b.root(), Switches::default())
        .export(&Later(vec![item]), &mut Ledger::default(), 200_000)
        .unwrap();
    assert_eq!(b.import(), 1);
    b.h.frame();
    let text = b.h.app.settings.to_json().unwrap();
    b.h.app.settings = crate::prefs::Settings::from_json(&text).0.into_loaded();
    assert_eq!(b.export(300_000), 0);
}

fn payload(d: &Device, from: &str, name: &str) -> Vec<u8> {
    data(&d.file(from, CAT_MAPPINGS, name).expect("the file"))
}

fn data(file: &serde_json::Value) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(file["data"].as_str().unwrap())
        .unwrap()
}

/// A mapping renamed on one device keeps its place on the other: one table
/// under the new name, still in use.
#[test]
fn a_renamed_mapping_stays_in_use() {
    let (mut a, mut b) = pair();
    let keyboard = a.keyboard();
    a.add_table(keyboard, "Keys Z");
    rounds(&mut a, &mut b, 100_000, 2, false);
    let set = |d: &mut Device| d.h.app.controls.as_mut().unwrap().set.clone();
    let mut used = set(&mut b);
    let index = used.tables.iter().position(|t| t.name == "Keys Z").unwrap();
    used.activate_table(index, &fades_control::table::no_native);
    b.h.app.controls.as_mut().unwrap().set = used;
    assert_eq!(b.export(150_000), 0, "putting it in use is no edit");
    let tables = &mut a.h.app.controls.as_mut().unwrap().set.tables;
    let table = tables.iter_mut().find(|t| t.name == "Keys Z").unwrap();
    table.name = "Keys A".into();
    let wrote = rounds(&mut a, &mut b, 200_000, 4, true);
    assert_eq!(wrote, [2, 0, 0, 0], "the new name and the removal");
    let own: Vec<_> = set(&mut b)
        .tables
        .into_iter()
        .filter(|t| !t.untouched)
        .collect();
    assert_eq!(own.len(), 1);
    assert_eq!((own[0].name.as_str(), own[0].active), ("Keys A", true));
}
