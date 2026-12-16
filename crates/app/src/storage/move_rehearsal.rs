//! A move at full size, on request, in a folder of its own, with small files
//! that stand in for the music. It never reads or writes outside the folder
//! it is given:
//!
//! - `FADES_MOVE_DIR=<empty folder> FADES_MOVE_ROWS=20000`: a made-up
//!   library.
//! - `FADES_MOVE_DIR=<folder>` with a copy of a library in it
//!   (`library.sqlite`, and its settings as `settings.json`): the copies are
//!   copied again, and every path in them is made one under `<folder>/run`.
//!   `files.txt` (one full path a line) names files the library does not
//!   know, such as recordings and stems.
//!
//! The files go to `<folder>/run/chosen`, or, when there is one, to
//! `<folder>/other`, where another disk can be mounted.
//!
//! The move is made in a process of its own that is killed again and again
//! (`FADES_MOVE_KILLS`, 20 when not said), then ended, compared and undone.
//! What would go where is in `<folder>/plan.txt`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use fades_library::Library;

use super::folders::with_root;
use super::move_begin::{Order, begin};
use super::move_check::{Ask, look};
use super::move_plan::Places;
use super::move_run::{Job, make};
use super::mover::{Shared, Way};
use super::root::RootKind;
use crate::collections::Collections;
use crate::prefs::Settings;

const NAME: &str = "storage::move_rehearsal::a_move_at_full_size_is_killed_ended_and_undone";
const COLLECTIONS: usize = 8;

/// The folder of a run, with everything in it.
struct Stage {
    run: PathBuf,
    settings: Settings,
    places: Places,
}

/// The path `of` under the folder of the run.
fn under(run: &Path, of: &str) -> String {
    format!("{}{of}", run.display())
}

fn write(path: &Path, text: &str) {
    let dir = path.parent().expect("a parent");
    fs::create_dir_all(dir).expect("a folder");
    fs::write(path, text).expect("a file");
}

/// Every text that is a full path, under the folder of the run.
fn moved_in(value: &mut serde_json::Value, run: &Path) {
    match value {
        serde_json::Value::String(text) if text.starts_with('/') => *text = under(run, text),
        serde_json::Value::Array(all) => all.iter_mut().for_each(|v| moved_in(v, run)),
        serde_json::Value::Object(all) => all.values_mut().for_each(|v| moved_in(v, run)),
        _ => {}
    }
}

impl Stage {
    fn library(&self) -> PathBuf {
        self.run.join("library.sqlite")
    }

    /// From the copies in `dir`.
    fn copied(dir: &Path, run: PathBuf) -> Self {
        fs::copy(dir.join("library.sqlite"), run.join("library.sqlite")).expect("the copy");
        let text = fs::read_to_string(dir.join("settings.json")).expect("the settings");
        let mut value = serde_json::from_str(&text).expect("settings");
        moved_in(&mut value, &run);
        let (settings, rejected) = Settings::from_json(&value.to_string());
        assert!(rejected.is_empty(), "settings not read: {rejected:?}");
        let own = |p: PathBuf| PathBuf::from(under(&run, &p.to_string_lossy()));
        #[cfg(not(target_os = "ios"))]
        let homes = vec![own(crate::dirs::music()), own(crate::dirs::earlier_music())];
        #[cfg(target_os = "ios")]
        let homes = vec![own(crate::dirs::music())];
        let stage = Self {
            settings,
            places: Places {
                homes,
                imports: own(super::imports_dir()),
                imports_are_copies: false,
                stay: false,
            },
            run,
        };
        let mut lib = Library::open(stage.library()).expect("the copy opens");
        let prefix = stage.run.to_string_lossy().into_owned();
        lib.sync_connection()
            .execute(
                "UPDATE tracks SET path = ?1 || path WHERE path LIKE '/%'",
                [&prefix],
            )
            .expect("the paths");
        for track in lib.tracks().expect("the tracks") {
            let file = fades_library::drives::file_of(&track.path).to_path_buf();
            if file.starts_with(&stage.run) && !file.exists() {
                write(&file, &format!("stands in for {}", file.display()));
            }
        }
        let more = fs::read_to_string(dir.join("files.txt")).unwrap_or_default();
        for line in more.lines().filter(|l| l.starts_with('/')) {
            let file = PathBuf::from(under(&stage.run, line));
            if !file.exists() {
                write(&file, &format!("stands in for {line}"));
            }
        }
        stage
    }

