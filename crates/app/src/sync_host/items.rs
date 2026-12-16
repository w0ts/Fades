//! Mappings, kits and portable preferences as Fades Sync items, and back.
//!
//! The app's things live on the screen's thread, and a round runs on a
//! worker: so the items are taken before a round starts ([`Snapshot`]) and
//! the changes that arrive are queued, then put in on the screen's thread
//! (`app/fades_sync.rs`). Preferences travel by the allowlist of
//! `wifi_sync::portable`, one item per page.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use fades_syncdata::settings::{CAT_KITS, CAT_MAPPINGS, CAT_PREFS, hash_of};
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

/// This device's own mapping tables, for a round.
#[derive(Debug, Default)]
pub(crate) struct Mappings {
    pub items: Vec<TableItem>,
    /// Tables that are here but cannot be written out now (their driver does
    /// not run): never taken for removed.
    pub kept: Vec<String>,
}

/// The app's things as a round finds them: taken on the screen's thread,
/// made into items on the round's.
#[derive(Debug, Default)]
pub(crate) struct Snapshot {
    pub switches: fades_syncdata::Switches,
    /// `None` while the mappings are not open.
    pub mappings: Option<Mappings>,
    pub kits_dir: Option<PathBuf>,
    pub settings: Settings,
    /// The hash of every item the round took.
    held: Mutex<BTreeMap<(String, String), String>>,
    arrived: Mutex<Vec<Arrived>>,
}

/// A change a round brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Arrived {
    pub change: Change,
    /// The hash of what the round took for the item (empty for nothing):
    /// when the app holds something else by now, the person edited it.
    pub held: Option<String>,
}

fn name_of(change: &Change) -> (String, String) {
    match change {
        Change::Put(i) => (i.category.clone(), i.name.clone()),
        Change::Delete { category, name } => (category.clone(), name.clone()),
    }
}

impl Snapshot {
    pub fn new(
        switches: fades_syncdata::Switches,
        mappings: Option<Mappings>,
        kits_dir: Option<PathBuf>,
        settings: Settings,
    ) -> Self {
        Self {
            switches,
            mappings,
            kits_dir,
            settings,
            ..Self::default()
        }
    }

    /// The changes to put in, once.
    pub fn take(&self) -> Vec<Arrived> {
        std::mem::take(&mut *self.arrived.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn collect(&self) -> Vec<Item> {
        let mut items = Vec::new();
        if self.switches.mappings
            && let Some(mappings) = &self.mappings
        {
            items.extend(mappings.items.iter().map(|t| Item {
                category: CAT_MAPPINGS.to_owned(),
                name: mapping_name(&t.key),
                bytes: t.text.clone().into_bytes(),
            }));
        }
        if self.switches.kits
            && let Some(dir) = &self.kits_dir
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
        if self.switches.prefs {
            let all = portable::all_fields(&self.settings);
            items.extend(PORTABLE.iter().map(|page| Item {
                category: CAT_PREFS.to_owned(),
                name: page.id.to_owned(),
                bytes: portable::encode_values(page, portable::values_of(&all, page)),
            }));
        }
        items
    }
}

/// An edited item with what this version cannot read of `last` (the version
/// it was made from) put back, unchanged; the item as it is when there is
/// nothing of the kind.
pub(crate) fn carried(category: &str, name: &str, now: &[u8], last: &[u8]) -> Vec<u8> {
    let carried = match category {
        CAT_MAPPINGS => crate::controls::sync::carried(now, last),
        CAT_PREFS => portable::page(name).and_then(|page| portable::carried(page, now, last)),
        _ => None,
    };
    carried.unwrap_or_else(|| now.to_vec())
}

impl SettingsStore for Snapshot {
    fn items(&self) -> Vec<Item> {
        let items = self.collect();
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = items
            .iter()
            .map(|i| {
                let name = (i.category.clone(), i.name.clone());
                (name, hash_of(Some(&i.bytes)))
            })
            .collect();
        items
    }

    fn removed(&self, category: &str, name: &str) -> bool {
        match category {
            CAT_MAPPINGS => self
                .mappings
                .as_ref()
                .is_some_and(|m| mapping_key(name).is_some_and(|key| !m.kept.contains(&key))),
            // A kit that cannot be read is still there.
            CAT_KITS => self
                .kits_dir
                .as_ref()
                .is_some_and(|dir| dir.is_dir() && !dir.join(name).exists()),
            // Preferences pages are never removed.
            _ => false,
        }
    }

    fn carried(&self, item: &Item, last: &[u8]) -> Vec<u8> {
        carried(&item.category, &item.name, &item.bytes, last)
    }

    fn apply(&self, changes: &[Change]) -> Result<(), String> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let arrived = changes.iter().map(|change| Arrived {
            change: change.clone(),
            held: Some(held.get(&name_of(change)).cloned().unwrap_or_default()),
        });
        self.arrived
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(arrived);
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
        let taken = |switches| {
            let items = vec![TableItem {
                key: "k".into(),
                text: "t".into(),
            }];
            let kept = Vec::new();
            let mappings = Some(Mappings { items, kept });
            Snapshot::new(switches, mappings, None, Settings::default())
        };
        let items = taken(fades_syncdata::Switches::default()).items();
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
        assert_eq!(taken(none).items(), Vec::new());
    }

    #[test]
    fn changes_wait_for_the_screen_and_are_taken_once() {
        let snap = Snapshot::default();
        let change = Change::Delete {
            category: CAT_KITS.into(),
            name: "x".into(),
        };
        snap.apply(std::slice::from_ref(&change)).expect("queued");
        let held = Some(String::new());
        assert_eq!(snap.take(), vec![Arrived { change, held }]);
        assert_eq!(snap.take(), Vec::new());
    }

    /// What this device cannot show or read now was not removed by the
    /// person.
    #[test]
    fn only_what_the_person_took_away_is_removed() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::create_dir_all(dir.path().join("unreadable")).expect("a kit");
        let kept = Mappings {
            items: Vec::new(),
            kept: vec!["driver missing".into()],
        };
        let mut snap = Snapshot {
            mappings: Some(kept),
            kits_dir: Some(dir.path().to_owned()),
            ..Snapshot::default()
        };
        assert!(snap.removed(CAT_MAPPINGS, &mapping_name("gone")));
        assert!(!snap.removed(CAT_MAPPINGS, &mapping_name("driver missing")));
        assert!(snap.removed(CAT_KITS, "gone"));
        assert!(!snap.removed(CAT_KITS, "unreadable"));
        assert!(!snap.removed(CAT_PREFS, "decks"));
        snap.mappings = None;
        snap.kits_dir = Some(dir.path().join("no folder"));
        assert!(!snap.removed(CAT_MAPPINGS, &mapping_name("gone")));
        assert!(!snap.removed(CAT_KITS, "gone"));
    }
}
