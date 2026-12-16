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
//!
//! Taking in a change is never an edit of one's own. A device may keep a
//! version differently from how it came (an older app reads less of it), or
//! not at all (no such controller): the ledger holds both the version and
//! what this device made of it, and only a difference from the latter is the
//! person's edit ([`Ledger`]).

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
/// What a later version of the app may read and this one could not.
const BUILD: &str = env!("CARGO_PKG_VERSION");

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
    pub const NONE: Self = Self {
        mappings: false,
        kits: false,
        prefs: false,
    };

    /// The kinds on in either.
    #[must_use]
    pub const fn or(self, other: Self) -> Self {
        Self {
            mappings: self.mappings || other.mappings,
            kits: self.kits || other.kits,
            prefs: self.prefs || other.prefs,
        }
    }

    /// The kinds on in both.
    #[must_use]
    pub const fn and(self, other: Self) -> Self {
        Self {
            mappings: self.mappings && other.mappings,
            kits: self.kits && other.kits,
            prefs: self.prefs && other.prefs,
        }
    }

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
/// has, the hash of its bytes, and what the app held when the two last
/// agreed. An item is edited when the app holds something else than that, and
/// removed when the app held it and the person took it away. The app stores
/// the ledger (it is JSON) and passes it back.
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
    /// The hash of what the app holds for this version: empty when it holds
    /// nothing, `None` in the ledger of an earlier version.
    own: Option<String>,
    /// The app was handed this version and has not said what became of it:
    /// what it holds is no edit, and it is handed the version again.
    waiting: bool,
    /// The version of the app that could not read or use all of it.
    partly: Option<String>,
    /// A deletion the person made (see [`File::meant`]).
    meant: bool,
}

/// What the app holds, against the ledger.
enum Own {
    /// Nothing the person did: what the version became here.
    Settled,
    /// Exactly the version.
    AsPublished,
    Edited,
}

impl Known {
    fn deleted(clock: &Clock, own: String) -> Self {
        Self {
            clock: clock.text(),
            deleted: true,
            meant: true,
            own: Some(own),
            ..Self::default()
        }
    }

    fn compare(&self, own: &str) -> Own {
        if !self.deleted && self.hash == own {
            Own::AsPublished
        } else if self.waiting || self.own.as_deref() == Some(own) {
            Own::Settled
        } else {
            Own::Edited
        }
    }

    fn held(&self) -> String {
        self.own.clone().unwrap_or_else(|| self.hash.clone())
    }

    /// Whether the version of `clock` is taken in over this one.
    fn gives_way_to(&self, clock: &Clock) -> bool {
        Clock::parse(&self.clock).is_none_or(|c| *clock > c || (self.waiting && *clock == c))
    }
}

impl Ledger {
    /// Deletions of an earlier version are not known to be the person's: a
    /// device wrote them for what it had no use for, too.
    fn forget_unmeant_deletions(&mut self) {
        self.items.retain(|_, n| !n.deleted || n.meant);
    }
}

/// What the app made of a change it was handed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    category: String,
    name: String,
    version: String,
    own: String,
    partly: bool,
}

impl Seen {
    /// `own`: the hash of what the app holds now ([`hash_of`]); `partly`: it
    /// could not read or use all of the change.
    pub fn new(change: &Change, own: String, partly: bool) -> Self {
        let (category, name, version) = match change {
            Change::Put(i) => (&i.category, &i.name, hash(&i.bytes)),
            Change::Delete { category, name } => (category, name, String::new()),
        };
        Self {
            category: category.clone(),
            name: name.clone(),
            version,
            own,
            partly,
        }
    }
}

/// The hash of what the app holds for an item; empty for nothing.
pub fn hash_of(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(String::new, hash)
}

/// The app's mappings, kits and portable preferences.
pub trait SettingsStore: Send + Sync {
    /// Every item that may travel (the app applies its allowlist here).
    fn items(&self) -> Vec<Item>;
    /// Whether an item that is no longer among `items` was removed by the
    /// person: not so for what this device cannot read or export now.
    fn removed(&self, _category: &str, _name: &str) -> bool {
        true
    }
    /// An edited item as it travels: with what this device could not read of
    /// `last`, the version it was made from, unchanged.
    fn carried(&self, item: &Item, _last: &[u8]) -> Vec<u8> {
        item.bytes.clone()
    }
    /// Takes what other devices changed; the app says what became of each
    /// with [`add_seen`].
    fn apply(&self, changes: &[Change]) -> std::result::Result<(), String>;
}

#[derive(Debug, Serialize, Deserialize)]
struct File {
    v: u32,
    category: String,
    name: String,
    clock: String,
    #[serde(default)]
    deleted: bool,
    /// The person removed it. Earlier versions do not say so, and also wrote
    /// a deletion for what a device merely had no use for: a deletion
    /// without this is as if it was not there.
    #[serde(default)]
    meant: bool,
    #[serde(default)]
    data: String,
}

