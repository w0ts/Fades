//! Moves of real files in a temporary folder, cut short everywhere.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use fades_syncdata::leaving::{Kept, Leaving, Shared as SharedOne};

use super::super::move_check::Ask;
use super::super::move_log::Pair;
use super::super::move_plan::Places;
use super::super::mover::Halt;
use super::super::root::RootKind;
use super::*;
use crate::prefs::Settings;

/// A device with files Fades made in its earlier folders.
struct Device {
    dir: tempfile::TempDir,
    settings: Settings,
}

/// Every file under a folder, by its place in there, with what is in it.
type Tree = BTreeMap<String, Vec<u8>>;

fn tree(of: &Path) -> Tree {
    fn walk(top: &Path, dir: &Path, out: &mut Tree) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(top, &path, out);
            } else {
                let name = path.strip_prefix(top).expect("inside");
                let name = name.to_string_lossy().replace('\\', "/");
                out.insert(name, fs::read(&path).expect("read"));
            }
        }
    }
    let mut out = Tree::new();
    walk(of, of, &mut out);
    out
}

impl Device {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a folder");
        let base = dir.path().canonicalize().expect("there");
        let home = base.join("Fades");
        let files = [
            ("Fades/Techno/Grace/one.mp3", "one"),
            ("Fades/Techno/Grace/one.fstem", "stems of one"),
            ("Fades/Techno/Grace/one.fades", "data of one"),
            ("Fades/Techno/Grace/one.ftracks", "list of one"),
            ("Fades/Techno/two.mp3", "two"),
            ("Fades/Recordings/night.wav", "night"),
            ("Fades/Samples/kick.wav", "kick"),
            ("Mine/own.mp3", "own"),
        ];
        for (name, text) in files {
            let file = base.join(name);
            fs::create_dir_all(file.parent().expect("a parent")).expect("made");
            fs::write(file, text).expect("written");
        }
        let mut lib = Library::open(base.join("library.sqlite")).expect("a library");
        for name in [
            "Fades/Techno/Grace/one.mp3",
            "Fades/Techno/two.mp3",
            "Mine/own.mp3",
        ] {
            lib.add_file(&base.join(name)).expect("added");
        }
        let settings = Settings {
            recordings_dir: home.join("Recordings"),
            samples_dir: home.join("Samples"),
            sets_dir: home.join("Sample Sets"),
            stems_dir: home.join("Stems"),
            collections: Collections::from_folders(vec![base.join("Mine")])
                .with_identities()
                .expect("an identity")
                .adopted("t", "Techno", 1, home.join("Techno"))
                .expect("adopted"),
            ..Settings::default()
        };
        let device = Self { dir, settings };
        let settings =
            super::super::folders::with_root(&device.settings, &device.root(), RootKind::Custom);
        Self { settings, ..device }
    }

    fn base(&self) -> PathBuf {
        self.dir.path().canonicalize().expect("there")
    }

    fn root(&self) -> PathBuf {
        self.base().join("New")
    }

    fn library(&self) -> Library {
        Library::open(self.base().join("library.sqlite")).expect("a library")
    }

    fn order(&self) -> Order {
        Order {
            ask: Ask {
                places: Places {
                    homes: vec![self.base().join("Fades")],
                    imports: self.base().join("Imported"),
                    imports_are_copies: false,
                    stay: false,
                },
                library: Some(self.base().join("library.sqlite")),
                settings: Box::new(self.settings.clone()),
                root: self.root(),
                loaded: BTreeSet::new(),
            },
            logs: self.base().join("logs"),
        }
    }

    fn ready(&self) -> Ready {
        begin(&self.order()).expect("ready").expect("files to move")
    }

    fn job(&self, log: &Path, way: Way) -> Job {
        Job {
            log: log.to_path_buf(),
            way,
            library: Some(self.base().join("library.sqlite")),
            sharing: Some(self.base().join("leaving.json")),
            stay: Vec::new(),
        }
    }

    fn run(&self, log: &Path, way: Way) -> Finished {
        make(&self.job(log, way), &Shared::default()).expect("it ran")
    }

    /// Each track: what its file holds, its path, its identity.
    fn rows(&self) -> BTreeMap<i64, (String, Option<String>)> {
        let lib = self.library();
        let tracks = lib.tracks().expect("the tracks");
        let row = |path: &str| lib.row_at_path(path).expect("read").expect("there").1;
        tracks
            .into_iter()
            .map(|t| (t.id, (t.path.clone(), row(&t.path))))
            .collect()
    }

    /// The files without the library, the logs and the copies.
    fn files(&self) -> Tree {
        let all = tree(&self.base());
        all.into_iter()
            .filter(|(name, _)| name.contains('/') && !name.starts_with("logs/"))
            .collect()
    }

    /// Every track's file is there, and no two hold the same.
    fn sound(&self) {
        for (path, _) in self.rows().values() {
            assert!(Path::new(path).is_file(), "{path} is lost");
        }
        let files = self.files();
        let held: BTreeSet<&Vec<u8>> = files.values().collect();
        assert_eq!(held.len(), files.len(), "a file is there twice: {files:?}");
    }
}

