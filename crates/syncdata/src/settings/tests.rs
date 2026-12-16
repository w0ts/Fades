use std::sync::Mutex;

use super::*;

fn item(cat: &str, name: &str, bytes: &str) -> Item {
    Item {
        category: cat.into(),
        name: name.into(),
        bytes: bytes.as_bytes().to_vec(),
    }
}

/// What the app makes of an item that arrives.
type Reads = fn(&Item) -> Option<Vec<u8>>;

/// The app's side: what it holds, and what it keeps of a change (`reads`
/// gives nothing for what it has no use for).
struct Held {
    items: Mutex<Vec<Item>>,
    reads: Reads,
}

impl Held {
    fn of(items: &[Item]) -> Self {
        Self::reading(items, |i| Some(i.bytes.clone()))
    }

    fn reading(items: &[Item], reads: Reads) -> Self {
        Self {
            items: Mutex::new(items.to_vec()),
            reads,
        }
    }

    fn bytes(&self, change: &Change) -> Option<Vec<u8>> {
        let (category, name) = match change {
            Change::Put(i) => (&i.category, &i.name),
            Change::Delete { category, name } => (category, name),
        };
        let items = self.items.lock().expect("items");
        let found = items
            .iter()
            .find(|i| i.category == *category && i.name == *name);
        found.map(|i| i.bytes.clone())
    }

    fn set(&self, items: &[Item]) {
        *self.items.lock().expect("items") = items.to_vec();
    }
}

impl SettingsStore for Held {
    fn items(&self) -> Vec<Item> {
        self.items.lock().expect("items").clone()
    }

    fn apply(&self, changes: &[Change]) -> std::result::Result<(), String> {
        let mut items = self.items.lock().expect("items");
        for change in changes {
            match change {
                Change::Put(i) => {
                    let Some(bytes) = (self.reads)(i) else {
                        continue;
                    };
                    items.retain(|x| (&x.category, &x.name) != (&i.category, &i.name));
                    items.push(Item { bytes, ..i.clone() });
                }
                Change::Delete { category, name } => {
                    items.retain(|x| (&x.category, &x.name) != (category, name));
                }
            }
        }
        Ok(())
    }
}

struct Device {
    pack: SettingsPack,
    dir: tempfile::TempDir,
    ledger: Ledger,
    held: Held,
}

impl Device {
    fn new(id: &str, held: Held) -> Self {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path().join("settings-folder");
        Self {
            pack: SettingsPack::new(id, root, Switches::default()),
            dir,
            ledger: Ledger::default(),
            held,
        }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("settings-folder")
    }

    fn export(&mut self, now: u64) -> usize {
        take_seen(&self.root(), &mut self.ledger);
        let done = self.pack.export(&self.held, &mut self.ledger, now);
        clear_seen(&self.root());
        let done = done.expect("export");
        done.written + done.deleted
    }

    /// Takes the other's files in, and says so unless the app stopped first.
    fn import(&mut self, from: &Self, stops: bool) -> Vec<Change> {
        fs::create_dir_all(self.root()).expect("root");
        copy_dir(&from.root(), &self.root());
        let got = self.pack.import(&mut self.ledger).expect("import").changes;
        if !stops {
            self.held.apply(&got).expect("apply");
            let seen: Vec<Seen> = got
                .iter()
                .map(|c| Seen::new(c, hash_of(self.held.bytes(c).as_deref()), false))
                .collect();
            add_seen(&self.root(), &seen).expect("said");
        }
        got
    }
}

fn put(item: &Item) -> Change {
    Change::Put(item.clone())
}

/// What an app does with a change (keeps it as it came, keeps it its own
/// way, has no use for it) is no edit and no deletion, and the other device
/// keeps what it has.
#[test]
fn whatever_becomes_of_a_change_it_is_not_sent_back() {
    let reads: [Reads; 3] = [
        |i| Some(i.bytes.clone()),
        |i| Some(i.bytes.to_ascii_lowercase()),
        |_| None,
    ];
    for reads in reads {
        let v1 = item(CAT_MAPPINGS, "S4", "ROWS");
        let mut a = Device::new("DEV-A", Held::of(std::slice::from_ref(&v1)));
        let mut b = Device::new("DEV-B", Held::reading(&[], reads));
        assert_eq!(a.export(1000), 1);
        assert_eq!(b.import(&a, false), [put(&v1)]);
        for round in 1..4 {
            assert_eq!(b.export(1000 * round), 0);
            assert_eq!(a.import(&b, false), []);
            assert_eq!(a.export(1000 * round + 1), 0);
            assert_eq!(b.import(&a, false), []);
        }
        // An edit and a deletion by the person still go through.
        let v2 = item(CAT_MAPPINGS, "S4", "MORE ROWS");
        a.held.set(std::slice::from_ref(&v2));
        assert_eq!(a.export(9000), 1);
        assert_eq!(b.import(&a, false), [put(&v2)]);
        assert_eq!(b.export(9100), 0);
        a.held.set(&[]);
        assert_eq!(a.export(10_000), 1);
        b.import(&a, false);
        assert_eq!(b.export(10_100), 0);
        assert_eq!(b.held.items(), []);
    }
}

