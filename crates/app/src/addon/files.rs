//! Add-ons in files of their own, opened when the app starts: which of them are opened,
//! asked about or left alone.
//!
//! An add-on is an app of its own that holds just its file ([`HELD`]), put where apps are.
//! The app opens a copy of that file from its add-ons folder: the copy for this very build
//! may be one an update fetched. Without the add-on's app its copies go.
//!
//! Only a program that shares the app's code with its add-ons can open them; it hands over
//! how ([`Opener`]). Every other build has none, and the folder is never read.
//!
//! An add-on runs inside the app with all the app may do. So a file is opened only after
//! the person said yes to these very bytes (an [`Answer`] holds their SHA-256), and only
//! when its [`Mark`] names this very build of the app.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use fades_library::backup::sha256_hex as sha256;
use serde::{Deserialize, Serialize};

use super::Addon;
use super::mark::{self, Mark, Origin};
use crate::support::update::Version;

/// What an add-on's file ends with.
pub const EXTENSION: &str = if cfg!(windows) { "dll" } else { "dylib" };
/// Where an add-on's app holds its file.
const HELD: &str = if cfg!(windows) {
    "Add-on"
} else {
    "Contents/Add-on"
};
/// Names the files opened, until the app has started with them: those still in it at the
/// next start may have ended the app.
const OPENING: &str = ".opening";

/// How the running program opens add-ons.
#[derive(Debug, Clone, Copy)]
pub struct Opener {
    /// This build of the app, as the marks of its add-ons name it.
    pub build: &'static str,
    pub open: fn(&Path) -> Result<Box<dyn Addon>, String>,
}

/// What the person said about a file: kept in the settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub sha256: String,
    pub open: bool,
}

/// An add-on's file in the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddonFile {
    pub path: PathBuf,
    pub mark: Mark,
    pub sha256: String,
}

/// What becomes of a file at start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Opens,
    /// Not answered yet, or it ended the app the last time.
    Asks,
    /// The person said no.
    Off,
    /// Made for another build of the app.
    OtherBuild,
}

/// The folder the add-ons are in, beside the settings.
pub fn folder() -> PathBuf {
    crate::prefs::settings_path().with_file_name("Add-ons")
}

/// The folder the app at `exe` is in: `exe` is in `Contents/MacOS` of it, on Windows in its
/// own folder.
fn beside(exe: &Path) -> Option<PathBuf> {
    let up = if cfg!(windows) { 2 } else { 4 };
    exe.ancestors().nth(up).map(Path::to_owned)
}

/// Where add-ons' apps are looked for: beside the running app and where apps are put, on
/// Windows by an installer for one user.
pub fn places() -> Vec<PathBuf> {
    let mut places: Vec<PathBuf> = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .into_iter()
            .collect()
    } else {
        let own = std::env::home_dir().map(|home| home.join("Applications"));
        std::iter::once("/Applications".into()).chain(own).collect()
    };
    places.extend(std::env::current_exe().ok().and_then(|exe| beside(&exe)));
    places.sort();
    places.dedup();
    places
}

/// The add-ons held by the apps in `places`.
pub fn held(places: &[PathBuf]) -> Vec<AddonFile> {
    let mut folders: Vec<PathBuf> = places
        .iter()
        .filter_map(|place| std::fs::read_dir(place).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|app| app.path().join(HELD))
        .filter(|folder| folder.is_dir())
        .collect();
    folders.sort();
    folders.iter().flat_map(|folder| scan(folder)).collect()
}

/// Makes `folder` follow the add-ons `held` by apps: their files are copied into it, and the
/// copies of every other add-on are deleted. A held file for another build is copied only
/// when there is none of its add-on yet: it says where the one for this build is.
pub fn follow(folder: &Path, held: &[AddonFile], build: &str) {
    let failed = |path: &Path, e: &io::Error| log::warn!("add-ons: {}: {e}", path.display());
    let mut copies = scan(folder);
    copies.retain(|copy| {
        let stays = held.iter().any(|h| h.mark.name == copy.mark.name);
        if !stays && let Err(e) = std::fs::remove_file(&copy.path) {
            failed(&copy.path, &e);
        }
        stays
    });
    for file in held {
        let mut same = copies.iter().filter(|c| c.mark.name == file.mark.name);
        let there = if file.mark.build == build {
            same.any(|c| c.sha256 == file.sha256)
        } else {
            same.next().is_some()
        };
        if there {
            continue;
        }
        // Named after its bytes: another version never takes the place of an open one.
        let name = format!("{}.{EXTENSION}", &file.sha256[..16]);
        let copied = std::fs::read(&file.path).and_then(|bytes| put(folder, &name, &bytes));
        if let Err(e) = copied {
            failed(&file.path, &e);
        }
    }
}

