//! Settings pack: mappings, kits and portable preferences as files in the
//! `fades-settings` folder.
//!
//! The app hands over its items (a category, a name, the bytes) and applies
//! the changes this module returns; it decides what an item is (the
//! allowlist of portable preferences lives with the app). Each device writes
//! only its own files, `settings/<device>/<category>/<name in hex>.json`, so
//! files never collide. Per item the later clock wins; a deleted item is a
//! file that says so. Each category has a switch, as data: a switched-off
//! category is neither written nor applied.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::clock::{Clock, Hlc};
use crate::error::{Result, io};
use crate::shard::device_dir;

pub const CAT_MAPPINGS: &str = "mappings";
pub const CAT_KITS: &str = "kits";
pub const CAT_PREFS: &str = "prefs";
pub const CATEGORIES: [&str; 3] = [CAT_MAPPINGS, CAT_KITS, CAT_PREFS];
/// The folder inside the settings folder that holds the files.
pub const SETTINGS_DIR: &str = "settings";
pub const MAX_NAME_LEN: usize = 300;
pub const MAX_ITEM_BYTES: usize = 16 << 20;

/// Which categories travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Switches {
    pub mappings: bool,
    pub kits: bool,
    pub prefs: bool,
}

impl Default for Switches {
    fn default() -> Self {
        Self {
            mappings: true,
            kits: true,
            prefs: true,
        }
    }
}

impl Switches {
    pub fn allows(&self, category: &str) -> bool {
        match category {
            CAT_MAPPINGS => self.mappings,
            CAT_KITS => self.kits,
            CAT_PREFS => self.prefs,
            _ => false,
        }
    }
}

/// One thing the app keeps in a settings category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub category: String,
    pub name: String,
    pub bytes: Vec<u8>,
}

/// What to do to the app's copy of an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Put(Item),
    Delete { category: String, name: String },
}

/// What this device already knows of each item: the clock of the version it
/// has and the hash of its bytes. The app stores it (it is JSON) and passes
/// it back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ledger {
    hlc: String,
    items: BTreeMap<String, Known>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Known {
    clock: String,
    hash: String,
    deleted: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct File {
    v: u32,
    category: String,
    name: String,
    clock: String,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    data: String,
}

/// What an export wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SettingsExport {
    pub written: usize,
    pub deleted: usize,
}

/// What an import found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsImport {
    pub changes: Vec<Change>,
    /// Files that were left out: `(path, why)`.
    pub issues: Vec<(PathBuf, String)>,
}

fn key(category: &str, name: &str) -> String {
    format!("{category}/{name}")
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && !name.starts_with('.')
        && !name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
}

fn hex(text: &str) -> String {
    crate::shard::hex(text.as_bytes())
}

fn hash(bytes: &[u8]) -> String {
    crate::shard::hex(&Sha256::digest(bytes))
}

fn own_path(root: &Path, device: &str, category: &str, name: &str) -> PathBuf {
    root.join(SETTINGS_DIR)
        .join(device_dir(device))
        .join(category)
        .join(format!("{}.json", hex(name)))
}

/// Reads and writes the settings files of one device.
#[derive(Debug, Clone)]
pub struct SettingsPack {
    device: String,
    root: PathBuf,
    switches: Switches,
}

impl SettingsPack {
    pub fn new(device: impl Into<String>, root: impl Into<PathBuf>, switches: Switches) -> Self {
        Self {
            device: device.into(),
            root: root.into(),
            switches,
        }
    }

    /// Writes the items that changed since the ledger last saw them, and a
    /// deletion for each item the ledger knows that is no longer there.
    /// `now_ms`: the wall clock.
    pub fn export(
        &self,
        items: &[Item],
        ledger: &mut Ledger,
        now_ms: u64,
    ) -> Result<SettingsExport> {
        let mut hlc = Hlc::parse(&ledger.hlc);
        let mut out = SettingsExport::default();
        let mut present = std::collections::BTreeSet::new();
        for item in items.iter().filter(|i| {
            self.switches.allows(&i.category)
                && valid_name(&i.name)
                && i.bytes.len() <= MAX_ITEM_BYTES
        }) {
            let k = key(&item.category, &item.name);
            present.insert(k.clone());
            let h = hash(&item.bytes);
            if ledger
                .items
                .get(&k)
                .is_some_and(|n| n.hash == h && !n.deleted)
            {
                continue;
            }
            let clock = hlc.tick(now_ms, &self.device);
            let data = base64::engine::general_purpose::STANDARD.encode(&item.bytes);
            self.write(&item.category, &item.name, &clock, false, data)?;
            ledger.items.insert(
                k,
                Known {
                    clock: clock.text(),
                    hash: h,
                    deleted: false,
                },
            );
            out.written += 1;
        }
        let gone: Vec<(String, Known)> = ledger
            .items
            .iter()
            .filter(|(k, n)| !n.deleted && !present.contains(*k))
            .map(|(k, n)| (k.clone(), n.clone()))
            .collect();
        for (k, _) in gone {
            let Some((category, name)) = k.split_once('/') else {
                continue;
            };
            if !self.switches.allows(category) {
                continue;
            }
            let clock = hlc.tick(now_ms, &self.device);
            self.write(category, name, &clock, true, String::new())?;
            ledger.items.insert(
                k,
                Known {
                    clock: clock.text(),
                    hash: String::new(),
                    deleted: true,
                },
            );
            out.deleted += 1;
        }
        ledger.hlc = hlc.text();
        Ok(out)
    }