/// The app stopped before it took a change in: what it still holds is the
/// old version, not an edit; the change is handed over again.
#[test]
fn a_change_the_app_never_took_in_is_handed_over_again() {
    let (v1, v2) = (item(CAT_PREFS, "decks", "1"), item(CAT_PREFS, "decks", "2"));
    let mut a = Device::new("DEV-A", Held::of(std::slice::from_ref(&v1)));
    let mut b = Device::new("DEV-B", Held::of(std::slice::from_ref(&v1)));
    a.export(1000);
    b.export(1000);
    b.import(&a, false);
    a.held.set(std::slice::from_ref(&v2));
    a.export(2000);
    assert_eq!(b.import(&a, true), [put(&v2)]);
    assert_eq!(b.export(3000), 0, "the old version is no edit");
    assert_eq!(b.import(&a, false), [put(&v2)], "again");
    assert_eq!(b.export(4000), 0);
    assert_eq!(b.import(&a, false), []);
}

/// A device of an earlier version wrote deletions for mappings it had no
/// use for: they take nothing away, and where they did, the mapping comes
/// back from the device that has it.
#[test]
fn deletions_of_an_earlier_version_take_nothing_away() {
    let x = item(CAT_MAPPINGS, "X", "rows");
    let mut a = Device::new("DEV-A", Held::of(std::slice::from_ref(&x)));
    let mut b = Device::new("DEV-B", Held::of(&[]));
    a.export(1000);
    b.import(&a, false);
    // As the earlier version left it: the file, and its own ledger.
    let clock = Clock::parse("0000000000005000-00000000-DEV-B").expect("clock");
    let file = r#"{"v":1,"category":"mappings","name":"X","clock":"0000000000005000-00000000-DEV-B","deleted":true,"data":""}"#;
    let path = own_path(&b.root(), "DEV-B", CAT_MAPPINGS, "X");
    fs::create_dir_all(path.parent().expect("dir")).expect("dir");
    fs::write(&path, file).expect("file");
    b.ledger = serde_json::from_value(serde_json::json!({
        "hlc": "", "items": {"mappings/X": {"clock": clock.text(), "hash": "", "deleted": true}}
    }))
    .expect("ledger");
    assert_eq!(a.import(&b, false), [], "still there");
    assert_eq!(a.export(6000), 0);
    b.held.set(&[]);
    assert_eq!(b.export(6000), 0);
    assert_eq!(b.import(&a, false), [put(&x)], "back");
}

/// A ledger of an earlier version: items that are there as it says are no
/// edits, and one that is not there was not removed by the person.
#[test]
fn an_earlier_ledger_makes_no_edits_and_no_deletions() {
    let x = item(CAT_MAPPINGS, "X", "rows");
    let mut a = Device::new("DEV-A", Held::of(std::slice::from_ref(&x)));
    let known = |bytes: &[u8]| {
        serde_json::json!({"clock": "0000000000001000-00000000-DEV-B",
            "hash": hash(bytes), "deleted": false})
    };
    a.ledger = serde_json::from_value(serde_json::json!({
        "hlc": "", "items": {"mappings/X": known(b"rows"), "mappings/Y": known(b"other")}
    }))
    .expect("ledger");
    assert_eq!(a.export(2000), 0);
    assert_eq!(a.export(3000), 0);
    a.held.set(&[]);
    assert_eq!(a.export(4000), 1, "X was here: the person removed it");
}

