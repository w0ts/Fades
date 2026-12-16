//! Moves one file and its row of the library, without ever replacing a
//! file.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::Path;

use fades_library::Library;

use super::layout::same_content;
use super::mover::Halt;

/// A copy on its way, hidden in the folder it goes into.
const PART: &str = ".fades-move.part";

/// Why a file did not move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// The new name has a file or a track.
    Taken(String),
    Stays(String),
    Halt(Halt),
}

impl From<std::io::Error> for Trouble {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            ErrorKind::StorageFull => Self::Halt(Halt::Full),
            ErrorKind::AlreadyExists => taken(),
            _ => Self::Stays(e.to_string()),
        }
    }
}

/// Removes a copy a run was cut short in from `folder`.
pub(crate) fn clear(folder: &Path) {
    let part = folder.join(PART);
    if there(&part)
        && let Err(e) = fs::remove_file(&part)
    {
        log::warn!("move: {} is left: {e}", part.display());
    }
}

fn taken() -> Trouble {
    Trouble::Taken("The name is taken".to_owned())
}

fn there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Whether neither a file nor a track has `path`.
pub(crate) fn free(lib: &Library, path: &Path) -> bool {
    !there(path) && matches!(lib.row_at_path(&path.to_string_lossy()), Ok(None))
}

/// Whether the file at `to` is the one at `from`, brought there by a run
/// that was cut short: the same file under two names, or a whole copy.
pub(crate) fn is_ours(from: &Path, to: &Path) -> bool {
    !there(from) || same_content(from, to).unwrap_or(false)
}

/// Whether the two paths are one name of one file (a folder reached two
/// ways): removing one would remove the file.
fn one_name(from: &Path, to: &Path) -> bool {
    if let (Ok(a), Ok(b)) = (fs::canonicalize(from), fs::canonicalize(to))
        && a == b
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if let (Ok(a), Ok(b)) = (fs::symlink_metadata(from), fs::symlink_metadata(to)) {
            return a.dev() == b.dev() && a.ino() == b.ino() && a.nlink() < 2;
        }
    }
    false
}

/// Brings the file at `from`, with `bytes` bytes, to `to`, and its row from
/// the first path of `rows` to the second. What an earlier run began is
/// ended.
pub(crate) fn carry(
    lib: &mut Library,
    (from, to): (&Path, &Path),
    bytes: u64,
    rows: (Option<String>, Option<String>),
) -> Result<(), Trouble> {
    let mut rows = Rows { lib, rows };
    match (there(from), there(to)) {
        (true, false) => bring(&mut rows, from, to),
        (false, true) => {
            let size = fs::metadata(to)?.len();
            if size != bytes && !rows.waits()? {
                return Err(Trouble::Stays("The file is not there".to_owned()));
            }
            rows.follow()
        }
        (true, true) if one_name(from, to) => rows.follow(),
        (true, true) if rows.may_join()? && is_ours(from, to) => {
            rows.follow()?;
            rows.leave(from, || Ok(()))
        }
        (true, true) => Err(taken()),
        (false, false) => Err(Trouble::Stays("The file is not there".to_owned())),
    }
}

/// The two paths of a file's row.
struct Rows<'a> {
    lib: &'a mut Library,
    rows: (Option<String>, Option<String>),
}

impl Rows<'_> {
    fn at(&self, path: Option<&String>) -> Result<bool, Trouble> {
        let Some(path) = path else { return Ok(false) };
        let row = self.lib.row_at_path(path).map_err(|e| failed(&e))?;
        Ok(row.is_some())
    }

    /// The row still has the old path.
    fn waits(&self) -> Result<bool, Trouble> {
        Ok(self.at(self.rows.0.as_ref())? && !self.at(self.rows.1.as_ref())?)
    }

    /// No other track has the file at the new place: the same bytes there
    /// are this one's.
    fn may_join(&self) -> Result<bool, Trouble> {
        Ok(self.rows.0.is_none()
            || !self.at(self.rows.1.as_ref())?
            || !self.at(self.rows.0.as_ref())?)
    }

    fn follow(&mut self) -> Result<(), Trouble> {
        let (Some(from), Some(to)) = &self.rows else {
            return Ok(());
        };
        self.lib
            .repoint_file(from, to)
            .map(|_| ())
            .map_err(|e| failed(&e))
    }

    fn back(&mut self) {
        let (Some(from), Some(to)) = &self.rows else {
            return;
        };
        if let Err(e) = self.lib.repoint_file(to, from) {
            log::error!("move: {from} not repointed back: {e}");
        }
    }

    /// Removes `from`, whose file is at its new place. When that cannot be
    /// done the row goes back, and `undo` takes the new one away.
    fn leave(
        &mut self,
        from: &Path,
        undo: impl FnOnce() -> std::io::Result<()>,
    ) -> Result<(), Trouble> {
        let Err(e) = fs::remove_file(from) else {
            return Ok(());
        };
        self.back();
        if let Err(e) = undo() {
            log::error!("move: the new file of {} is left: {e}", from.display());
        }
        Err(Trouble::Stays(e.to_string()))
    }
}

fn failed(e: &fades_library::Error) -> Trouble {
    Trouble::Stays(format!("The library cannot be changed: {e}"))
}