/// What a device with everything moved has.
fn moved() -> Tree {
    [
        ("Mine/own.mp3", "own"),
        ("New/Recordings/night.wav", "night"),
        ("New/Samples/kick.wav", "kick"),
        ("New/Techno/Unknown Artist/Singles/one.fades", "data of one"),
        (
            "New/Techno/Unknown Artist/Singles/one.fstem",
            "stems of one",
        ),
        (
            "New/Techno/Unknown Artist/Singles/one.ftracks",
            "list of one",
        ),
        ("New/Techno/Unknown Artist/Singles/one.mp3", "one"),
        ("New/Techno/Unknown Artist/Singles/two.mp3", "two"),
    ]
    .map(|(n, t)| (n.to_owned(), t.as_bytes().to_vec()))
    .into()
}

#[test]
fn the_files_move_with_their_rows_and_side_files_and_all_come_back() {
    let device = Device::new();
    let (files, rows) = (device.files(), device.rows());
    let ready = device.ready();
    assert_eq!(device.files().len(), files.len(), "nothing moved yet");
    let done = device.run(&ready.log, Way::There);
    assert_eq!((done.end.moved, done.end.failed.len()), (4, 0));
    assert_eq!(done.end.halted, None);
    assert_eq!(
        device.files(),
        moved(),
        "the same bytes: no tag was written"
    );
    device.sound();
    let now = device.rows();
    assert!(
        rows.iter().all(|(id, r)| now[id].1 == r.1),
        "the identities stay"
    );
    assert!(
        !device.base().join("Fades").join("Techno").exists(),
        "empty folders go"
    );
    assert_eq!(done.gone, [device.base().join("Fades/Techno")]);
    assert!(done.head.library_copy.is_file() && done.head.settings_copy.is_file());

    let back = device.run(&ready.log, Way::Back);
    assert_eq!((back.end.moved, back.end.failed.len()), (4, 0));
    assert_eq!(device.files(), files);
    assert_eq!(device.rows(), rows);
}

/// The device as a stop at some point leaves it, for every point of a step.
#[test]
fn a_move_cut_short_anywhere_goes_on_or_back() {
    type Cut = fn(&Pair, &mut Library);
    let cuts: [(&str, Cut); 6] = [
        ("before anything", |_, _| {}),
        ("the file has both names", |p, _| {
            fs::create_dir_all(p.to.parent().expect("a parent")).expect("made");
            fs::hard_link(&p.from, &p.to).expect("linked");
        }),
        ("both names, and the row is at the new one", |p, lib| {
            fs::create_dir_all(p.to.parent().expect("a parent")).expect("made");
            fs::hard_link(&p.from, &p.to).expect("linked");
            follow_row(p, lib);
        }),
        ("the file is there, the row is not", |p, _| {
            fs::create_dir_all(p.to.parent().expect("a parent")).expect("made");
            fs::rename(&p.from, &p.to).expect("moved");
        }),
        (
            "the file and the row are there, the log does not say it",
            |p, lib| {
                fs::create_dir_all(p.to.parent().expect("a parent")).expect("made");
                fs::rename(&p.from, &p.to).expect("moved");
                follow_row(p, lib);
            },
        ),
        ("a copy half written", |p, _| {
            let dir = p.to.parent().expect("a parent");
            fs::create_dir_all(dir).expect("made");
            fs::write(dir.join(".fades-move.part"), "o").expect("written");
        }),
    ];
    for (what, cut) in cuts {
        for then in [Way::There, Way::Back] {
            let device = Device::new();
            let (files, rows) = (device.files(), device.rows());
            let ready = device.ready();
            let log = MoveLog::open(&ready.log).expect("the log");
            let step = log.steps.iter().find(|s| !s.beside.is_empty());
            cut(
                &step.expect("a track with side files").file,
                &mut device.library(),
            );
            if then == Way::There {
                device.run(&ready.log, Way::There);
                assert_eq!(device.files(), moved(), "{what}");
                let rows_now = device.rows();
                assert!(
                    rows_now.values().all(|(p, _)| Path::new(p).is_file()),
                    "{what}"
                );
                device.run(&ready.log, Way::Back);
            } else {
                device.run(&ready.log, Way::Back);
            }
            assert_eq!(device.files(), files, "{what}, then back");
            assert_eq!(device.rows(), rows, "{what}, then back");
        }
    }
}