impl File {
    fn bytes(&self) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .decode(&self.data)
            .unwrap_or_default()
    }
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
    /// The kinds this device writes.
    switches: Switches,
    /// The kinds taken from each device directory (one not named: none);
    /// `None`: `switches` from every one.
    from: Option<BTreeMap<String, Switches>>,
}

impl SettingsPack {
    pub fn new(device: impl Into<String>, root: impl Into<PathBuf>, switches: Switches) -> Self {
        Self {
            device: device.into(),
            root: root.into(),
            switches,
            from: None,
        }
    }

    /// Takes from each device directory only the kinds `from` gives it. The
    /// files of a kind that is not taken are passed over, as if they were
    /// not there: no deletion, and nothing to write back.
    #[must_use]
    pub fn with_sources(mut self, from: BTreeMap<String, Switches>) -> Self {
        self.from = Some(from);
        self
    }

    fn takes_from(&self, dir: &str, category: &str) -> bool {
        match &self.from {
            None => self.switches.allows(category),
            Some(from) => from.get(dir).is_some_and(|s| s.allows(category)),
        }
    }

    /// Whether the kind is written here or taken from anyone.
    fn handles(&self, category: &str) -> bool {
        let taken = |from: &BTreeMap<String, Switches>| from.values().any(|s| s.allows(category));
        self.switches.allows(category) || self.from.as_ref().is_some_and(taken)
    }

    /// Writes the items the person changed since the ledger last saw them, and
    /// a deletion for each item they removed (see [`Ledger`] for what counts
    /// as a change). `now_ms`: the wall clock.
    pub fn export(
        &self,
        store: &dyn SettingsStore,
        ledger: &mut Ledger,
        now_ms: u64,
    ) -> Result<SettingsExport> {
        ledger.forget_unmeant_deletions();
        let mut hlc = Hlc::parse(&ledger.hlc);
        let mut out = SettingsExport::default();
        let mut present = std::collections::BTreeSet::new();
        for item in store.items().iter().filter(|i| {
            self.switches.allows(&i.category)
                && valid_name(&i.name)
                && i.bytes.len() <= MAX_ITEM_BYTES
        }) {
            let k = key(&item.category, &item.name);
            present.insert(k.clone());
            let own = hash(&item.bytes);
            let known = ledger.items.get(&k);
            match known.map_or(Own::Edited, |n| n.compare(&own)) {
                Own::Settled => continue,
                Own::AsPublished => {
                    if let Some(n) = ledger.items.get_mut(&k) {
                        n.own = Some(own);
                        n.waiting = false;
                    }
                    continue;
                }
                Own::Edited => {}
            }
            // What this version could not read of the last version goes on.
            let bytes = known
                .filter(|n| !n.deleted)
                .and_then(|n| self.version(&item.category, &item.name, &n.clock))
                .map_or_else(|| item.bytes.clone(), |last| store.carried(item, &last));
            let partly = known.and_then(|n| n.partly.clone());
            let clock = hlc.tick(now_ms, &self.device);
            let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
            self.write(&item.category, &item.name, &clock, false, data)?;
            ledger.items.insert(
                k,
                Known {
                    clock: clock.text(),
                    hash: hash(&bytes),
                    own: Some(own),
                    partly,
                    ..Known::default()
                },
            );
            out.written += 1;
        }
        let absent: Vec<String> = ledger
            .items
            .iter()
            .filter(|(k, n)| !n.deleted && !n.waiting && !present.contains(*k))
            .map(|(k, _)| k.clone())
            .collect();
        for k in absent {
            let Some((category, name)) = k.split_once('/') else {
                continue;
            };
            if !self.switches.allows(category) {
                continue;
            }
            let Some(known) = ledger.items.get_mut(&k) else {
                continue;
            };
            // A ledger of an earlier version does not say whether the item
            // was ever in use here: then it was not removed here.
            let held = !known.own.get_or_insert_default().is_empty();
            if !held || !store.removed(category, name) {
                continue;
            }
            let clock = hlc.tick(now_ms, &self.device);
            self.write(category, name, &clock, true, String::new())?;
            ledger
                .items
                .insert(k, Known::deleted(&clock, String::new()));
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
            meant: deleted,
            data,
        };
        let part = path.with_extension("part");
        fs::write(&part, serde_json::to_vec(&file).unwrap_or_default()).map_err(io(&part))?;
        fs::rename(&part, &path).map_err(io(&path))
    }

