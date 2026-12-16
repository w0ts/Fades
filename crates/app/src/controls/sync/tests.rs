use fades_control::device::Device;
use fades_control::table::{self, For, no_native};
use fades_control::{Action, Input, Interaction, Mapping, MappingSet, MidiKind};

use super::*;

fn note(n: u8) -> Input {
    Input::Midi {
        channel: 0,
        kind: MidiKind::Note,
        number: n,
    }
}

fn row(n: u8, action: Action, port: Option<&str>) -> Mapping {
    Mapping {
        port: port.map(str::to_owned),
        ..Mapping::new(note(n), action, Interaction::Trigger)
    }
}

/// A keyboard (stock table, then a custom copy in use) and a generic MIDI
/// controller on port "G" with one row.
fn controls() -> Controls {
    let mut set = MappingSet {
        mappings: MappingSet::default_keyboard(),
        ..MappingSet::default()
    };
    set.devices.push(Device::keyboard());
    set.devices.push(Device::midi(
        "Generic MIDI",
        Some("G".into()),
        Some("G".into()),
    ));
    set.mappings
        .push(row(1, Action::Cue { deck: 1 }, Some("G")));
    let mut c = Controls::detached_with(set);
    c.sync_tables();
    let keyboard = c
        .set
        .tables
        .iter()
        .position(|t| t.untouched)
        .expect("the keyboard's stock table");
    let owns = no_native;
    c.set.duplicate_table(keyboard, &owns).expect("a copy");
    c
}

fn midi_key() -> String {
    key_of(&For::Midi, "Generic MIDI", "Generic MIDI")
}

fn midi_text(c: &Controls, rows: Vec<Mapping>) -> String {
    let mut other = c.set.clone();
    let owner = other
        .devices
        .iter()
        .find(|d| d.name == "Generic MIDI")
        .map(|d| Owner::Device(d.id))
        .unwrap();
    let t = other.active_table(&owner).unwrap();
    other.tables[t].active = false;
    other.tables[t].mappings = rows;
    other.export_table(t, &no_native).unwrap()
}

#[test]
fn the_items_are_the_persons_own_tables_without_ports_or_stock_ones() {
    let c = controls();
    let items = c.sync_items();
    let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert!(keys.contains(&midi_key().as_str()));
    assert!(
        keys.iter()
            .any(|k| k.to_lowercase().contains("keyboard copy")),
        "the custom copy of the keyboard's table"
    );
    for item in &items {
        let file = table::parse(&item.text).unwrap();
        assert!(
            file.mappings
                .iter()
                .all(|m| m.port.is_none() && m.device.is_none())
        );
        assert!(!item.text.contains("\"port\""), "no port in {}", item.key);
    }
    assert_eq!(c.set.tables.iter().filter(|t| t.untouched).count(), 1);
}

#[test]
fn keys_name_a_table_by_controller_and_name_and_read_back() {
    let key = key_of(&For::Midi, "Pad/Pro: v2", "My table");
    assert_eq!(parts_of(&key), Some(("midi", "Pad/Pro: v2", "My table")));
    assert_eq!(label_of(&key), "My table (Pad/Pro: v2)");
    let keyboard = key_of(&For::Keyboard, "ignored", "Keys");
    assert_eq!(parts_of(&keyboard), Some(("keyboard", "", "Keys")));
    assert_eq!(label_of(&keyboard), "Keys (keyboard)");
    let native = key_of(&For::Native("Model".into()), "", "Mine");
    assert_eq!(parts_of(&native), Some(("native", "Model", "Mine")));
    assert_eq!(parts_of("no separators"), None);
}

#[test]
fn a_table_of_the_same_controller_and_name_is_replaced_where_it_stands() {
    let mut c = controls();
    let before_rows = c.set.mappings.len();
    let text = midi_text(&c, vec![row(5, Action::Sync { deck: 0 }, None)]);
    let used_before = c
        .set
        .tables
        .iter()
        .position(|t| t.name == "Generic MIDI")
        .unwrap();
    let done = c.sync_replace(&[TableItem {
        key: midi_key(),
        text,
    }]);
    assert_eq!(done.skipped, Vec::new());
    assert_eq!(done.added, Vec::<String>::new());
    assert_eq!(done.before.len(), 1, "the old table is kept for the backup");
    assert!(done.before[0].text.contains("\"Cue\""));
    let used_after = c
        .set
        .tables
        .iter()
        .position(|t| t.name == "Generic MIDI")
        .unwrap();
    assert_eq!(used_before, used_after, "no table was added");
    assert!(c.set.tables[used_after].active, "still in use");
    assert_eq!(c.set.mappings.len(), before_rows);
    let live = c
        .set
        .mappings
        .iter()
        .find(|m| m.input == note(5) && m.action == Action::Sync { deck: 0 })
        .expect("the new row is live");
    assert_eq!(live.port.as_deref(), Some("G"), "on this device's own port");
    assert!(
        !c.set
            .mappings
            .iter()
            .any(|m| m.port.as_deref() == Some("G") && m.action == Action::Cue { deck: 1 })
    );
}

