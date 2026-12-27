//! What each deck remembers of its Overbridge box, for every layout and
//! across restarts: whether it is an Overbridge deck and the box it plays
//! (kept after the deck turns another type, so it takes that box again).
//! Kept with the decks' status, never synced to other devices (a deck's
//! boxes are this machine's). Pure: the boxes plugged in are handed in.

use fades_dn2::usb::BoxId;
use fades_engine::DECKS;
use serde::{Deserialize, Deserializer, Serialize};

use crate::i18n::tr;

/// Whether this system plays Overbridge boxes at all: a deck remembered as
/// an Overbridge deck comes back as one only here.
pub const PLAYS_BOXES: bool = cfg!(any(target_os = "macos", windows));

/// A box as the settings keep it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedBox {
    pub usb_pid: u16,
    pub serial: String,
    pub name: String,
    /// The box's own name, once read from it (`display_name`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
}

impl SavedBox {
    pub fn of(id: &BoxId) -> Self {
        Self {
            usb_pid: id.usb_pid,
            serial: id.serial.clone(),
            name: id.name.clone(),
            device_name: None,
        }
    }

    pub fn id(&self) -> BoxId {
        BoxId {
            usb_pid: self.usb_pid,
            serial: self.serial.clone(),
            name: self.name.clone(),
        }
    }
}

/// What one deck remembers.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OverbridgeDeck {
    /// The deck is an Overbridge deck.
    pub on: bool,
    /// The box it plays, or played last.
    #[serde(rename = "box")]
    pub saved: Option<SavedBox>,
    /// It let go of its box ("None" in its picker): it takes none by
    /// itself.
    pub without: bool,
}

/// The decks' memories as files hold them: a deck that cannot be read is
/// left as new, the others are kept (a file from before has none).
pub fn tolerant<'de, D: Deserializer<'de>>(d: D) -> Result<[OverbridgeDeck; DECKS], D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let items = value.as_array().cloned().unwrap_or_default();
    Ok(std::array::from_fn(|i| {
        items
            .get(i)
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    }))
}

/// Whether a deck remembered as `saved` comes back as an Overbridge deck
/// on a system that does (`here`) or does not play boxes. A deck whose box
/// is not plugged in comes back as one too, and waits for it.
pub fn comes_back(saved: &OverbridgeDeck, here: bool) -> bool {
    saved.on && here
}

/// The box a deck that turns Overbridge takes instead of the first free
/// one: the one it remembers. Matched by model and serial among those
/// `plugged` (twins can share a serial: the first is taken). Not plugged
/// in, it is taken anyway only when the deck `waits` for it (at start);
/// none when another deck plays it (`taken`) or nothing is remembered.
pub fn remembered_box(
    saved: Option<&SavedBox>,
    plugged: &[BoxId],
    taken: &dyn Fn(&BoxId) -> bool,
    waits: bool,
) -> Option<BoxId> {
    let want = saved?.id();
    let mut matching = plugged.iter().filter(|b| want.matches(b));
    let found = matching.next().cloned();
    if found.is_some() && matching.next().is_some() {
        log::info!(
            "Overbridge: several plugged boxes match the remembered {} {}: the first is taken",
            want.name,
            want.serial
        );
    }
    let id = match found {
        Some(id) => id,
        None if waits => want,
        None => return None,
    };
    (!taken(&id)).then_some(id)
}

/// The boxes' own names, once read from them, by `box_settings::key`
/// (twins that share a serial share theirs).
pub type Names = std::collections::BTreeMap<String, String>;

/// The box `id`'s own name among `names`, if it was read.
pub fn known<'a>(names: &'a Names, id: &BoxId) -> Option<&'a str> {
    names.get(&super::box_settings::key(id)).map(String::as_str)
}

/// A box's name on the deck: its own (`known`, read from the box) when
/// there is one, else its model's.
pub fn display_name(id: &BoxId, known: Option<&str>) -> String {
    known
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map_or_else(|| id.name.clone(), str::to_owned)
}

/// The most characters a box's own name has (the box keeps 31).
#[cfg(any(target_os = "macos", windows, test))]
pub const NAME_MAX: usize = 31;

/// What a name a box `model` tells becomes on the deck: trimmed and cut to
/// `NAME_MAX` characters; none when it is empty or the model's own name
/// (the box was given no name of its own).
#[cfg(any(target_os = "macos", windows, test))]
pub fn own_name(told: &str, model: &str) -> Option<String> {
    let name: String = told.trim().chars().take(NAME_MAX).collect();
    let name = name.trim_end();
    (!name.is_empty() && !name.eq_ignore_ascii_case(model.trim())).then(|| name.to_owned())
}

