//! Audio the engine brought for a track with no stand-in row here. Audio is
//! fetched only for tracks that wait for it (see `audio::wanted`), so such
//! a file came late: its track was deleted here while it was on its way,
//! or its file came by another way first. It never becomes a track again.

use std::path::Path;

use fades_library::Library;

/// What became of a file that arrived with no stand-in row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Late {
    /// A row names the file already: it keeps it, with the identity it was
    /// sent for when the row has none.
    Kept(i64),
    /// Nothing here waits for it: the copy is removed.
    Dropped,
}

/// Settles `path`, the audio sent for the track `uid`, when no stand-in row
/// took it.
pub(crate) fn settle(lib: &mut Library, path: &Path, uid: &str) -> fades_library::Result<Late> {
    let Some(row) = lib.track_by_path(&path.to_string_lossy())? else {
        if let Err(e) = std::fs::remove_file(path) {
            log::warn!("fades sync: {} not removed: {e}", path.display());
        }
        if let Some(folder) = path.parent() {
            let _ = std::fs::remove_dir(folder);
        }
        return Ok(Late::Dropped);
    };
    // The identity worked out from the file can differ from the one it was
    // sent for (one given by an earlier version): the sender would then
    // see a track it does not know, and both devices would hold it twice.
    if !uid.is_empty() {
        lib.set_track_uid(row.id, uid)?;
    }
    lib.track_uid(row.id)?;
    Ok(Late::Kept(row.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arrived(dir: &Path, uid: &str) -> std::path::PathBuf {
        let path = dir.join(uid).join(format!("{uid}.mp3"));
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, format!("audio of {uid}").repeat(100)).expect("file");
        path
    }

    fn uid_of(lib: &mut Library, id: i64) -> Option<String> {
        lib.sync_connection()
            .query_row("SELECT uid FROM tracks WHERE id = ?1", [id], |r| r.get(0))
            .expect("row")
    }

    fn rows(lib: &mut Library) -> i64 {
        lib.sync_connection()
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
            .expect("count")
    }

    #[test]
    fn a_late_copy_of_a_track_deleted_here_never_becomes_a_track() {
        let dir = tempfile::tempdir().expect("dir");
        let mut lib = Library::open_in_memory().expect("library");
        let path = arrived(dir.path(), "u22");
        assert_eq!(
            settle(&mut lib, &path, "u22").expect("settled"),
            Late::Dropped
        );
        assert_eq!(rows(&mut lib), 0);
        assert!(!path.exists(), "the copy went");
        assert!(!dir.path().join("u22").exists(), "and its folder");
    }

    #[test]
    fn a_row_that_names_the_file_keeps_it_with_the_identity_sent() {
        let dir = tempfile::tempdir().expect("dir");
        let mut lib = Library::open_in_memory().expect("library");
        let bare = arrived(dir.path(), "u1");
        let found = lib.add_file(&bare).expect("scanned");
        assert_eq!(
            settle(&mut lib, &bare, "u1").expect("settled"),
            Late::Kept(found)
        );
        assert_eq!(uid_of(&mut lib, found).as_deref(), Some("u1"));
        let named = arrived(dir.path(), "u2");
        let own = lib.add_file(&named).expect("scanned");
        lib.set_track_uid(own, "kept").expect("uid");
        settle(&mut lib, &named, "u2").expect("settled");
        assert_eq!(uid_of(&mut lib, own).as_deref(), Some("kept"));
        assert!(named.is_file(), "a file a row names stays");
    }
}