    fn write(
        &self,
        category: &str,
        name: &str,
        clock: &Clock,
        deleted: bool,
        data: String,
    ) -> Result<()> {
        let path = own_path(&self.root, &self.device, category, name);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io(dir))?;
        }
        let file = File {
            v: 1,
            category: category.to_owned(),
            name: name.to_owned(),
            clock: clock.text(),
            deleted,
            data,
        };
        let part = path.with_extension("part");
        fs::write(&part, serde_json::to_vec(&file).unwrap_or_default()).map_err(io(&part))?;
        fs::rename(&part, &path).map_err(io(&path))
    }

    /// The changes to make to the app's items, from the other devices' files:
    /// for each item the file with the latest clock, when it is later than the
    /// version the ledger has. The ledger is updated to match, so the caller
    /// applies the changes and stores the ledger.
    pub fn import(&self, ledger: &mut Ledger) -> Result<SettingsImport> {
        let mut hlc = Hlc::parse(&ledger.hlc);
        let mut best: BTreeMap<String, (Clock, File)> = BTreeMap::new();
        let mut out = SettingsImport::default();
        let own = device_dir(&self.device);
        let base = self.root.join(SETTINGS_DIR);
        for dev in fs::read_dir(&base).into_iter().flatten().flatten() {
            if dev.file_name().to_string_lossy() == own || !dev.path().is_dir() {
                continue;
            }
            for category in CATEGORIES.iter().filter(|c| self.switches.allows(c)) {
                for entry in fs::read_dir(dev.path().join(category))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let path = entry.path();
                    if path.extension().is_none_or(|e| e != "json") {
                        continue;
                    }
                    match read_file(&path, category) {
                        Ok((clock, file)) => {
                            let k = key(category, &file.name);
                            if best.get(&k).is_none_or(|(c, _)| clock > *c) {
                                best.insert(k, (clock, file));
                            }
                        }
                        Err(why) => out.issues.push((path, why)),
                    }
                }
            }
        }
        for (k, (clock, file)) in best {
            hlc.observe(&clock);
            let newer = ledger
                .items
                .get(&k)
                .is_none_or(|n| Clock::parse(&n.clock).is_none_or(|c| clock > c));
            if !newer {
                continue;
            }
            if file.deleted {
                if ledger.items.get(&k).is_some_and(|n| !n.deleted) {
                    out.changes.push(Change::Delete {
                        category: file.category.clone(),
                        name: file.name.clone(),
                    });
                }
                ledger.items.insert(
                    k,
                    Known {
                        clock: clock.text(),
                        hash: String::new(),
                        deleted: true,
                    },
                );
            } else {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(&file.data)
                    .unwrap_or_default();
                let h = hash(&bytes);
                if ledger
                    .items
                    .get(&k)
                    .is_none_or(|n| n.hash != h || n.deleted)
                {
                    out.changes.push(Change::Put(Item {
                        category: file.category.clone(),
                        name: file.name.clone(),
                        bytes,
                    }));
                }
                ledger.items.insert(
                    k,
                    Known {
                        clock: clock.text(),
                        hash: h,
                        deleted: false,
                    },
                );
            }
        }
        ledger.hlc = hlc.text();
        Ok(out)
    }
}