/// `to` is free and `from` is there.
fn bring(rows: &mut Rows<'_>, from: &Path, to: &Path) -> Result<(), Trouble> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    match fs::hard_link(from, to) {
        Ok(()) => finish(rows, from, to),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(taken()),
        Err(e) if e.kind() == ErrorKind::CrossesDevices => copy(rows, from, to),
        Err(_) if there(to) => Err(taken()),
        // A disk where a file has one name only.
        Err(_) => match fs::rename(from, to) {
            Ok(()) => rows.follow().inspect_err(|_| {
                if let Err(e) = fs::rename(to, from) {
                    log::error!("move: {} not put back: {e}", from.display());
                }
            }),
            Err(e) if e.kind() == ErrorKind::CrossesDevices => copy(rows, from, to),
            Err(e) => Err(e.into()),
        },
    }
}

/// The file is at `to` too: its row follows, and `from` goes.
fn finish(rows: &mut Rows<'_>, from: &Path, to: &Path) -> Result<(), Trouble> {
    if let Err(e) = rows.follow() {
        fs::remove_file(to)?;
        return Err(e);
    }
    rows.leave(from, || fs::remove_file(to))
}

/// To another disk: a copy, on the disk whole and compared, before the old
/// file goes.
fn copy(rows: &mut Rows<'_>, from: &Path, to: &Path) -> Result<(), Trouble> {
    let part = to.with_file_name(PART);
    let made = copied(from, &part).and_then(|()| placed(&part, to));
    if let Err(e) = made {
        if there(&part)
            && let Err(e) = fs::remove_file(&part)
        {
            log::warn!("move: {} is left: {e}", part.display());
        }
        return Err(e);
    }
    finish(rows, from, to)
}

fn copied(from: &Path, part: &Path) -> Result<(), Trouble> {
    if there(part) {
        fs::remove_file(part)?;
    }
    let mut file = File::create_new(part)?;
    std::io::copy(&mut File::open(from)?, &mut file)?;
    let facts = fs::metadata(from)?;
    // As old as it was: a later scan does not read it as changed.
    if let Ok(at) = facts.modified() {
        file.set_modified(at)?;
    }
    file.sync_all()?;
    fs::set_permissions(part, facts.permissions())?;
    if same_content(from, part)? {
        Ok(())
    } else {
        Err(Trouble::Stays("The copy is not the same".to_owned()))
    }
}

/// Gives the copy its name, and has the disk know it.
fn placed(part: &Path, to: &Path) -> Result<(), Trouble> {
    match fs::hard_link(part, to) {
        Ok(()) => fs::remove_file(part)?,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(taken()),
        Err(_) if there(to) => return Err(taken()),
        Err(_) => fs::rename(part, to)?,
    }
    if cfg!(unix)
        && let Some(dir) = to.parent()
    {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(track: &Path) -> Library {
        let mut lib = Library::open_in_memory().expect("a library");
        lib.add_file(track).expect("added");
        lib
    }

    fn text(path: &Path) -> Option<String> {
        path.to_str().map(str::to_owned)
    }

    /// What happens between two disks, where a file cannot have a name on
    /// each: the copy is whole, as old as the file, and the file goes last.
    #[test]
    fn to_another_disk_a_file_is_copied_compared_and_then_removed() {
        let dir = tempfile::tempdir().expect("a folder");
        let (from, to) = (dir.path().join("a.mp3"), dir.path().join("b.mp3"));
        fs::write(&from, "music").expect("written");
        let at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        let file = File::options().write(true).open(&from).expect("open");
        file.set_modified(at).expect("dated");
        let mut perms = fs::metadata(&from).expect("facts").permissions();
        perms.set_readonly(true);
        fs::set_permissions(&from, perms).expect("read only");
        // Left by a run that was cut short.
        fs::write(dir.path().join(PART), "mu").expect("written");
        let mut lib = library(&from);
        let mut rows = Rows {
            lib: &mut lib,
            rows: (text(&from), text(&to)),
        };
        copy(&mut rows, &from, &to).expect("moved");
        assert!(!there(&from) && !there(&dir.path().join(PART)));
        assert_eq!(fs::read_to_string(&to).expect("read"), "music");
        let facts = fs::metadata(&to).expect("facts");
        assert_eq!(facts.modified().expect("dated"), at);
        assert!(facts.permissions().readonly());
        assert!(
            lib.row_at_path(&to.to_string_lossy())
                .expect("read")
                .is_some()
        );
    }

    #[test]
    fn a_copy_never_replaces_a_file() {
        let dir = tempfile::tempdir().expect("a folder");
        let (from, to) = (dir.path().join("a.mp3"), dir.path().join("b.mp3"));
        fs::write(&from, "music").expect("written");
        fs::write(&to, "other").expect("written");
        let mut lib = library(&from);
        let mut rows = Rows {
            lib: &mut lib,
            rows: (text(&from), text(&to)),
        };
        assert!(matches!(
            copy(&mut rows, &from, &to),
            Err(Trouble::Taken(_))
        ));
        assert_eq!(fs::read_to_string(&to).expect("read"), "other");
        assert!(there(&from) && !there(&dir.path().join(PART)));
        assert!(
            lib.row_at_path(&from.to_string_lossy())
                .expect("read")
                .is_some()
        );
    }

    /// Two files with the same bytes, each a track: neither takes the
    /// other's place.
    #[test]
    fn a_track_there_already_is_never_taken_for_this_one() {
        let dir = tempfile::tempdir().expect("a folder");
        let (from, to) = (dir.path().join("a.mp3"), dir.path().join("b.mp3"));
        fs::write(&from, "music").expect("written");
        fs::write(&to, "music").expect("written");
        let mut lib = library(&from);
        lib.add_file(&to).expect("added");
        let moved = carry(&mut lib, (&from, &to), 5, (text(&from), text(&to)));
        assert!(matches!(moved, Err(Trouble::Taken(_))));
        assert!(there(&from) && there(&to));
    }
}