    /// `rows` made-up tracks, most in Fades' own folders, some with stems
    /// beside them, many with the same names; and recordings and samples.
    fn made_up(run: PathBuf, rows: usize) -> Self {
        let home = run.join("me/Music/Fades");
        let mine = run.join("me/Music/Mine");
        let mut collections = Collections::from_folders(vec![mine.clone()])
            .with_identities()
            .expect("identities");
        for n in 0..COLLECTIONS {
            let name = format!("Crate {n}");
            let folder = home.join(&name);
            collections = collections
                .adopted(&format!("c{n}"), &name, 1, folder)
                .expect("a collection");
        }
        let settings = Settings {
            recordings_dir: home.join("Recordings"),
            samples_dir: home.join("Samples"),
            sets_dir: home.join("Sample Sets"),
            stems_dir: home.join("Stems"),
            collections,
            ..Settings::default()
        };
        let stage = Self {
            settings,
            places: Places {
                homes: vec![home.clone()],
                imports: run.join("me/Documents/Imported"),
                imports_are_copies: false,
                stay: false,
            },
            run,
        };
        let mut lib = Library::open(stage.library()).expect("a library");
        let tx = lib.sync_connection().transaction().expect("a transaction");
        for n in 0..rows {
            let file = if n % 20 == 0 {
                mine.join(format!("{n}.mp3"))
            } else {
                home.join(format!("Crate {}", n % COLLECTIONS))
                    .join(format!("Sender {}/{n}.mp3", n % 7))
            };
            write(&file, &format!("track {n}"));
            if n % 5 == 0 {
                write(&file.with_extension("fstem"), &format!("stems {n}"));
            }
            tx.execute(
                "INSERT INTO tracks (path, title, artist, album, uid) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![
                    file.to_string_lossy(),
                    format!("Title {}", n % 9000),
                    format!("Artist {}", n % 600),
                    format!("Album {}", n % 1500),
                    format!("uid{n}"),
                ],
            )
            .expect("a row");
        }
        tx.commit().expect("the rows");
        for n in 0..500 {
            write(
                &home.join(format!("Recordings/{n}.wav")),
                &format!("rec {n}"),
            );
            write(
                &home.join(format!("Samples/{n}.wav")),
                &format!("sample {n}"),
            );
        }
        stage
    }

    fn root(&self) -> PathBuf {
        let other = self.run.join("../other").canonicalize();
        other.map_or_else(|_| self.run.join("chosen/Fades"), |o| o.join("Fades"))
    }

    fn order(&self) -> Order {
        let root = self.root();
        Order {
            ask: Ask {
                places: self.places.clone(),
                library: Some(self.library()),
                settings: Box::new(with_root(&self.settings, &root, RootKind::Custom)),
                root,
                loaded: BTreeSet::new(),
            },
            logs: self.run.join("music-move"),
        }
    }

    fn job(&self, log: &Path, way: Way) -> Job {
        Job {
            log: log.to_path_buf(),
            way,
            library: Some(self.library()),
            sharing: None,
            stay: Vec::new(),
        }
    }

    /// Every track of the run: its identity, what its file holds, and the
    /// collections it is in.
    fn tracks(&self, collections: &Collections) -> BTreeMap<i64, Track> {
        let lib = Library::open(self.library()).expect("the library");
        let tracks = lib.tracks().expect("the tracks");
        let rows = tracks.into_iter().map(|t| {
            let file = fades_library::drives::file_of(&t.path).to_path_buf();
            let uid = lib.row_at_path(&t.path).expect("read").expect("there").1;
            let holds = fs::read_to_string(&file).ok();
            let track = Track {
                uid,
                holds,
                within: collections.holders(&file),
            };
            (t.id, track)
        });
        rows.collect()
    }

    /// Every file but the run's own, with what it holds.
    fn files(&self) -> BTreeMap<PathBuf, String> {
        let mut out = BTreeMap::new();
        let mut folders = vec![self.run.clone()];
        folders.extend(Some(self.root()).filter(|r| r.is_dir() && !r.starts_with(&self.run)));
        while let Some(dir) = folders.pop() {
            for entry in fs::read_dir(&dir).expect("a folder").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if dir != self.run && !path.starts_with(self.run.join("music-move")) {
                    let holds = fs::read_to_string(&path).expect("a file");
                    out.insert(path, holds);
                }
            }
        }
        out
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Track {
    uid: Option<String>,
    holds: Option<String>,
    within: (Vec<usize>, bool),
}

/// The process that is killed: it makes the move of the log it is given.
fn child(log: &Path) {
    let run = log.ancestors().nth(2).expect("the folder of the run");
    let job = Job {
        log: log.to_path_buf(),
        way: Way::There,
        library: Some(run.join("library.sqlite")),
        sharing: None,
        stay: Vec::new(),
    };
    make(&job, &Shared::default()).expect("it ran");
}