/// Whether the box `id` is among those `plugged`.
pub fn connected(id: &BoxId, plugged: &[BoxId]) -> bool {
    plugged.iter().any(|b| id.matches(b))
}

/// What the deck says while its box is not plugged in, once the boxes
/// plugged in are known (`listed`); none while it is there.
pub fn not_connected(
    chosen: Option<&BoxId>,
    plugged: &[BoxId],
    listed: bool,
    names: &Names,
) -> Option<String> {
    let id = chosen?;
    (listed && !connected(id, plugged)).then(|| {
        tr("{box} is not connected: plug it in to play it here")
            .replace("{box}", &display_name(id, known(names, id)))
    })
}

/// One entry of the deck's box picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerEntry {
    pub id: BoxId,
    pub connected: bool,
}

/// The deck's box picker: the boxes plugged in that play here, then the
/// deck's own box when it is not plugged in.
pub fn picker_entries(chosen: Option<&BoxId>, plugged: &[BoxId]) -> Vec<PickerEntry> {
    let mut entries: Vec<PickerEntry> = plugged
        .iter()
        .map(|id| PickerEntry {
            id: id.clone(),
            connected: true,
        })
        .collect();
    if let Some(id) = chosen.filter(|id| !connected(id, plugged)) {
        entries.push(PickerEntry {
            id: id.clone(),
            connected: false,
        });
    }
    entries
}