/// The file at `path`, when it is an add-on.
pub fn look(path: &Path) -> io::Result<Option<AddonFile>> {
    let bytes = std::fs::read(path)?;
    Ok(mark::read(&bytes).map(|mark| AddonFile {
        path: path.to_owned(),
        mark,
        sha256: sha256(&bytes),
    }))
}

/// The add-ons in `folder`, by file name. One that cannot be read is logged and left out.
pub fn scan(folder: &Path) -> Vec<AddonFile> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == EXTENSION))
        .collect();
    paths.sort();
    paths
        .iter()
        .filter_map(|path| match look(path) {
            Ok(Some(file)) => Some(file),
            Ok(None) => {
                log::warn!("add-ons: {} is no add-on", path.display());
                None
            }
            Err(e) => {
                log::warn!("add-ons: cannot read {}: {e}", path.display());
                None
            }
        })
        .collect()
}

/// What becomes of `file` in the app's build `build`. `ended`: the files that may have
/// ended the app the last time.
pub fn fate(file: &AddonFile, build: &str, answers: &[Answer], ended: &[String]) -> Fate {
    if file.mark.build != build {
        return Fate::OtherBuild;
    }
    match answers.iter().find(|a| a.sha256 == file.sha256) {
        Some(answer) if !answer.open => Fate::Off,
        Some(_) if !ended.contains(&file.sha256) => Fate::Opens,
        _ => Fate::Asks,
    }
}

/// Where to fetch the file for this build of the app from, for a `file` of another build:
/// only one the person said yes to, and not for the version it is already of.
pub fn fetches<'a>(file: &'a AddonFile, app: &str, answers: &[Answer]) -> Option<&'a Origin> {
    let said_yes = answers.iter().any(|a| a.sha256 == file.sha256 && a.open);
    file.mark
        .origin
        .as_ref()
        .filter(|_| said_yes && file.mark.version != app)
}

/// `answers` with the one about `sha256` set to `open`.
#[must_use]
pub fn answered(answers: &[Answer], sha256: &str, open: bool) -> Vec<Answer> {
    let answer = Answer {
        sha256: sha256.to_owned(),
        open,
    };
    answers
        .iter()
        .filter(|a| a.sha256 != sha256)
        .cloned()
        .chain(std::iter::once(answer))
        .collect()
}

/// The files to speak of: one of each add-on, the one for `build` when there is one, else the
/// newest. (An update puts the next file beside the one in use, each for its own build of the
/// app.)
pub fn current(files: Vec<AddonFile>, build: &str) -> Vec<AddonFile> {
    let rank = |f: &AddonFile| (f.mark.build == build, Version::parse(&f.mark.version));
    let mut kept: Vec<AddonFile> = Vec::new();
    for file in files {
        match kept.iter_mut().find(|k| k.mark.name == file.mark.name) {
            None => kept.push(file),
            Some(k) if rank(&file) > rank(k) => *k = file,
            Some(_) => {}
        }
    }
    kept
}

/// The files of the add-on `opened` for other builds, but for the newest: going back to the
/// app before this one still finds its own.
pub fn outdated(files: &[AddonFile], opened: &AddonFile) -> Vec<PathBuf> {
    let mut others: Vec<&AddonFile> = files
        .iter()
        .filter(|f| f.mark.name == opened.mark.name && f.mark.build != opened.mark.build)
        .collect();
    others.sort_by_key(|f| std::cmp::Reverse(Version::parse(&f.mark.version)));
    others.iter().skip(1).map(|f| f.path.clone()).collect()
}

