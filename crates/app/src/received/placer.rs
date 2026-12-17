//! Moves one whole received file from staging into the tree, keeps the
//! sender's folder (named at its first file, renamed with the sender), and
//! points the library at the file. Never writes through a link, never
//! replaces a file: a taken name gets a number.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use fades_library::Library;
use fades_library::received::{self as rules, Origin, ReceivedFile, Sender, Target};

use crate::storage::layout::{Layout, TrackTags, numbered};

/// The library, however the caller holds it, locked only while it is used
/// (a file is copied with no lock held).
pub(crate) trait LibraryAccess {
    fn with<T>(&mut self, f: impl FnOnce(&mut Library) -> T) -> T;
}

/// A library shared with other threads.
pub(crate) struct Locked<'a>(pub &'a Mutex<Library>);

impl LibraryAccess for Locked<'_> {
    fn with<T>(&mut self, f: impl FnOnce(&mut Library) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Who a received file came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Source {
    /// Its ID: a device ID, or a paired computer's fingerprint.
    pub id: String,
    /// Its name now.
    pub name: String,
    /// The start of its ID, told apart from another sender of that name.
    pub short: String,
    pub origin: Origin,
}

/// Where a file goes in the tree, before it moves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Spot {
    pub path: PathBuf,
    /// The file there is this track's already.
    pub already: bool,
    /// The sender's place as cleaned here; empty when it gave none.
    pub place: String,
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn failed(what: &str, path: &Path, e: impl std::fmt::Display) -> String {
    format!("{what} {}: {e}", path.display())
}

/// The folder `source`'s files go into under the destination folder
/// `root` (each destination has its own): the one it has, else
/// a new one kept for it. A sender whose name changed gets its folder
/// renamed and the rows inside repointed (when that fails, the old folder
/// stays, and the next file tries again).
pub(crate) fn folder_of(
    lib: &mut impl LibraryAccess,
    root: &Path,
    source: &Source,
) -> Result<String, String> {
    let at = text(root);
    let (known, all) = lib
        .with(|l| -> fades_library::Result<_> {
            Ok((l.received_sender(&source.id, &at)?, l.received_senders()?))
        })
        .map_err(|e| format!("The received senders cannot be read: {e}"))?;
    let others: Vec<String> = all
        .into_iter()
        .filter(|s| s.sender != source.id && s.root == at)
        .map(|s| s.folder.to_lowercase())
        .collect();
    let taken = |f: &str| others.contains(&f.to_lowercase()) || root.join(f).exists();
    match known {
        Some(s) if s.name == source.name => Ok(s.folder),
        Some(s) => Ok(renamed(lib, root, &s, source, taken)),
        None => {
            let folder = rules::sender_folder(&source.name, &source.short, taken);
            let sender = Sender {
                sender: source.id.clone(),
                root: at,
                folder: folder.clone(),
                name: source.name.clone(),
            };
            lib.with(|l| l.set_received_sender(&sender))
                .map_err(|e| format!("The sender {} cannot be kept: {e}", source.name))?;
            Ok(folder)
        }
    }
}

/// Renames the folder of a sender that renamed itself, and repoints what is
/// inside. Gives the folder to use.
fn renamed(
    lib: &mut impl LibraryAccess,
    root: &Path,
    old: &Sender,
    source: &Source,
    taken: impl Fn(&str) -> bool,
) -> String {
    let new = rules::sender_folder(&source.name, &source.short, |f| {
        !f.eq_ignore_ascii_case(&old.folder) && taken(f)
    });
    let (from, to) = (root.join(&old.folder), root.join(&new));
    if new != old.folder && from.is_dir() {
        if let Err(e) = std::fs::rename(&from, &to) {
            log::warn!("received: {} not renamed: {e}", from.display());
            return old.folder.clone();
        }
        if let Err(e) = lib.with(|l| l.repoint_folder(&text(&from), &text(&to))) {
            log::warn!("received: {} not repointed: {e}", to.display());
            if std::fs::rename(&to, &from).is_ok() {
                return old.folder.clone();
            }
        }
    }
    let sender = Sender {
        sender: source.id.clone(),
        root: old.root.clone(),
        folder: new.clone(),
        name: source.name.clone(),
    };
    if let Err(e) = lib.with(|l| l.set_received_sender(&sender)) {
        log::warn!("received: sender {} not kept: {e}", source.name);
    }
    new
}

/// Where the file `staged` of track `uid` from `source` goes under `root`,
/// at the place it was sent with (else under `fallback`, a file name).
/// `None` while `root` cannot be reached.
pub(crate) fn spot(
    lib: &mut impl LibraryAccess,
    root: &Path,
    source: &Source,
    (staged, uid): (&Path, &str),
    place: Option<&str>,
    fallback: &str,
) -> Result<Option<Spot>, String> {
    if !super::reachable(root) {
        return Ok(None);
    }
    let folder = folder_of(lib, root, source)?;
    let ext = staged
        .extension()
        .map_or_else(String::new, |e| e.to_string_lossy().into_owned());
    let known = place.and_then(|p| rules::safe_place(p, &ext));
    let parts = known
        .clone()
        .unwrap_or_else(|| rules::fallback_place(fallback, &ext));
    let rel: PathBuf = std::iter::once(folder.as_str())
        .chain(parts.iter().map(String::as_str))
        .collect();
    fades_bep::pathsafe::refuse_links(root, &rel)
        .map_err(|e| failed("Not placed under", &root.join(&rel), e))?;
    let dir = root.join(&folder);
    let first = parts.iter().fold(dir.clone(), |p, part| p.join(part));
    let this = first.exists()
        && lib
            .with(|l| l.row_at_path(&text(&first)))
            .ok()
            .flatten()
            .is_some_and(|(_, u)| u.as_deref() == Some(uid));
    let target = rules::target(&dir, &parts, Path::exists, |p| this && p == first);
    let place = known.map_or_else(String::new, |p| p.join("/"));
    Ok(Some(match target {
        Target::Place(path) => Spot {
            path,
            already: false,
            place,
        },
        Target::Already(path) => Spot {
            path,
            already: true,
            place,
        },
    }))
}

/// Where the file `staged` of track `uid` goes in `folder` by its tags, in
/// the music folder `layout`. `None` while `folder` cannot be reached.
pub(crate) fn spot_by_tags(
    lib: &mut impl LibraryAccess,
    (layout, folder): (&Layout, &Path),
    (staged, uid): (&Path, &str),
    tags: &TrackTags,
) -> Result<Option<Spot>, String> {
    if !super::reachable(folder) {
        return Ok(None);
    }
    let ext = staged
        .extension()
        .map_or_else(String::new, |e| e.to_string_lossy().into_owned());
    let wanted = layout.track_in(folder, tags, &ext);
    if let Ok(rel) = wanted.strip_prefix(folder) {
        fades_bep::pathsafe::refuse_links(folder, rel)
            .map_err(|e| failed("Not placed under", &wanted, e))?;
    }
    for path in numbered(&wanted) {
        let row = lib
            .with(|l| l.row_at_path(&text(&path)))
            .map_err(|e| failed("Not looked up", &path, e))?;
        let there = std::fs::symlink_metadata(&path).is_ok();
        let already = match row {
            None if !there => false,
            Some((_, of)) if there && of.as_deref() == Some(uid) => true,
            // Another file, or the place of one that is away now.
            _ => continue,
        };
        let place = String::new();
        return Ok(Some(Spot {
            path,
            already,
            place,
        }));
    }
    Ok(None)
}

/// Moves a file: a rename on the same volume; across volumes a copy to a
/// hidden `.<name>.part` beside the target, renamed when whole, then the
/// original removed. Makes the target's folder.
pub(crate) fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let name = to
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let part = to.with_file_name(format!(".{name}.part"));
    if let Err(e) = std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, to)) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if let Err(e) = std::fs::remove_file(from) {
        log::warn!(
            "received: {} not removed after its copy: {e}",
            from.display()
        );
    }
    Ok(())
}