fn follow_row(p: &Pair, lib: &mut Library) {
    let row = p.row.clone().expect("a track");
    let to = p.to.to_string_lossy();
    assert_eq!(lib.repoint_file(&row, &to).expect("repointed"), 1);
}

#[test]
fn stopped_by_the_person_it_says_so_and_goes_on_from_there() {
    let device = Device::new();
    let ready = device.ready();
    let shared = Shared::default();
    shared.stop();
    let done = make(&device.job(&ready.log, Way::There), &shared).expect("it ran");
    assert_eq!((done.end.moved, done.end.halted), (0, Some(Halt::Asked)));
    device.sound();
    device.run(&ready.log, Way::There);
    assert_eq!(device.files(), moved());
    // The undo stopped, then the rest again.
    let back = make(&device.job(&ready.log, Way::Back), &shared).expect("it ran");
    assert_eq!(back.end.halted, Some(Halt::Asked));
    device.run(&ready.log, Way::Back);
    device.run(&ready.log, Way::There);
    assert_eq!(device.files(), moved());
}

#[test]
fn a_taken_name_gets_a_number_and_the_file_there_stays() {
    let device = Device::new();
    let (files, rows) = (device.files(), device.rows());
    let ready = device.ready();
    let singles = device.root().join("Techno/Unknown Artist/Singles");
    fs::create_dir_all(&singles).expect("made");
    // Somebody put these there after the plan was made.
    fs::write(singles.join("two.mp3"), "another").expect("written");
    fs::write(singles.join("one.fstem"), "other stems").expect("written");
    let done = device.run(&ready.log, Way::There);
    assert_eq!(done.end.failed, []);
    let read = |name: &str| fs::read_to_string(singles.join(name)).expect(name);
    assert_eq!(read("two.mp3"), "another");
    assert_eq!(read("two (2).mp3"), "two");
    assert_eq!(read("one.fstem"), "other stems");
    assert_eq!(read("one (2).mp3"), "one");
    assert_eq!(read("one (2).fstem"), "stems of one", "they keep one name");
    device.sound();
    // The old place is taken when it goes back.
    let old = device.base().join("Fades/Techno/two.mp3");
    fs::create_dir_all(old.parent().expect("a parent")).expect("made");
    fs::write(&old, "a newer one").expect("written");
    device.run(&ready.log, Way::Back);
    assert_eq!(fs::read_to_string(&old).expect("read"), "a newer one");
    let beside = old.with_file_name("two (2).mp3");
    assert_eq!(fs::read_to_string(&beside).expect("read"), "two");
    let now = device.rows();
    // By its file name: a folder above can hold "two" too ("NetworkService").
    let is_two = |p: &str| {
        Path::new(p)
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("two"))
    };
    let (path, _) = now.values().find(|r| is_two(&r.0)).expect("a row");
    assert_eq!(Path::new(path), beside);
    assert_eq!(now.len(), rows.len());
    assert!(files.len() < device.files().len(), "nothing was lost");
}