/// The other files of the add-on `added` for the same build: the added one takes their place.
pub fn replaced(files: &[AddonFile], added: &AddonFile) -> Vec<PathBuf> {
    files
        .iter()
        .filter(|f| f.path != added.path)
        .filter(|f| f.mark.name == added.mark.name && f.mark.build == added.mark.build)
        .map(|f| f.path.clone())
        .collect()
}

/// Puts an add-on's `bytes` in `folder` as `name`, whole or not at all.
pub fn put(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let part = folder.join(format!("{name}.part"));
    let path = folder.join(name);
    std::fs::write(&part, bytes)
        .and_then(|()| std::fs::rename(&part, &path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })?;
    Ok(path)
}

/// Whether macOS marked the file at `path` as downloaded. Opening it then fails, and macOS
/// shows a warning of its own.
#[cfg(target_os = "macos")]
fn blocked(path: &Path) -> bool {
    // An empty buffer asks for the mark's length only.
    rustix::fs::getxattr(path, "com.apple.quarantine", &mut [0u8; 0][..]).is_ok()
}

#[cfg(not(target_os = "macos"))]
fn blocked(_: &Path) -> bool {
    false
}

/// Writes a `file` macOS blocks anew in its place, when it still holds the bytes the person
/// said yes to. macOS marks a downloaded file and does not let an app open it as a library;
/// the copy the app writes has no such mark. (One not blocked stays: Windows does not let
/// anyone write over a library that is open.)
pub fn unblock(file: &AddonFile) -> io::Result<()> {
    let bytes = std::fs::read(&file.path)?;
    if sha256(&bytes) != file.sha256 {
        return Err(io::Error::other(
            "the file changed since it was asked about",
        ));
    }
    if !blocked(&file.path) {
        return Ok(());
    }
    let (Some(folder), Some(name)) = (file.path.parent(), file.path.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    put(folder, &name.to_string_lossy(), &bytes).map(drop)
}

/// The files opened since the app last started well: empty unless it ended before that.
pub fn ended_the_app(folder: &Path) -> Vec<String> {
    std::fs::read_to_string(folder.join(OPENING))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Opens `file`, noting it first in case that ends the app.
pub fn open(opener: &Opener, folder: &Path, file: &AddonFile) -> Result<Box<dyn Addon>, String> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join(OPENING))
        .and_then(|mut f| writeln!(f, "{}", file.sha256))
        .map_err(|e| format!("{}: {e}", folder.display()))?;
    // The same file downloaded again is blocked again: the yes to it still counts.
    if blocked(&file.path) {
        unblock(file).map_err(|e| format!("{}: {e}", file.path.display()))?;
    }
    (opener.open)(&file.path)
}