fn read_file(path: &Path, category: &str) -> std::result::Result<(Clock, File), String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > (2 * MAX_ITEM_BYTES) as u64 {
        return Err("too big".into());
    }
    let file: File = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if file.v > 1 {
        return Err(format!("newer format {}", file.v));
    }
    if file.category != category || !valid_name(&file.name) {
        return Err("category or name not valid".into());
    }
    let clock = Clock::parse(&file.clock).ok_or("clock not valid")?;
    if !file.deleted {
        let ok = base64::engine::general_purpose::STANDARD
            .decode(&file.data)
            .is_ok_and(|b| b.len() <= MAX_ITEM_BYTES);
        if !ok {
            return Err("data not valid".into());
        }
    }
    Ok((clock, file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(cat: &str, name: &str, bytes: &str) -> Item {
        Item {
            category: cat.into(),
            name: name.into(),
            bytes: bytes.as_bytes().to_vec(),
        }
    }

    fn copy_dir(from: &Path, to: &Path) {
        for e in fs::read_dir(from).expect("dir").flatten() {
            let dst = to.join(e.file_name());
            if e.path().is_dir() {
                fs::create_dir_all(&dst).expect("mkdir");
                copy_dir(&e.path(), &dst);
            } else {
                fs::copy(e.path(), dst).expect("copy");
            }
        }
    }

    #[test]
    fn items_travel_and_the_later_edit_wins() {
        let (ra, rb) = (
            tempfile::tempdir().expect("a"),
            tempfile::tempdir().expect("b"),
        );
        let a = SettingsPack::new("DEV-A", ra.path(), Switches::default());
        let b = SettingsPack::new("DEV-B", rb.path(), Switches::default());
        let (mut la, mut lb) = (Ledger::default(), Ledger::default());
        a.export(
            &[
                item(CAT_MAPPINGS, "S4", "v1"),
                item(CAT_PREFS, "decks", "{}"),
            ],
            &mut la,
            1000,
        )
        .expect("export");
        copy_dir(ra.path(), rb.path());
        let got = b.import(&mut lb).expect("import");
        assert_eq!(got.changes.len(), 2);
        // Importing again changes nothing; exporting what was received writes nothing.
        assert_eq!(b.import(&mut lb).expect("again").changes.len(), 0);
        assert_eq!(
            b.export(
                &[
                    item(CAT_MAPPINGS, "S4", "v1"),
                    item(CAT_PREFS, "decks", "{}")
                ],
                &mut lb,
                2000
            )
            .expect("e")
            .written,
            0
        );
        // Both edit; B is later.
        a.export(
            &[
                item(CAT_MAPPINGS, "S4", "from A"),
                item(CAT_PREFS, "decks", "{}"),
            ],
            &mut la,
            3000,
        )
        .expect("e");
        b.export(
            &[
                item(CAT_MAPPINGS, "S4", "from B"),
                item(CAT_PREFS, "decks", "{}"),
            ],
            &mut lb,
            4000,
        )
        .expect("e");
        copy_dir(ra.path(), rb.path());
        copy_dir(rb.path(), ra.path());
        let at_a = a.import(&mut la).expect("import");
        assert_eq!(
            at_a.changes,
            vec![Change::Put(item(CAT_MAPPINGS, "S4", "from B"))]
        );
        assert_eq!(b.import(&mut lb).expect("import").changes.len(), 0);
    }

    #[test]
    fn deletions_travel_and_switches_hold_a_category_back() {
        let (ra, rb) = (
            tempfile::tempdir().expect("a"),
            tempfile::tempdir().expect("b"),
        );
        let a = SettingsPack::new("DEV-A", ra.path(), Switches::default());
        let off = Switches {
            kits: false,
            ..Switches::default()
        };
        let b = SettingsPack::new("DEV-B", rb.path(), off);
        let (mut la, mut lb) = (Ledger::default(), Ledger::default());
        a.export(
            &[item(CAT_KITS, "Drums", "k"), item(CAT_MAPPINGS, "X", "m")],
            &mut la,
            1000,
        )
        .expect("e");
        copy_dir(ra.path(), rb.path());
        let got = b.import(&mut lb).expect("import");
        assert_eq!(
            got.changes,
            vec![Change::Put(item(CAT_MAPPINGS, "X", "m"))],
            "kits are switched off on B"
        );
        a.export(&[item(CAT_KITS, "Drums", "k")], &mut la, 2000)
            .expect("delete X");
        copy_dir(ra.path(), rb.path());
        let got = b.import(&mut lb).expect("import");
        assert_eq!(
            got.changes,
            vec![Change::Delete {
                category: CAT_MAPPINGS.into(),
                name: "X".into()
            }]
        );
    }

    #[test]
    fn bad_files_are_reported_and_ignored() {
        let (ra, rb) = (
            tempfile::tempdir().expect("a"),
            tempfile::tempdir().expect("b"),
        );
        let a = SettingsPack::new("DEV-A", ra.path(), Switches::default());
        let b = SettingsPack::new("DEV-B", rb.path(), Switches::default());
        let mut la = Ledger::default();
        a.export(&[item(CAT_MAPPINGS, "ok", "m")], &mut la, 1000)
            .expect("e");
        copy_dir(ra.path(), rb.path());
        let dir = rb
            .path()
            .join(SETTINGS_DIR)
            .join("DEV-A")
            .join(CAT_MAPPINGS);
        fs::write(dir.join("bad.json"), "{ nope").expect("write");
        fs::write(dir.join("evil.json"), r#"{"v":1,"category":"mappings","name":"../../x","clock":"0000000000000009-00000000-DEV-A","data":""}"#).expect("write");
        let got = b.import(&mut Ledger::default()).expect("import");
        assert_eq!(got.changes.len(), 1);
        assert_eq!(got.issues.len(), 2);
    }
}
