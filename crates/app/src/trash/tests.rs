use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fades_library::Library;
use tempfile::TempDir;

use super::keep::{self, Kept};
use super::record::{self, Record};
use super::*;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// Some day in 2027.
const NOW: u64 = 1_810_000_000_000;

/// A music folder and Fades' own trash, both in a folder of the test.
struct Place {
    dir: TempDir,
    own: Own,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let own = Own::new(dir.path().join("data/.trash"));
        Self { dir, own }
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join("music").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn put_at(&self, file: &Path, now_ms: u64) {
        let put = Put {
            file: file.to_owned(),
            ..Put::default()
        };
        self.own.put(&put, now_ms).unwrap();
        assert!(!file.exists(), "it left its place");
    }

    fn put(&self, name: &str) -> PathBuf {
        let file = self.file(name, name.as_bytes());
        self.put_at(&file, NOW);
        file
    }

    /// Every folder in the trash, as Empty Trash names them, and those it
    /// does not list.
    fn empty(&self) -> Emptied {
        let entries = fs::read_dir(self.dir.path().join("data/.trash")).unwrap();
        let ids: Vec<String> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        self.own.delete(&ids)
    }

    fn only(&self) -> Item {
        let items = self.own.list().items;
        assert_eq!(items.len(), 1, "{items:?}");
        items[0].clone()
    }

    fn item_dir(&self, item: &Item) -> PathBuf {
        self.dir.path().join("data/.trash").join(&item.id)
    }
}

#[test]
fn a_deleted_file_is_listed_and_goes_back_to_its_place() {
    let p = Place::new();
    let file = p.put("House/Bob - A.mp3");
    let item = p.only();
    assert_eq!(item.name, "Bob - A.mp3");
    assert_eq!(item.deleted_ms, Some(NOW));
    assert_eq!(item.bytes, "House/Bob - A.mp3".len() as u64);
    fs::remove_dir(file.parent().unwrap()).unwrap();

    let back = p.own.put_back(&item.id).unwrap();
    assert_eq!((back.path.as_path(), back.kept), (file.as_path(), None));
    assert_eq!(fs::read(&file).unwrap(), b"House/Bob - A.mp3");
    assert_eq!(p.own.list().items, []);
    p.own.forget(&item.id);
    assert!(!p.item_dir(&item).exists(), "nothing left behind");
}

#[test]
fn a_file_in_its_old_place_is_never_replaced() {
    let p = Place::new();
    let file = p.put("a.mp3");
    p.file("a.mp3", b"another one");
    let back = p.own.put_back(&p.only().id).unwrap();
    assert_eq!(back.path, file.with_file_name("a (2).mp3"));
    assert_eq!(fs::read(&file).unwrap(), b"another one");
    assert_eq!(fs::read(&back.path).unwrap(), b"a.mp3");
}

#[test]
fn a_recordings_track_list_goes_and_comes_back_with_it() {
    let p = Place::new();
    let list = p.file("Take.ftracks", b"{}");
    let file = p.put("Take.wav");
    assert!(!list.exists());
    assert_eq!(p.only().bytes, 8 + 2);
    // Another take by that name has come meanwhile.
    p.file("Take.wav", b"new");
    let back = p.own.put_back(&p.only().id).unwrap();
    assert_eq!(back.path, file.with_file_name("Take (2).wav"));
    assert!(file.with_file_name("Take (2).ftracks").is_file());
    assert!(!list.exists(), "not given to the other take");
}

#[test]
fn two_files_of_one_name_are_two_items() {
    let p = Place::new();
    p.put("a/x.mp3");
    p.put("b/x.mp3");
    assert_eq!(p.own.list().items.len(), 2);
}

#[test]
fn the_track_it_was_is_kept_beside_it() {
    let p = Place::new();
    let file = p.file("Bob - A.mp3", b"x");
    let mut lib = Library::open_in_memory().unwrap();
    let id = lib.add_file(&file).unwrap();
    let kept = lib.keep_track(id).unwrap();
    let put = Put {
        file: file.clone(),
        reason: Reason::Sharing {
            device: "iPad".into(),
        },
        kept: kept.clone(),
        what: What::File,
    };
    Trash::Own(p.own.clone()).put(&put).unwrap();
    let item = p.only();
    assert_eq!(item.name, "Bob - A", "the track's name, not the file's");
    assert_eq!(item.reason, put.reason);
    assert!(item.deleted_ms.is_some_and(|ms| ms > 0));
    assert_eq!(p.own.put_back(&item.id).unwrap().kept, kept);
}