/// Kills a move `kills` times, each time after a little longer. Gives how
/// many of them were still at work.
fn killed(log: &Path, kills: u32) -> usize {
    let exe = std::env::current_exe().expect("this program");
    let mut at_work = 0;
    for n in 0..kills {
        let mut child = Command::new(&exe)
            .args(["--ignored", "--exact", NAME])
            .env("FADES_MOVE_LOG", log)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("started");
        std::thread::sleep(Duration::from_millis(60 + u64::from(n * 37 % 211)));
        if child.try_wait().expect("asked").is_none() {
            at_work += 1;
            child.kill().expect("killed");
        }
        child.wait().expect("ended");
    }
    at_work
}

fn timed<T>(what: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = work();
    println!("{what}: {:.2} s", start.elapsed().as_secs_f64());
    out
}

#[test]
#[ignore = "opt-in: FADES_MOVE_DIR names a folder for it (see the top of this file)"]
fn a_move_at_full_size_is_killed_ended_and_undone() {
    if let Some(log) = std::env::var_os("FADES_MOVE_LOG") {
        return child(Path::new(&log));
    }
    let dir = PathBuf::from(std::env::var_os("FADES_MOVE_DIR").expect("FADES_MOVE_DIR"));
    let dir = dir.canonicalize().expect("the folder is there");
    let number = |name: &str| std::env::var(name).ok().and_then(|n| n.parse().ok());
    let real = [crate::dirs::data(), crate::dirs::user_music()];
    assert!(
        !real
            .iter()
            .any(|r| dir.starts_with(r) || r.starts_with(&dir)),
        "not a folder of the app or of the person"
    );
    let run = dir.join("run");
    assert!(!run.exists(), "remove {} first", run.display());
    fs::create_dir(&run).expect("a folder");
    let stage = timed("the files made", || match number("FADES_MOVE_ROWS") {
        Some(rows) => Stage::made_up(run, rows),
        None => Stage::copied(&dir, run),
    });
    let order = stage.order();
    let files = stage.files();
    let tracks = stage.tracks(&stage.settings.collections);

    let (checked, ..) = timed("the plan", || look(&order.ask));
    let plan = &checked.plan;
    let lines: Vec<String> = plan
        .moves
        .iter()
        .map(|m| format!("{}\n    -> {}", m.from.display(), m.to.display()))
        .collect();
    let root = &order.ask.root;
    let within = |m: &super::move_plan::Move| m.from.starts_with(&dir) && m.to.starts_with(root);
    assert!(plan.moves.iter().all(within), "a file outside the folder");
    fs::write(dir.join("plan.txt"), lines.join("\n")).expect("the plan");
    println!("{} tracks, {} files", tracks.len(), files.len());
    println!("to move: {:?}", plan.groups());
    println!(
        "a number: {}, there already: {}, not found: {}",
        plan.numbered,
        plan.already.len(),
        plan.missing.len()
    );
    let ready = timed("getting ready (copies and log)", || begin(&order));
    let ready = ready.expect("ready").expect("files to move");
    println!("{} steps, {} files stay", ready.steps, ready.stay.len());

    let kills = number("FADES_MOVE_KILLS").unwrap_or(20);
    let at_work = killed(&ready.log, u32::try_from(kills).expect("a number"));
    println!("killed {at_work} times at work");
    let shared = Shared::default();
    let done = timed("the move, or its rest", || {
        make(&stage.job(&ready.log, Way::There), &shared)
    });
    let done = done.expect("it ran");
    println!(
        "{} steps made, {} files failed, {:?}",
        done.end.moved,
        done.end.failed.len(),
        done.end.halted
    );
    let after = ready.collections.without_folders(&done.gone);
    assert!(
        stage.tracks(&after) == tracks,
        "a track, its file or its collections changed"
    );
    let held = |files: &BTreeMap<PathBuf, String>| {
        let mut all: Vec<String> = files.values().cloned().collect();
        all.sort();
        all
    };
    assert!(
        held(&stage.files()) == held(&files),
        "a file is lost or there twice"
    );

    let back = timed("the undo", || {
        make(&stage.job(&ready.log, Way::Back), &shared)
    });
    let back = back.expect("it ran");
    assert_eq!((back.end.failed.len(), back.end.halted), (0, None));
    assert!(stage.files() == files, "not all is where it was");
    assert_eq!(stage.tracks(&stage.settings.collections), tracks);

    // Once more, not cut short, for the time it takes.
    let ready = begin(&stage.order())
        .expect("ready")
        .expect("files to move");
    let whole = timed("the move at once", || {
        make(&stage.job(&ready.log, Way::There), &shared)
    });
    assert_eq!(whole.expect("it ran").end.halted, None);
}