/// What this version could not read is handed to a later one, once.
#[test]
fn a_later_version_is_handed_what_the_earlier_could_not_read() {
    let x = item(CAT_MAPPINGS, "X", "rows");
    let mut a = Device::new("DEV-A", Held::of(std::slice::from_ref(&x)));
    let mut b = Device::new("DEV-B", Held::of(&[]));
    a.export(1000);
    b.import(&a, true);
    let seen = Seen::new(&put(&x), String::new(), true);
    add_seen(&b.root(), &[seen]).expect("said");
    assert_eq!(b.export(2000), 0);
    assert_eq!(b.import(&a, false), [], "not again in this version");
    for known in b.ledger.items.values_mut() {
        known.partly = Some("0.0.0".into());
    }
    assert_eq!(b.import(&a, false), [put(&x)]);
    assert_eq!(b.export(3000), 0);
    assert_eq!(b.import(&a, false), []);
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
        &Held::of(&[
            item(CAT_MAPPINGS, "S4", "v1"),
            item(CAT_PREFS, "decks", "{}"),
        ]),
        &mut la,
        1000,
    )
    .expect("export");
    copy_dir(ra.path(), rb.path());
    let got = b.import(&mut lb).expect("import");
    assert_eq!(got.changes.len(), 2);
    let seen: Vec<Seen> = got
        .changes
        .iter()
        .map(|c| match c {
            Change::Put(i) => Seen::new(c, hash_of(Some(&i.bytes)), false),
            Change::Delete { .. } => Seen::new(c, String::new(), false),
        })
        .collect();
    let said = tempfile::tempdir().expect("said");
    let said = said.path().join("settings");
    add_seen(&said, &seen).expect("said");
    take_seen(&said, &mut lb);
    // Importing again changes nothing; exporting what was received writes nothing.
    assert_eq!(b.import(&mut lb).expect("again").changes.len(), 0);
    assert_eq!(
        b.export(
            &Held::of(&[
                item(CAT_MAPPINGS, "S4", "v1"),
                item(CAT_PREFS, "decks", "{}")
            ]),
            &mut lb,
            2000
        )
        .expect("e")
        .written,
        0
    );
    // Both edit; B is later.
    a.export(
        &Held::of(&[
            item(CAT_MAPPINGS, "S4", "from A"),
            item(CAT_PREFS, "decks", "{}"),
        ]),
        &mut la,
        3000,
    )
    .expect("e");
    b.export(
        &Held::of(&[
            item(CAT_MAPPINGS, "S4", "from B"),
            item(CAT_PREFS, "decks", "{}"),
        ]),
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
        &Held::of(&[item(CAT_KITS, "Drums", "k"), item(CAT_MAPPINGS, "X", "m")]),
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
    a.export(&Held::of(&[item(CAT_KITS, "Drums", "k")]), &mut la, 2000)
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
    a.export(&Held::of(&[item(CAT_MAPPINGS, "ok", "m")]), &mut la, 1000)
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

/// A kind is given per device: the device that receives passes over the
/// kinds not given to it, so they are no deletion and nothing is written
/// back, round after round. What it keeps of its own is never touched.
#[test]
fn a_kind_not_given_is_passed_over_and_rounds_settle() {
    let a_items = [item(CAT_PREFS, "Mixer", "p"), item(CAT_MAPPINGS, "X", "m")];
    let mut a = Device::new("DEV-A", Held::of(&a_items));
    let mut b = Device::new("DEV-B", Held::of(&[item(CAT_MAPPINGS, "Y", "own")]));
    let prefs = Switches {
        prefs: true,
        ..Switches::NONE
    };
    // A gives B its preferences only, and writes what it gives anyone; B
    // gives A nothing.
    a.pack = SettingsPack::new("DEV-A", a.root(), Switches::default())
        .with_sources([(crate::shard::device_dir("DEV-B"), Switches::NONE)].into());
    b.pack = SettingsPack::new("DEV-B", b.root(), Switches::NONE)
        .with_sources([(crate::shard::device_dir("DEV-A"), prefs)].into());
    let mut said = Vec::new();
    for round in 0..4 {
        let now = 1000 * (round + 1);
        said.push((a.export(now), b.export(now)));
        let got_b = b.import(&a, false);
        let got_a = a.import(&b, false);
        said.push((got_a.len(), got_b.len()));
    }
    assert_eq!(said[0], (2, 0), "A writes both kinds, B nothing");
    assert_eq!(said[1], (0, 1), "B takes the preferences only");
    assert!(
        said[2..].iter().all(|s| *s == (0, 0)),
        "then silence: {said:?}"
    );
    let b_held = b.held.items();
    assert!(b_held.contains(&item(CAT_PREFS, "Mixer", "p")));
    assert!(
        b_held.contains(&item(CAT_MAPPINGS, "Y", "own")),
        "its own stays"
    );
    assert!(!b_held.contains(&item(CAT_MAPPINGS, "X", "m")));
    assert_eq!(a.held.items(), a_items.to_vec(), "nothing of A is touched");
}