#[test]
fn a_file_the_trash_cannot_take_stays_where_it_is() {
    let p = Place::new();
    let file = p.file("a.mp3", b"x");
    // Where the trash would be there is a file: no folder can be made.
    fs::write(p.dir.path().join("data"), b"in the way").unwrap();
    let put = Put {
        file: file.clone(),
        ..Put::default()
    };
    assert!(p.own.put(&put, NOW).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"x");
    let gone = Put {
        file: p.dir.path().join("music/none.mp3"),
        ..Put::default()
    };
    let p = Place::new();
    assert!(p.own.put(&gone, NOW).is_err());
    assert_eq!(p.own.list(), Listing::default(), "nothing half made");
    let root = p.dir.path().join("data/.trash");
    assert!(!root.exists() || fs::read_dir(root).unwrap().next().is_none());
}

#[test]
fn only_what_is_due_is_purged() {
    let p = Place::new();
    for (name, days) in [("old.mp3", 31), ("new.mp3", 29)] {
        let file = p.file(name, b"1234");
        p.put_at(&file, NOW - days * DAY_MS);
    }
    assert_eq!(p.own.purge(KeepFor::Never, NOW), Emptied::default());
    assert_eq!(p.own.purge(KeepFor::Quarter, NOW), Emptied::default());
    assert_eq!(p.own.purge(KeepFor::Month, 0), Emptied::default(), "clock");
    let purged = p.own.purge(KeepFor::Month, NOW);
    assert_eq!((purged.files, purged.bytes), (1, 4));
    assert_eq!(p.only().name, "new.mp3");
}

#[test]
fn a_file_deleted_while_the_clock_is_behind_stays_its_whole_time() {
    let p = Place::new();
    p.put("first.mp3");
    let file = p.file("second.mp3", b"x");
    p.put_at(&file, NOW - 60 * DAY_MS);
    assert_eq!(p.own.purge(KeepFor::Month, NOW + DAY_MS).files, 0);
    assert_eq!(p.own.list().items.len(), 2);
}

#[test]
fn an_item_whose_record_cannot_be_read_is_never_deleted() {
    let p = Place::new();
    p.put("a.mp3");
    let item = p.only();
    let record = p.item_dir(&item).join(record::FILE);
    let held = p.item_dir(&item).join("files/a.mp3");
    for broken in [
        "",
        "not json",
        "[]",
        "{}",
        r#"{"files": "a.mp3"}"#,
        r#"{"files": ["a.mp3", "../../../music/b.mp3"], "deleted_ms": 1}"#,
    ] {
        fs::write(&record, broken).unwrap();
        assert_eq!(p.own.purge(KeepFor::Week, u64::MAX).files, 0, "{broken}");
        assert_eq!(p.empty(), Emptied::default(), "{broken}");
        assert!(held.is_file(), "{broken}");
        let listing = p.own.list();
        assert_eq!((listing.items.len(), listing.unreadable), (0, 1));
        assert!(p.own.put_back(&item.id).is_err());
    }
    // A date that cannot be read: it stays until the trash is emptied.
    fs::write(
        &record,
        r#"{"files": ["a.mp3"], "deleted_ms": "x", "new": 1}"#,
    )
    .unwrap();
    assert_eq!(p.own.purge(KeepFor::Week, NOW * 2).files, 0);
    assert_eq!(p.own.list().items.len(), 1);
    assert_eq!(p.empty().files, 1);
    assert!(!held.exists());
}

#[test]
fn emptying_takes_everything_whatever_the_time_chosen() {
    let p = Place::new();
    p.put("a.mp3");
    p.put("b.mp3");
    let outside = p.file("stays.mp3", b"x");
    let emptied = p.empty();
    assert_eq!((emptied.files, emptied.bytes), (2, 10));
    assert_eq!(emptied.problems, Vec::<String>::new());
    assert_eq!(p.own.list(), Listing::default());
    assert!(outside.is_file());
}

#[test]
fn a_file_no_record_names_is_kept_and_said() {
    let p = Place::new();
    p.put("a.mp3");
    let dir = p.item_dir(&p.only());
    fs::write(dir.join("files/other.mp3"), b"x").unwrap();
    let emptied = p.empty();
    assert_eq!(emptied.files, 0);
    assert_eq!(emptied.problems.len(), 1, "{emptied:?}");
    assert!(dir.join("files/other.mp3").is_file());
}