#[test]
fn what_a_deck_has_loaded_moves_at_the_next_start() {
    let device = Device::new();
    let ready = device.ready();
    let shared = Shared::default();
    let on = device.base().join("Fades/Techno/Grace/one.mp3");
    shared.set_loaded(std::iter::once(on.as_path()));
    let done = make(&device.job(&ready.log, Way::There), &shared).expect("it ran");
    assert_eq!((done.end.moved, done.end.loaded), (3, 1));
    assert!(on.is_file() && on.with_extension("fstem").is_file());
    assert_eq!(
        done.gone,
        Vec::<PathBuf>::new(),
        "its folder is still listed"
    );
    let done = device.run(&ready.log, Way::There);
    assert_eq!((done.end.moved, done.end.loaded), (4, 0));
    assert_eq!(device.files(), moved());
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_move_is_listed_and_stays_whole() {
    use std::os::unix::fs::PermissionsExt as _;
    let device = Device::new();
    let ready = device.ready();
    let dir = device.base().join("Fades/Techno/Grace");
    let locked = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode));
    locked(0o555).expect("locked");
    let done = device.run(&ready.log, Way::There);
    locked(0o755).expect("open again");
    assert_eq!(done.end.moved, 3);
    let one = dir.join("one.mp3");
    assert_eq!(done.end.failed.len(), 1);
    assert_eq!(done.end.failed[0].0, one);
    assert!(one.is_file() && one.with_extension("fstem").is_file());
    device.sound();
}

#[test]
fn a_music_folder_that_goes_away_ends_the_run() {
    let device = Device::new();
    let files = device.files();
    let ready = device.ready();
    fs::remove_dir_all(device.root()).expect("gone");
    fs::write(device.root(), "no folder").expect("written");
    let done = device.run(&ready.log, Way::There);
    fs::remove_file(device.root()).expect("removed");
    assert_eq!(done.end.moved, 0);
    assert_eq!(device.files(), files);
}

/// What sharing remembers of the files speaks of their new places, also when
/// the first run was cut short before it could say so.
#[test]
fn what_sharing_remembers_follows_the_files_there_and_back() {
    let device = Device::new();
    let at = |name: &str| device.base().join(name).to_string_lossy().into_owned();
    let old = at("Fades/Techno/two.mp3");
    let file = device.base().join("leaving.json");
    let before = Leaving {
        collections: [(
            "t".to_owned(),
            SharedOne {
                looked: true,
                members: [("u".to_owned(), old.clone())].into(),
                ..SharedOne::default()
            },
        )]
        .into(),
        kept: [(
            "k".to_owned(),
            Kept {
                file: old.clone(),
                in_place: true,
                from: ["t".to_owned()].into(),
                ..Kept::default()
            },
        )]
        .into(),
        ..Leaving::default()
    };
    before.write(&file).expect("written");
    let ready = device.ready();
    // All files moved, and the app ended before sharing was told.
    let mut job = device.job(&ready.log, Way::There);
    job.sharing = None;
    make(&job, &Shared::default()).expect("it ran");
    assert_eq!(Leaving::read(&file), before);
    device.run(&ready.log, Way::There);
    let now = Leaving::read(&file);
    let new = at("New/Techno/Unknown Artist/Singles/two.mp3");
    assert_eq!(now.collections["t"].members["u"], new);
    assert_eq!(now.kept["k"].file, new);
    assert!(now.collections["t"].left.is_empty());
    device.run(&ready.log, Way::Back);
    assert_eq!(Leaving::read(&file), before);
}

#[test]
fn the_logs_and_copies_of_earlier_moves_go() {
    let device = Device::new();
    let logs = device.base().join("logs");
    fs::create_dir_all(&logs).expect("made");
    fs::write(logs.join("move-5.jsonl"), "old").expect("written");
    let ready = device.ready();
    let done = device.run(&ready.log, Way::There);
    assert!(!logs.join("move-5.jsonl").exists());
    assert!(ready.log.is_file());
    assert!(done.head.library_copy.is_file(), "to go back to");
    assert!(done.head.settings_copy.is_file());
}

#[test]
fn a_worker_that_broke_off_is_a_failure() {
    let answer: Answer<()> = Answer::of("broken", || panic!("broken")).expect("started");
    let got = (0..500).find_map(|_| {
        std::thread::sleep(std::time::Duration::from_millis(10));
        answer.take()
    });
    assert!(got.expect("within five seconds").is_err());
}