/// A file in staging that a library row holds already.
pub(crate) struct Arrival<'a> {
    pub row: i64,
    pub uid: &'a str,
    pub staged: &'a Path,
    pub source: &'a Source,
    /// The place it was sent with, when one was.
    pub place: Option<&'a str>,
    /// The file name to use when no place is known.
    pub fallback: &'a str,
}

/// What became of an arrival.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Placed {
    /// Moved into the tree, its row repointed.
    Moved(PathBuf),
    /// The file there was this track's already: the row took it and the
    /// copy in staging went.
    Joined(PathBuf),
    /// The received folder cannot be reached: it stays in staging.
    Waiting,
}

/// Places a file in staging that row `a.row` holds: moved into the tree,
/// the row repointed (path only) and the file remembered as received.
pub(crate) fn place(
    lib: &mut impl LibraryAccess,
    root: &Path,
    a: &Arrival<'_>,
) -> Result<Placed, String> {
    match spot(lib, root, a.source, (a.staged, a.uid), a.place, a.fallback)? {
        Some(spot) => place_at(lib, a, &spot),
        None => Ok(Placed::Waiting),
    }
}

/// As [`place`], in `folder` of the music folder `layout` by the track's
/// tags.
pub(crate) fn place_by_tags(
    lib: &mut impl LibraryAccess,
    layout: &Layout,
    folder: &Path,
    a: &Arrival<'_>,
) -> Result<Placed, String> {
    let tags = lib
        .with(|l| l.track_by_path(&text(a.staged)))
        .map_err(|e| failed("Not read", a.staged, e))?
        .map_or_else(TrackTags::default, |t| {
            TrackTags::of(&t, Path::new(a.fallback))
        });
    match spot_by_tags(lib, (layout, folder), (a.staged, a.uid), &tags)? {
        Some(spot) => place_at(lib, a, &spot),
        None => Ok(Placed::Waiting),
    }
}