#[test]
fn one_item_deleted_leaves_the_others() {
    let p = Place::new();
    p.put("a.mp3");
    p.put("b.mp3");
    let items = p.own.list().items;
    let b = items.iter().find(|i| i.name == "b.mp3").unwrap();
    let ids = [b.id.clone(), "../../music".into(), String::new()];
    assert_eq!(p.own.delete(&ids).files, 1);
    assert_eq!(p.only().name, "a.mp3");
}

#[cfg(unix)]
#[test]
fn no_link_is_followed_out_of_the_trash() {
    use std::os::unix::fs::symlink;
    let p = Place::new();
    let outside = p.file("keep/files/a.mp3", b"x");
    let keep = p.dir.path().join("music/keep");
    let record = Record {
        files: vec!["a.mp3".into()],
        deleted_ms: Some(1),
        ..Record::default()
    };
    record.write(&keep).unwrap();
    let root = p.dir.path().join("data/.trash");
    fs::create_dir_all(root.join("half")).unwrap();
    // A whole item that is a link, and one whose files are.
    symlink(&keep, root.join("link")).unwrap();
    record.write(&root.join("half")).unwrap();
    symlink(keep.join("files"), root.join("half/files")).unwrap();
    assert_eq!(p.empty().files, 0);
    assert_eq!(p.own.delete(&["link".into(), "half".into()]).files, 0);
    assert!(outside.is_file());
    // A link in place of the file: the link goes, not what it names.
    p.put("b.mp3");
    let item = p.own.list().items;
    let dir = p.item_dir(item.iter().find(|i| i.name == "b.mp3").unwrap());
    fs::remove_file(dir.join("files/b.mp3")).unwrap();
    symlink(&outside, dir.join("files/b.mp3")).unwrap();
    assert_eq!(p.empty().files, 1);
    assert!(outside.is_file());
}

#[test]
fn a_record_an_earlier_container_wrote_names_todays() {
    let record = Record {
        from: "/var/mobile/Containers/Data/Application/OLD/Documents/Imported/a.mp3".into(),
        ..Record::default()
    };
    let home = Path::new("/var/mobile/Containers/Data/Application/NEW");
    assert_eq!(record.place(home), home.join("Documents/Imported/a.mp3"));
}

static TRASHED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn fake_trash(file: &Path) -> Result<(), String> {
    if file.to_string_lossy().contains("Network") {
        return Err("no Trash on this drive".into());
    }
    TRASHED.lock().unwrap().push(file.to_owned());
    fs::remove_file(file).map_err(|e| e.to_string())
}

#[test]
fn the_systems_trash_gets_the_track_list_too_and_a_refusal_deletes_nothing() {
    let p = Place::new();
    let trash = Trash::System(fake_trash);
    let put = |file: &Path| {
        trash.put(&Put {
            file: file.to_owned(),
            ..Put::default()
        })
    };
    let list = p.file("Take.ftracks", b"{}");
    let take = p.file("Take.wav", b"x");
    put(&take).unwrap();
    assert_eq!(*TRASHED.lock().unwrap(), [take, list.clone()]);
    assert!(!list.exists());

    let (list, take) = (
        p.file("Network/Take.ftracks", b"{}"),
        p.file("Network/Take.wav", b"x"),
    );
    assert_eq!(put(&take), Err("no Trash on this drive".into()));
    assert!(take.is_file() && list.is_file());
}

#[test]
fn the_own_trash_is_used_only_where_the_system_has_none() {
    let folder = || PathBuf::from("/data/.trash");
    assert!(Trash::with(None, folder).own().is_some());
    assert!(Trash::with(Some(fake_trash), folder).own().is_none());
}

#[test]
fn until_the_device_s_is_set_the_trash_takes_nothing() {
    let p = Place::new();
    let file = p.file("a.mp3", b"x");
    let put = Put {
        file: file.clone(),
        ..Put::default()
    };
    assert!(Trash::default().put(&put).is_err());
    assert!(file.is_file());
}

