//! Mappings, kits and portable preferences as Fades Sync items, and back.
//!
//! The app's things live on the screen's thread, and a round runs on a
//! worker: so the items are taken before a round starts ([`Snapshot`]) and
//! the changes that arrive are queued, then put in on the screen's thread
//! (`app/fades_sync.rs`). Preferences travel by the allowlist of
//! `wifi_sync::portable`, one item per page.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use fades_syncdata::settings::{CAT_KITS, CAT_MAPPINGS, CAT_PREFS};
use fades_syncdata::{Change, Item, SettingsStore};

use crate::controls::sync::TableItem;
use crate::kits::sync as kit_sync;
use crate::prefs::Settings;
use crate::wifi_sync::portable::{self, PORTABLE};

/// A mapping's key holds a separator that is not a file name character:
/// items carry it as hex.
pub(crate) fn mapping_name(key: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    key.bytes()
        .flat_map(|b| [HEX[usize::from(b >> 4)], HEX[usize::from(b & 0x0f)]])
        .map(char::from)
        .collect()
}

/// The key back from [`mapping_name`]; `None` for anything else.
pub(crate) fn mapping_key(name: &str) -> Option<String> {
    if !name.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..name.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(name.get(i..i + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

/// The items of this device, for the categories that are on.
pub(crate) fn collect(
    switches: fades_syncdata::Switches,
    mappings: &[TableItem],
    kits_dir: Option<&Path>,
    settings: &Settings,
) -> Vec<Item> {
    let mut items = Vec::new();
    if switches.mappings {
        items.extend(mappings.iter().map(|t| Item {
            category: CAT_MAPPINGS.to_owned(),
            name: mapping_name(&t.key),
            bytes: t.text.clone().into_bytes(),
        }));
    }
    if switches.kits
        && let Some(dir) = kits_dir
    {
        items.extend(kit_sync::ids_in(dir).into_iter().filter_map(|id| {
            let bytes = kit_sync::bundle_in(dir, &id).ok()?;
            Some(Item {
                category: CAT_KITS.to_owned(),
                name: id,
                bytes,
            })
        }));
    }
    if switches.prefs {
        let all = portable::all_fields(settings);
        items.extend(PORTABLE.iter().map(|page| Item {
            category: CAT_PREFS.to_owned(),
            name: page.id.to_owned(),
            bytes: portable::encode_values(page, portable::values_of(&all, page)),
        }));
    }
    items
}

/// The items taken before a round, and the changes the round brought.
#[derive(Debug, Default)]
pub(crate) struct Snapshot {
    items: Vec<Item>,
    arrived: Mutex<Vec<Change>>,
}

impl Snapshot {
    pub fn new(items: Vec<Item>) -> Self {
        Self {
            items,
            arrived: Mutex::new(Vec::new()),
        }
    }

    /// The changes to put in, once.
    pub fn take(&self) -> Vec<Change> {
        std::mem::take(&mut *self.arrived.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl SettingsStore for Snapshot {
    fn items(&self) -> Vec<Item> {
        self.items.clone()
    }

    fn apply(&self, changes: &[Change]) -> Result<(), String> {
        self.arrived
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(changes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mapping_key_travels_as_a_file_name_and_back() {
        let key =
            crate::controls::sync::key_of(&fades_control::table::For::Midi, "DDJ/400", "My table");
        let name = mapping_name(&key);
        assert!(name.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(mapping_key(&name).as_deref(), Some(key.as_str()));
        assert_eq!(mapping_key("abc"), None);
        assert_eq!(mapping_key("zz"), None);
    }

    #[test]
    fn only_the_categories_switched_on_are_items() {
        let settings = Settings::default();
        let tables = [TableItem {
            key: "k".into(),
            text: "t".into(),
        }];
        let all = fades_syncdata::Switches::default();
        let items = collect(all, &tables, None, &settings);
        assert!(items.iter().any(|i| i.category == CAT_MAPPINGS));
        assert_eq!(
            items.iter().filter(|i| i.category == CAT_PREFS).count(),
            PORTABLE.len()
        );
        let none = fades_syncdata::Switches {
            mappings: false,
            kits: false,
            prefs: false,
        };
        assert_eq!(collect(none, &tables, None, &settings), Vec::new());
    }

    #[test]
    fn changes_wait_for_the_screen_and_are_taken_once() {
        let snap = Snapshot::new(Vec::new());
        let change = Change::Delete {
            category: CAT_KITS.into(),
            name: "x".into(),
        };
        snap.apply(std::slice::from_ref(&change)).expect("queued");
        assert_eq!(snap.take(), vec![change]);
        assert_eq!(snap.take(), Vec::new());
    }
}