/// An entry's text in the picker.
pub fn picker_label(entry: &PickerEntry, plugged: &[BoxId], names: &Names) -> String {
    let label = super::box_label(&entry.id, plugged, known(names, &entry.id));
    if entry.connected {
        label
    } else {
        tr("{box} (not connected)").replace("{box}", &label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(usb_pid: u16, serial: &str, name: &str) -> BoxId {
        BoxId {
            usb_pid,
            serial: serial.into(),
            name: name.into(),
        }
    }

    const NOBODY: &dyn Fn(&BoxId) -> bool = &|_| false;

    #[test]
    fn a_deck_remembered_as_overbridge_comes_back_as_one_where_boxes_play() {
        let on = OverbridgeDeck {
            on: true,
            ..OverbridgeDeck::default()
        };
        assert!(comes_back(&on, true));
        assert!(!comes_back(&on, false), "never where no box plays");
        assert!(!comes_back(&OverbridgeDeck::default(), true));
    }

    #[test]
    fn the_remembered_box_is_found_by_model_and_serial() {
        let dn2 = id(0x0010, "000000000001", "Digitone II");
        let other = id(0x0010, "000000000002", "Digitone II");
        let syntakt = id(0x0020, "000000000001", "Syntakt");
        let saved = SavedBox::of(&dn2);
        let plugged = [syntakt.clone(), other.clone(), dn2.clone()];
        assert_eq!(
            remembered_box(Some(&saved), &plugged, NOBODY, false),
            Some(dn2.clone())
        );
        assert_eq!(
            remembered_box(Some(&saved), &[syntakt.clone(), other], NOBODY, false),
            None,
            "another box of the model is not it: the deck takes the first free one"
        );
        assert_eq!(remembered_box(None, &plugged, NOBODY, true), None);
    }

    #[test]
    fn twins_with_the_same_serial_give_the_first() {
        let a = id(0x0010, "000000000001", "Digitone II");
        let b = id(0x0010, "000000000001", "Digitone II · b");
        let saved = SavedBox::of(&a);
        assert_eq!(
            remembered_box(Some(&saved), &[b.clone(), a], NOBODY, false),
            Some(b)
        );
    }

    #[test]
    fn an_absent_box_is_waited_for_only_at_start_and_never_taken_from_a_deck() {
        let dn2 = id(0x0010, "000000000001", "Digitone II");
        let saved = SavedBox::of(&dn2);
        assert_eq!(
            remembered_box(Some(&saved), &[], NOBODY, true),
            Some(dn2.clone()),
            "at start the deck waits for it"
        );
        assert_eq!(remembered_box(Some(&saved), &[], NOBODY, false), None);
        let played = |b: &BoxId| b.usb_pid == 0x0010;
        assert_eq!(
            remembered_box(Some(&saved), &[dn2], &played, true),
            None,
            "another deck plays it"
        );
    }

    #[test]
    fn an_absent_box_says_so_once_the_boxes_are_known() {
        let dn2 = id(0x0010, "000000000001", "Digitone II");
        let text = not_connected(Some(&dn2), &[], true, &Names::new()).expect("a message");
        assert_eq!(
            text,
            "Digitone II is not connected: plug it in to play it here"
        );
        assert_eq!(
            not_connected(Some(&dn2), &[], false, &Names::new()),
            None,
            "not looked yet"
        );
        assert_eq!(
            not_connected(Some(&dn2), std::slice::from_ref(&dn2), true, &Names::new()),
            None
        );
        assert_eq!(not_connected(None, &[], true, &Names::new()), None);
        let any_dn2 = BoxId {
            serial: String::new(),
            ..dn2.clone()
        };
        assert_eq!(
            not_connected(Some(&dn2), &[any_dn2], true, &Names::new()),
            None,
            "a box offered by its port alone is it"
        );
    }

    #[test]
    fn the_picker_lists_the_plugged_boxes_then_the_absent_own_one() {
        let dn2 = id(0x0010, "000000000001", "Digitone II");
        let syntakt = id(0x0020, "9", "Syntakt");
        let plugged = [syntakt.clone()];
        let entries = picker_entries(Some(&dn2), &plugged);
        assert_eq!(
            entries,
            [
                PickerEntry {
                    id: syntakt.clone(),
                    connected: true
                },
                PickerEntry {
                    id: dn2.clone(),
                    connected: false
                },
            ]
        );
        assert_eq!(
            picker_label(&entries[0], &plugged, &Names::new()),
            "Syntakt"
        );
        assert_eq!(
            picker_label(&entries[1], &plugged, &Names::new()),
            "Digitone II (not connected)"
        );
        assert_eq!(picker_entries(Some(&syntakt), &plugged).len(), 1);
        assert_eq!(picker_entries(None, &[]), []);
    }

    #[test]
    fn the_name_shown_is_the_model_s_for_now() {
        let dn2 = id(0x0010, "1", "Digitone II");
        assert_eq!(display_name(&dn2, None), "Digitone II");
        assert_eq!(display_name(&dn2, Some(" ")), "Digitone II", "blank");
        assert_eq!(display_name(&dn2, Some("Digitone mots")), "Digitone mots");
        let names = Names::from([(
            super::super::box_settings::key(&dn2),
            "Digitone mots".into(),
        )]);
        assert_eq!(known(&names, &dn2), Some("Digitone mots"));
        assert_eq!(
            not_connected(Some(&dn2), &[], true, &names).as_deref(),
            Some("Digitone mots is not connected: plug it in to play it here")
        );
        assert_eq!(known(&names, &id(0x0010, "2", "Digitone II")), None);
    }

    #[test]
    fn a_told_name_is_trimmed_cut_and_none_when_empty_or_the_model_s() {
        let model = "Digitone II";
        assert_eq!(own_name("", model), None);
        assert_eq!(own_name("   ", model), None);
        assert_eq!(own_name("Digitone II", model), None, "no name given");
        assert_eq!(own_name(" digitone ii ", model), None);
        assert_eq!(
            own_name(" Digitone II mots ", model).as_deref(),
            Some("Digitone II mots")
        );
        let long = "A box with a name far longer than the box keeps";
        let cut = own_name(long, model).unwrap();
        assert_eq!(cut.chars().count(), NAME_MAX);
        assert!(long.starts_with(&cut));
        assert_eq!(
            own_name("Ébène—très-long-nom-de-boîte-à-rythmes", model)
                .unwrap()
                .chars()
                .count(),
            NAME_MAX,
            "characters, not bytes"
        );
    }

    #[test]
    fn memories_read_deck_by_deck_and_from_files_without_them() {
        #[derive(Deserialize)]
        struct File {
            #[serde(deserialize_with = "tolerant", default)]
            decks: [OverbridgeDeck; DECKS],
        }
        let text = r#"{"decks": [{"on": true, "box": {"usb_pid": 16, "serial": "1", "name": "Digitone II"}},
            {"on": "garbage"}, {"box": null}]}"#;
        let file: File = serde_json::from_str(text).unwrap();
        assert!(file.decks[0].on);
        assert_eq!(file.decks[0].saved.as_ref().unwrap().name, "Digitone II");
        assert_eq!(file.decks[1], OverbridgeDeck::default(), "unreadable: new");
        assert_eq!(file.decks[2], OverbridgeDeck::default());
        let none: File = serde_json::from_str("{}").unwrap();
        assert_eq!(
            none.decks,
            std::array::from_fn(|_| OverbridgeDeck::default())
        );
        let broken: File = serde_json::from_str(r#"{"decks": 5}"#).unwrap();
        assert_eq!(broken.decks, none.decks);
        let saved = serde_json::to_string(&file.decks[0]).unwrap();
        assert!(saved.contains("\"box\""), "{saved}");
    }
}