#[test]
fn deleting_for_good_takes_the_track_list_and_says_what_it_cannot() {
    let p = Place::new();
    let list = p.file("Take.ftracks", b"{}");
    let take = p.file("Take.wav", b"x");
    assert_eq!(gone_already(&take, &What::File), None);
    delete_for_good(&take, &What::File).unwrap();
    assert!(!take.exists() && !list.exists());
    assert!(gone_already(&take, &What::File).is_some());
    assert!(delete_for_good(&take, &What::File).is_err());
}

/// Writes that what is due was last looked for at `ms` in the trash `root`.
pub(crate) fn looked_at(root: &Path, ms: u64) {
    let kept = Kept {
        looked_ms: Some(ms),
        ..keep::read(root, true)
    };
    keep::write(root, &kept).unwrap();
}

/// A trash with a file deleted 40 days ago, looked at a day ago, kept for 30
/// days as the person chose.
fn with_one_due() -> (Place, PathBuf) {
    let p = Place::new();
    let file = p.file("old.mp3", b"1234");
    p.put_at(&file, NOW - 40 * DAY_MS);
    p.own.keep_for(KeepFor::Month).unwrap();
    let root = p.dir.path().join("data/.trash");
    looked_at(&root, NOW - DAY_MS);
    (p, root)
}

#[test]
fn what_is_due_goes_at_the_daily_look() {
    let (p, _) = with_one_due();
    assert_eq!(p.own.look(NOW - 1).files, 0, "less than a day ago");
    assert_eq!(p.own.look(NOW).files, 1);
    assert_eq!(p.own.list().items, []);
    assert_eq!(p.own.list().keep, KeepFor::Month);
}

/// Nothing outside the trash says how long it keeps files: only a choice in
/// it that can be read deletes anything.
#[test]
fn a_choice_that_is_lost_never_deletes_anything() {
    type Harm = fn(&Path);
    let harms: [(&str, Harm); 4] = [
        ("gone", |f| fs::remove_file(f).unwrap()),
        ("empty", |f| fs::write(f, "").unwrap()),
        ("without the choice", |f| {
            fs::write(f, r#"{"looked_ms": 1}"#).unwrap();
        }),
        ("not a choice", |f| {
            fs::write(f, r#"{"keep": "Soon", "looked_ms": 1}"#).unwrap();
        }),
    ];
    for (what, harm) in harms {
        let (p, root) = with_one_due();
        harm(&root.join("keep.json"));
        assert_eq!(p.own.list().keep, KeepFor::Never, "{what}: shown as it is");
        for day in 0..400 {
            assert_eq!(p.own.look(NOW + day * DAY_MS).files, 0, "{what}");
        }
        assert_eq!(p.own.list().items.len(), 1, "{what}");
        // Chosen again, it counts again.
        p.own.keep_for(KeepFor::Week).unwrap();
        assert_eq!(p.own.look(NOW + 400 * DAY_MS).files, 1, "{what}");
    }
}

#[test]
fn a_new_trash_keeps_files_for_the_usual_time() {
    let p = Place::new();
    assert_eq!(p.own.list().keep, KeepFor::Month);
    assert_eq!(p.own.look(NOW), Emptied::default());
    let file = p.file("a.mp3", b"x");
    p.put_at(&file, NOW);
    assert_eq!(p.own.list().keep, KeepFor::Month);
    for days in 1..30 {
        assert_eq!(p.own.look(NOW + days * DAY_MS).files, 0, "{days}");
    }
    assert_eq!(p.own.look(NOW + 30 * DAY_MS).files, 1);
}

#[test]
fn a_clock_set_years_ahead_deletes_nothing_that_day() {
    let (p, root) = with_one_due();
    let years = NOW + 10 * 365 * DAY_MS;
    assert_eq!(p.own.look(years).files, 0);
    assert_eq!(p.own.look(years + DAY_MS / 2).files, 0, "started again");
    assert_eq!(p.own.list().keep, KeepFor::Month, "the choice stays");
    // The clock is right again.
    looked_at(&root, years);
    assert_eq!(p.own.look(NOW - 15 * DAY_MS).files, 0, "not due then");
    assert_eq!(p.own.look(NOW).files, 1);
}

#[test]
fn a_look_that_cannot_be_noted_deletes_nothing() {
    let (p, root) = with_one_due();
    // A folder in the way of the file it is written through.
    fs::create_dir(root.join("keep.json.part")).unwrap();
    assert_eq!(p.own.look(NOW).files, 0);
    assert_eq!(p.own.list().items.len(), 1);
    assert!(p.own.keep_for(KeepFor::Never).is_err(), "and it is said");
}