/// Puts the file of `a` at `spot` and its row with it.
fn place_at(lib: &mut impl LibraryAccess, a: &Arrival<'_>, spot: &Spot) -> Result<Placed, String> {
    let mark = |id: i64| ReceivedFile {
        track_id: id,
        origin: a.source.origin,
        sender: a.source.id.clone(),
        place: spot.place.clone(),
    };
    if spot.already {
        std::fs::remove_file(a.staged).map_err(|e| failed("Not removed", a.staged, e))?;
        // This row becomes a stand-in again and joins the row of the file.
        lib.with(|l| -> Result<(), String> {
            fades_syncdata::unlink_files(l, &[text(a.staged)]).map_err(|e| e.to_string())?;
            fades_syncdata::relink_library(l).map_err(|e| e.to_string())?;
            l.mark_received_file(&mark(a.row))
                .map_err(|e| e.to_string())
        })
        .map_err(|e| failed("Not linked", &spot.path, e))?;
        return Ok(Placed::Joined(spot.path.clone()));
    }
    // The row names the place before the file is there: a scan that finds
    // the file then knows it, and never adds it as a new track.
    lib.with(|l| l.repoint(&[(a.row, text(&spot.path))]))
        .map_err(|e| failed("Not repointed to", &spot.path, e))?;
    if let Err(e) = move_file(a.staged, &spot.path) {
        // The file stayed in staging: its row names it there again.
        if let Err(back) = lib.with(|l| l.repoint(&[(a.row, text(a.staged))])) {
            log::warn!("received: {} not pointed back: {back}", a.staged.display());
        }
        return Err(failed("Not moved to", &spot.path, e));
    }
    lib.with(|l| l.mark_received_file(&mark(a.row)))
        .map_err(|e| failed("Not marked", &spot.path, e))?;
    Ok(Placed::Moved(spot.path.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tree {
        dir: tempfile::TempDir,
        lib: Mutex<Library>,
    }

    impl Tree {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().expect("dir"),
                lib: Mutex::new(Library::open_in_memory().expect("library")),
            }
        }

        fn root(&self) -> PathBuf {
            self.dir.path().join("Received")
        }

        /// A file in staging and its row.
        fn staged(&self, uid: &str, name: &str) -> (i64, PathBuf) {
            let path = self.dir.path().join("staging/abc").join(uid).join(name);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
            std::fs::write(&path, format!("audio {uid}")).expect("file");
            let mut lib = self.lib.lock().expect("lock");
            lib.sync_connection()
                .execute(
                    "INSERT INTO tracks (path, title, uid) VALUES (?1, 'T', ?2)",
                    rusqlite::params![text(&path), uid],
                )
                .expect("row");
            (lib.sync_connection().last_insert_rowid(), path)
        }

        fn path_of(&self, id: i64) -> String {
            let lib = self.lib.lock().expect("lock");
            lib.track(id).expect("q").expect("row").path
        }
    }

    fn salim() -> Source {
        Source {
            id: "abc-full-id".to_owned(),
            name: "Salim".to_owned(),
            short: "ABCDEFG".to_owned(),
            origin: Origin::Sync,
        }
    }

    fn arrive(t: &Tree, source: &Source, uid: &str, place: Option<&str>) -> (i64, Placed) {
        let (row, staged) = t.staged(uid, &format!("{uid}.mp3"));
        let fallback = format!("{uid}.mp3");
        let a = Arrival {
            row,
            uid,
            staged: &staged,
            source,
            place,
            fallback: &fallback,
        };
        let placed = place_in(t, &a);
        (row, placed)
    }

    /// `rel`'s parts under `root`, joined as the app joins them (on Windows a
    /// `/` kept in a joined text is not the separator).
    fn under(root: &Path, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(root.to_path_buf(), |p, part| p.join(part))
    }

    fn place_in(t: &Tree, a: &Arrival<'_>) -> Placed {
        place(&mut Locked(&t.lib), &t.root(), a).expect("placed")
    }

    #[test]
    fn a_file_lands_at_its_place_under_its_sender_and_its_row_follows() {
        let t = Tree::new();
        let (row, placed) = arrive(&t, &salim(), "u1", Some("Techno/2024/a.mp3"));
        let want = under(&t.root(), "Salim/Techno/2024/a.mp3");
        assert_eq!(placed, Placed::Moved(want.clone()));
        assert!(want.is_file());
        assert_eq!(t.path_of(row), text(&want));
        let lib = t.lib.lock().expect("lock");
        let kept = lib.received_file(row).expect("q").expect("kept");
        assert_eq!(kept.place, "Techno/2024/a.mp3");
        assert_eq!(kept.origin, Origin::Sync);
    }

    /// The library as a folder scan running at every moment sees it: before
    /// each use, any file under `root` that no row names is added, as new.
    struct Scanning<'a> {
        lib: &'a Mutex<Library>,
        root: PathBuf,
    }

    impl LibraryAccess for Scanning<'_> {
        fn with<T>(&mut self, f: impl FnOnce(&mut Library) -> T) -> T {
            let mut lib = self.lib.lock().expect("lock");
            let found: Vec<PathBuf> = walk(&self.root);
            for path in found {
                lib.add_file(&path).expect("scanned");
            }
            f(&mut lib)
        }
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.extend(walk(&path));
            } else {
                out.push(path);
            }
        }
        out
    }

    /// A scan that finds the file the moment it lands takes it for the
    /// arrival's row: one row, with the sender's identity.
    #[test]
    fn a_scan_while_a_file_lands_never_takes_it_for_a_new_track() {
        let t = Tree::new();
        let (row, staged) = t.staged("u1", "u1.mp3");
        let a = Arrival {
            row,
            uid: "u1",
            staged: &staged,
            source: &salim(),
            place: Some("a.mp3"),
            fallback: "u1.mp3",
        };
        let mut scanning = Scanning {
            lib: &t.lib,
            root: t.root(),
        };
        let placed = place(&mut scanning, &t.root(), &a).expect("placed");
        let want = under(&t.root(), "Salim/a.mp3");
        assert_eq!(placed, Placed::Moved(want.clone()));
        assert_eq!(t.path_of(row), text(&want));
        let mut lib = t.lib.lock().expect("lock");
        let rows: i64 = lib
            .sync_connection()
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
            .expect("count");
        assert_eq!(rows, 1, "no second row for the same audio");
    }

    #[test]
    fn with_no_place_the_file_goes_under_the_sender_by_its_name() {
        let t = Tree::new();
        let (row, placed) = arrive(&t, &salim(), "u2", None);
        let want = under(&t.root(), "Salim/u2.mp3");
        assert_eq!(placed, Placed::Moved(want.clone()));
        assert_eq!(t.path_of(row), text(&want));
        let hostile = arrive(&t, &salim(), "u3", Some("../../../etc/x.mp3")).1;
        assert_eq!(
            hostile,
            Placed::Moved(under(&t.root(), "Salim/etc/x.mp3")),
            "never outside the sender's folder"
        );
    }

    #[test]
    fn two_senders_of_one_name_never_meet_and_a_taken_name_gets_a_number() {
        let t = Tree::new();
        arrive(&t, &salim(), "u1", Some("a.mp3"));
        let other = Source {
            id: "other-id".to_owned(),
            short: "QRSTUVW".to_owned(),
            ..salim()
        };
        let placed = arrive(&t, &other, "u2", Some("a.mp3")).1;
        assert_eq!(
            placed,
            Placed::Moved(under(&t.root(), "Salim (QRSTUVW)/a.mp3"))
        );
        let again = arrive(&t, &salim(), "u3", Some("a.mp3")).1;
        assert_eq!(again, Placed::Moved(under(&t.root(), "Salim/a 2.mp3")));
    }

    #[test]
    fn a_renamed_sender_has_its_folder_renamed_and_rows_repointed() {
        let t = Tree::new();
        let (row, _) = arrive(&t, &salim(), "u1", Some("Techno/a.mp3"));
        let renamed = Source {
            name: "Salim B".to_owned(),
            ..salim()
        };
        let folder = folder_of(&mut Locked(&t.lib), &t.root(), &renamed).expect("folder");
        assert_eq!(folder, "Salim B");
        let want = under(&t.root(), "Salim B/Techno/a.mp3");
        assert!(want.is_file() && !t.root().join("Salim").exists());
        assert_eq!(t.path_of(row), text(&want));
    }

    #[test]
    fn an_unreachable_folder_keeps_the_file_in_staging() {
        let t = Tree::new();
        let (row, staged) = t.staged("u1", "u1.mp3");
        let a = Arrival {
            row,
            uid: "u1",
            staged: &staged,
            source: &salim(),
            place: Some("a.mp3"),
            fallback: "u1.mp3",
        };
        let gone = t.dir.path().join("Unplugged/Received");
        let placed = place(&mut Locked(&t.lib), &gone, &a).expect("placed");
        assert_eq!(placed, Placed::Waiting);
        assert!(staged.is_file());
        assert_eq!(t.path_of(row), text(&staged));
    }

    #[test]
    fn a_file_already_there_for_the_track_takes_the_row_and_the_copy_goes() {
        let t = Tree::new();
        let (first, _) = arrive(&t, &salim(), "u1", Some("a.mp3"));
        let (row, staged) = t.staged("u1", "u1.mp3");
        let a = Arrival {
            row,
            uid: "u1",
            staged: &staged,
            source: &salim(),
            place: Some("a.mp3"),
            fallback: "u1.mp3",
        };
        let want = under(&t.root(), "Salim/a.mp3");
        assert_eq!(place_in(&t, &a), Placed::Joined(want.clone()));
        assert!(!staged.exists(), "the second copy went");
        let lib = t.lib.lock().expect("lock");
        let rows = lib.rows_of_uid("u1").expect("rows");
        assert_eq!(rows.len(), 1, "one row: {rows:?}");
        assert_eq!(rows[0].1, text(&want));
        assert!(rows[0].0 == first || rows[0].0 == row);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_tree_is_never_followed() {
        let t = Tree::new();
        let outside = t.dir.path().join("outside");
        std::fs::create_dir_all(&outside).expect("dir");
        std::fs::create_dir_all(t.root().join("Salim")).expect("dir");
        std::os::unix::fs::symlink(&outside, under(&t.root(), "Salim/Techno")).expect("link");
        let (row, staged) = t.staged("u1", "u1.mp3");
        let a = Arrival {
            row,
            uid: "u1",
            staged: &staged,
            source: &salim(),
            place: Some("Techno/a.mp3"),
            fallback: "u1.mp3",
        };
        // The existing "Salim" folder is no sender's: Salim gets another.
        let placed = place(&mut Locked(&t.lib), &t.root(), &a).expect("placed");
        assert_eq!(
            placed,
            Placed::Moved(under(&t.root(), "Salim (ABCDEFG)/Techno/a.mp3"))
        );
        let lib = t.lib.lock().expect("lock");
        lib.set_received_sender(&Sender {
            sender: salim().id,
            root: t.root().to_string_lossy().into_owned(),
            folder: "Salim".to_owned(),
            name: "Salim".to_owned(),
        })
        .expect("sender");
        drop(lib);
        let (row, staged) = t.staged("u2", "u2.mp3");
        let a = Arrival {
            row,
            uid: "u2",
            staged: &staged,
            source: &salim(),
            place: Some("Techno/b.mp3"),
            fallback: "u2.mp3",
        };
        assert!(place(&mut Locked(&t.lib), &t.root(), &a).is_err());
        assert!(staged.is_file(), "left in staging");
        assert!(!outside.join("b.mp3").exists(), "nothing through the link");
    }

    #[test]
    fn a_move_makes_the_folder_and_leaves_no_original() {
        let dir = tempfile::tempdir().expect("dir");
        let from = dir.path().join("a.mp3");
        std::fs::write(&from, "audio").expect("file");
        let to = dir.path().join("deep/b.mp3");
        move_file(&from, &to).expect("moved");
        assert!(to.is_file() && !from.exists());
        assert!(move_file(&from, &to).is_err(), "a missing file is an error");
    }
}