    /// The changes to make to the app's items, from the other devices' files:
    /// for each item the file with the latest clock, when it is later than the
    /// version the ledger has, or when the app never said what became of that
    /// version. The ledger is updated to match; the caller stores it, applies
    /// the changes and says what became of each ([`Seen`]).
    pub fn import(&self, ledger: &mut Ledger) -> Result<SettingsImport> {
        ledger.forget_unmeant_deletions();
        let mut hlc = Hlc::parse(&ledger.hlc);
        let mut best: BTreeMap<String, (Clock, File)> = BTreeMap::new();
        let mut out = SettingsImport::default();
        let own = device_dir(&self.device);
        for dev in self.device_dirs() {
            let name = dev.file_name().unwrap_or_default().to_string_lossy();
            if name == own {
                continue;
            }
            for category in CATEGORIES.iter().filter(|c| self.takes_from(&name, c)) {
                for entry in fs::read_dir(dev.join(category))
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
                            hlc.observe(&clock);
                            if file.deleted && !file.meant {
                                continue;
                            }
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
            let known = ledger.items.get(&k);
            if known.is_some_and(|n| !n.gives_way_to(&clock)) {
                continue;
            }
            let (next, change) = taken_in(known, &clock, file);
            ledger.items.insert(k, next);
            out.changes.extend(change);
        }
        self.retry_partly_read(ledger, &mut out);
        ledger.hlc = hlc.text();
        Ok(out)
    }

    /// What an earlier version of the app could not read or use is handed to
    /// this one again, once.
    fn retry_partly_read(&self, ledger: &mut Ledger, out: &mut SettingsImport) {
        for (k, known) in &mut ledger.items {
            let Some((category, name)) = k.split_once('/') else {
                continue;
            };
            if known.deleted
                || known.waiting
                || known.partly.as_deref().is_none_or(|b| b == BUILD)
                || !self.handles(category)
            {
                continue;
            }
            if let Some(bytes) = self.version(category, name, &known.clock) {
                known.waiting = true;
                out.changes.push(Change::Put(Item {
                    category: category.to_owned(),
                    name: name.to_owned(),
                    bytes,
                }));
            }
        }
    }

    /// The names of the device directories here.
    pub(crate) fn dir_names(&self) -> Vec<String> {
        let name = |p: &PathBuf| Some(p.file_name()?.to_string_lossy().into_owned());
        self.device_dirs().iter().filter_map(name).collect()
    }

    fn device_dirs(&self) -> Vec<PathBuf> {
        fs::read_dir(self.root.join(SETTINGS_DIR))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect()
    }

    /// The bytes of one version of an item, from the device that wrote it.
    fn version(&self, category: &str, name: &str, clock: &str) -> Option<Vec<u8>> {
        let clock = Clock::parse(clock)?;
        let file = format!("{}.json", hex(name));
        self.device_dirs().iter().find_map(|dir| {
            let (c, f) = read_file(&dir.join(category).join(&file), category).ok()?;
            (c == clock && !f.deleted).then(|| f.bytes())
        })
    }
}

/// What the ledger says once `file` is taken in, and the change the app is
/// handed for it: none when the app holds it already.
fn taken_in(known: Option<&Known>, clock: &Clock, file: File) -> (Known, Option<Change>) {
    let own = known.map_or_else(String::new, Known::held);
    // Not known while the app has not said what became of the last change.
    let unsaid = known.is_some_and(|n| n.waiting);
    if file.deleted {
        let held = unsaid || !own.is_empty();
        let next = Known {
            waiting: held,
            ..Known::deleted(clock, own)
        };
        let change = held.then_some(Change::Delete {
            category: file.category,
            name: file.name,
        });
        return (next, change);
    }
    let bytes = file.bytes();
    let version = hash(&bytes);
    // The same content under a later clock: what was made of it stays.
    if let Some(n) = known.filter(|n| !n.deleted && !n.waiting && n.hash == version) {
        let next = Known {
            clock: clock.text(),
            ..n.clone()
        };
        return (next, None);
    }
    let waiting = unsaid || own != version;
    let next = Known {
        clock: clock.text(),
        hash: version,
        own: Some(own),
        waiting,
        ..Known::default()
    };
    let change = waiting.then_some(Change::Put(Item {
        category: file.category,
        name: file.name,
        bytes,
    }));
    (next, change)
}

/// Keeps what the app made of changes until the next round reads it
/// ([`take_seen`]); `root` is the settings folder, and the file lies beside
/// it, so it is never shared.
pub fn add_seen(root: &Path, seen: &[Seen]) -> Result<()> {
    let path = seen_path(root);
    let mut all = read_seen(&path);
    all.extend_from_slice(seen);
    let part = path.with_extension("part");
    fs::write(&part, serde_json::to_vec(&all).unwrap_or_default()).map_err(io(&part))?;
    fs::rename(&part, &path).map_err(io(&path))
}

/// Puts what the app said since the last round in the ledger. The caller
/// stores the ledger, then calls [`clear_seen`].
pub fn take_seen(root: &Path, ledger: &mut Ledger) {
    for s in read_seen(&seen_path(root)) {
        if let Some(n) = ledger
            .items
            .get_mut(&key(&s.category, &s.name))
            .filter(|n| n.waiting && n.hash == s.version)
        {
            n.own = Some(s.own);
            n.waiting = false;
            n.partly = s.partly.then(|| BUILD.to_owned());
        }
    }
}

pub fn clear_seen(root: &Path) {
    let path = seen_path(root);
    if let Err(e) = fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("fades sync: {}: {e}", path.display());
    }
}

fn seen_path(root: &Path) -> PathBuf {
    root.with_extension("seen.json")
}

fn read_seen(path: &Path) -> Vec<Seen> {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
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
mod tests;