#[test]
fn a_new_table_is_added_beside_the_others_and_not_put_in_use() {
    let mut c = controls();
    let text = midi_text(&c, vec![row(9, Action::Sync { deck: 1 }, None)])
        .replace("\"name\": \"Generic MIDI\"", "\"name\": \"Club night\"");
    let tables_before = c.set.tables.len();
    let done = c.sync_replace(&[TableItem {
        key: key_of(&For::Midi, "Generic MIDI", "Club night"),
        text,
    }]);
    assert_eq!(done.added.len(), 1);
    assert_eq!(done.before, Vec::new());
    assert_eq!(c.set.tables.len(), tables_before + 1);
    let added = c
        .set
        .tables
        .iter()
        .find(|t| t.name == "Club night")
        .unwrap();
    assert!(!added.active);
    assert_eq!(added.mappings.len(), 1);
    // Undoing takes the added table away and puts nothing else back.
    let undone = c.sync_restore(&done);
    assert_eq!(undone.skipped, Vec::new());
    assert_eq!(c.set.tables.len(), tables_before);
}

#[test]
fn restoring_puts_the_replaced_table_back() {
    let mut c = controls();
    let original = c.sync_items();
    let text = midi_text(&c, vec![row(5, Action::Sync { deck: 0 }, None)]);
    let done = c.sync_replace(&[TableItem {
        key: midi_key(),
        text,
    }]);
    assert_ne!(c.sync_items(), original);
    c.sync_restore(&done);
    assert_eq!(c.sync_items(), original);
}

#[test]
fn a_table_for_a_controller_this_device_does_not_have_is_skipped_with_the_reason() {
    let mut c = controls();
    let text = midi_text(&c, Vec::new()).replace("Generic MIDI", "Other Pad");
    let tables = c.set.tables.clone();
    let done = c.sync_replace(&[TableItem {
        key: key_of(&For::Midi, "Other Pad", "Other Pad"),
        text,
    }]);
    assert!(!done.changed());
    assert_eq!(done.skipped.len(), 1);
    assert!(done.skipped[0].1.contains("no controller of that name"));
    assert_eq!(c.set.tables, tables, "nothing changed");
    // A native controller this device has no table for: the same.
    let native =
        midi_text(&c, Vec::new()).replace("\"for\": \"Midi\"", "\"for\": {\"Native\": \"Model\"}");
    let done = c.sync_replace(&[TableItem {
        key: key_of(&For::Native("Model".into()), "", "Generic MIDI"),
        text: native,
    }]);
    assert!(!done.changed(), "{done:?}");
    // Unreadable text is skipped, not a crash.
    let bad = c.sync_replace(&[TableItem {
        key: midi_key(),
        text: "not json".into(),
    }]);
    assert_eq!(bad.skipped.len(), 1);
}

#[test]
fn the_stock_table_is_never_replaced() {
    let mut c = controls();
    let stock = c
        .set
        .tables
        .iter()
        .find(|t| t.untouched)
        .unwrap()
        .name
        .clone();
    let text = midi_text(&c, Vec::new())
        .replace("\"for\": \"Midi\"", "\"for\": \"Keyboard\"")
        .replace(
            "\"name\": \"Generic MIDI\"",
            &format!("\"name\": \"{stock}\""),
        );
    let before = c.set.tables.clone();
    let done = c.sync_replace(&[TableItem {
        key: key_of(&For::Keyboard, "", &stock),
        text,
    }]);
    assert!(!done.changed());
    assert_eq!(c.set.tables, before);
}

#[test]
fn sharing_strips_comments_and_refuses_anything_that_looks_personal() {
    let c = controls();
    let clean = midi_text(&c, vec![row(5, Action::Sync { deck: 0 }, None)]);
    let mut value: serde_json::Value = serde_json::from_str(&clean).unwrap();
    value["mappings"][0]["comment"] = "my note to self".into();
    let shared = for_sharing(&value.to_string()).unwrap();
    assert!(!shared.contains("my note"), "comments never leave");
    assert!(shared.contains("Sync"), "the rows stay");
    assert!(table::parse(&shared).is_ok());
    for personal in [
        "/Users/someone/Music/x.wav",
        "C:\\Users\\someone\\a",
        "see mail me@example.com",
        "file:///tmp/a",
        "/Volumes/Backup/a",
        "~/Music",
    ] {
        let mut dirty = value.clone();
        dirty["mappings"][0]["script"] = personal.into();
        assert!(for_sharing(&dirty.to_string()).is_err(), "{personal}");
        let mut named = value.clone();
        named["name"] = personal.into();
        assert!(for_sharing(&named.to_string()).is_err(), "name {personal}");
    }
    assert!(for_sharing("{ not json").is_err());
    // Words that are not paths pass: a division, a version, a name.
    let mut fine = value.clone();
    fine["mappings"][0]["script"] = "let a = 3 / 4; // v2".into();
    assert!(for_sharing(&fine.to_string()).is_ok());
}