/// The app runs: nothing it opened ended it.
pub fn started(folder: &Path) {
    if let Err(e) = std::fs::remove_file(folder.join(OPENING))
        && e.kind() != io::ErrorKind::NotFound
    {
        log::warn!("add-ons: {}: {e}", folder.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "0.5.0 new 1.100.1";
    const EARLIER: &str = "0.4.0 old 1.100.1";
    const NOWHERE: [&str; 3] = [""; 3];

    /// The name of an add-on's file on this system.
    fn lib(name: &str) -> String {
        format!("{name}.{EXTENSION}")
    }

    fn file(path: &str, name: &str, build: &str) -> AddonFile {
        AddonFile {
            path: path.into(),
            mark: Mark {
                name: name.into(),
                version: "1.0.0".into(),
                build: build.into(),
                origin: None,
            },
            sha256: sha256(path.as_bytes()),
        }
    }

    #[test]
    fn a_file_opens_only_after_a_yes_to_its_own_bytes() {
        let a = file("a", "Trial", BUILD);
        assert_eq!(fate(&a, BUILD, &[], &[]), Fate::Asks);
        let yes = answered(&[], &a.sha256, true);
        assert_eq!(fate(&a, BUILD, &yes, &[]), Fate::Opens);
        let changed = AddonFile {
            sha256: sha256(b"other bytes"),
            ..a.clone()
        };
        assert_eq!(fate(&changed, BUILD, &yes, &[]), Fate::Asks);
        let no = answered(&yes, &a.sha256, false);
        assert_eq!(
            no.len(),
            1,
            "the later answer takes the earlier one's place"
        );
        assert_eq!(fate(&a, BUILD, &no, &[]), Fate::Off);
    }

    #[test]
    fn a_file_for_another_build_never_opens() {
        let a = file("a", "Trial", EARLIER);
        let yes = answered(&[], &a.sha256, true);
        assert_eq!(fate(&a, BUILD, &yes, &[]), Fate::OtherBuild);
    }

    #[test]
    fn only_a_file_said_yes_to_leads_to_its_next_one() {
        let mut a = file("a", "Trial", EARLIER);
        let yes = answered(&[], &a.sha256, true);
        assert_eq!(
            fetches(&a, "0.5.0", &yes),
            None,
            "it does not say from where"
        );
        let origin = ["o/trial", "Trial", ""];
        a.mark = mark::read(&mark::mark("Trial", "0.4.0", EARLIER, origin)).unwrap();
        assert!(fetches(&a, "0.5.0", &yes).is_some());
        assert_eq!(fetches(&a, "0.5.0", &[]), None, "never asked about");
        let no = answered(&[], &a.sha256, false);
        assert_eq!(fetches(&a, "0.5.0", &no), None, "switched off");
        assert_eq!(fetches(&a, "0.4.0", &yes), None, "the same file again");
    }

    #[test]
    fn a_file_that_ended_the_app_is_asked_about_again() {
        let a = file("a", "Trial", BUILD);
        let yes = answered(&[], &a.sha256, true);
        let ended = [sha256(b"another"), a.sha256.clone()];
        assert_eq!(fate(&a, BUILD, &yes, &ended), Fate::Asks, "one of two");
        assert_eq!(fate(&a, BUILD, &yes, &ended[..1]), Fate::Opens);
        let no = answered(&[], &a.sha256, false);
        assert_eq!(fate(&a, BUILD, &no, &ended), Fate::Off);
    }

    #[test]
    fn of_two_files_of_one_addon_the_one_for_this_build_counts() {
        let earlier = file("1", "Trial", EARLIER);
        let ours = file("2", "Trial", BUILD);
        let other = file("3", "Other", EARLIER);
        let all = vec![earlier.clone(), ours.clone(), other.clone()];
        assert_eq!(
            current(all.clone(), BUILD),
            [ours.clone(), other.clone()],
            "an add-on with no file for this build is still spoken of"
        );
        assert_eq!(current(all.clone(), EARLIER), [earlier.clone(), other]);
        assert_eq!(outdated(&all, &ours), Vec::<PathBuf>::new(), "one is kept");
        let mut oldest = file("0", "Trial", "0.3.0 older 1.100.1");
        oldest.mark.version = "0.9.0".into();
        let with_oldest = [vec![oldest.clone()], all.clone()].concat();
        assert_eq!(outdated(&with_oldest, &ours), [oldest.path.clone()]);
        let left = current(vec![oldest, earlier.clone()], BUILD);
        assert_eq!(left, [earlier], "the newest of those for other builds");
        let newer = file("4", "Trial", BUILD);
        assert_eq!(replaced(&all, &newer), std::slice::from_ref(&ours.path));
        assert_eq!(replaced(&all, &ours), Vec::<PathBuf>::new());
    }

    #[test]
    fn only_the_bytes_said_yes_to_are_unblocked() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = mark::mark("Trial", "1.0.0", BUILD, NOWHERE);
        let path = put(dir.path(), &lib("trial"), &bytes).unwrap();
        let file = look(&path).unwrap().unwrap();
        #[cfg(target_os = "macos")]
        {
            let xattr = |args: &[&str]| {
                let out = std::process::Command::new("/usr/bin/xattr")
                    .args(args)
                    .arg(&path)
                    .output()
                    .unwrap();
                String::from_utf8(out.stdout).unwrap()
            };
            xattr(&["-w", "com.apple.quarantine", "0083;00000000;Test;"]);
            assert!(blocked(&path));
            // The mark is gone before the opener sees the file.
            let opener = Opener {
                build: BUILD,
                open: |path| Err(format!("blocked: {}", blocked(path))),
            };
            let seen = open(&opener, dir.path(), &file).err();
            assert_eq!(seen.as_deref(), Some("blocked: false"));
            assert!(!xattr(&[]).contains("com.apple.quarantine"));
        }
        unblock(&file).unwrap();
        assert_eq!(look(&path).unwrap().as_ref(), Some(&file), "the same bytes");

        let other = mark::mark("Trial", "1.0.1", BUILD, NOWHERE);
        std::fs::write(&path, other).unwrap();
        assert!(unblock(&file).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), other, "left as it was");
    }

    #[test]
    fn an_addons_app_beside_the_app_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let (exe, addon) = if cfg!(windows) {
            ("Fades/Fades.exe", "Trial/Add-on")
        } else {
            (
                "Fades.app/Contents/MacOS/Fades",
                "Trial.app/Contents/Add-on",
            )
        };
        let place = beside(&dir.path().join(exe)).unwrap();
        assert_eq!(place, dir.path());
        let bytes = mark::mark("Trial", "1.0.0", BUILD, NOWHERE);
        let path = put(&dir.path().join(addon), &lib("trial"), &bytes).unwrap();
        let found = held(&[place]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, path);
    }

    #[test]
    fn the_folder_follows_the_addons_apps() {
        let dir = tempfile::tempdir().unwrap();
        let (apps, folder) = (dir.path().join("apps"), dir.path().join("Add-ons"));
        let hold = |version: &str, build: &str| {
            let bytes = mark::mark("Trial", version, build, NOWHERE);
            put(&apps.join("Trial.app").join(HELD), &lib("trial"), &bytes).unwrap();
        };
        let look_again = || {
            follow(&folder, &held(std::slice::from_ref(&apps)), BUILD);
            let mut versions: Vec<String> =
                scan(&folder).into_iter().map(|f| f.mark.version).collect();
            versions.sort();
            versions
        };
        std::fs::create_dir_all(apps.join("Another.app/Contents")).unwrap();
        assert_eq!(look_again(), Vec::<String>::new(), "no add-on's app");

        hold("1.0.0", EARLIER);
        assert_eq!(look_again(), ["1.0.0"], "says where the next one is");
        let fetched = mark::mark("Trial", "1.1.0", BUILD, NOWHERE);
        put(&folder, &lib("fetched"), &fetched).unwrap();
        assert_eq!(look_again(), ["1.0.0", "1.1.0"], "the fetched one stays");
        hold("1.0.1", EARLIER);
        assert_eq!(look_again(), ["1.0.0", "1.1.0"]);
        hold("1.2.0", BUILD);
        assert_eq!(look_again(), ["1.0.0", "1.1.0", "1.2.0"]);
        assert_eq!(look_again().len(), 3, "copied once");

        std::fs::remove_dir_all(apps.join("Trial.app")).unwrap();
        assert_eq!(look_again(), Vec::<String>::new(), "its app is gone");
    }

    #[test]
    fn the_folder_is_read_by_its_marks_and_a_start_that_ended_is_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Add-ons");
        assert_eq!(scan(&folder), []);
        assert_eq!(ended_the_app(&folder), Vec::<String>::new());

        let bytes = mark::mark("Trial", "1.0.0", BUILD, NOWHERE);
        let path = put(&folder, &lib("trial"), &bytes).unwrap();
        put(&folder, &lib("other"), b"not an add-on").unwrap();
        put(&folder, "notes.txt", &bytes).unwrap();
        let found = scan(&folder);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, path);
        assert_eq!(found[0].sha256, sha256(&bytes));

        let opener = Opener {
            build: BUILD,
            open: |_| Err("cannot be opened".into()),
        };
        let second = file("second", "Second", BUILD);
        assert!(open(&opener, &folder, &found[0]).is_err());
        assert!(open(&opener, &folder, &second).is_err());
        assert_eq!(
            ended_the_app(&folder),
            [found[0].sha256.clone(), second.sha256]
        );
        started(&folder);
        started(&folder);
        assert_eq!(ended_the_app(&folder), Vec::<String>::new());
    }
}
