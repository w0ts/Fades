//! Where each track's file sits on the other devices, kept in the library:
//! what a smart list's file path rule needs here, since the files are
//! elsewhere on this device (see `fades_library::smart::Context`). Read from
//! the devices' `places.json` (see `places`) when that file changed.
//!
//! Local only: the table never travels, and nothing here is an edit.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension as _, params};

use crate::db;
use crate::error::Result;
use crate::places::{self, PLACES_FILE, Places};
use crate::shard::RECORDS_DIR;

/// The most rows written in one go: the app may write in between.
const ROWS: usize = 2000;

/// What tells one version of a device's file from the next; empty when it
/// has none.
fn stamp(dir: &Path) -> String {
    let Ok(meta) = fs::metadata(dir.join(PLACES_FILE)) else {
        return String::new();
    };
    let at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{}:{at}", meta.len())
}

fn stamp_key(source: &str) -> String {
    format!("places_seen:{source}")
}

fn stored(conn: &Connection, source: &str) -> Result<Places> {
    let mut stmt = conn.prepare("SELECT uid, place FROM sync_places WHERE source = ?1")?;
    let rows = stmt.query_map([source], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What turns `had` into `sent`: each identity with its place, `None` for
/// one that goes.
fn changes<'a>(had: &'a Places, sent: &'a Places) -> Vec<(&'a str, Option<&'a str>)> {
    let gone = had
        .keys()
        .filter(|uid| !sent.contains_key(*uid))
        .map(|uid| (uid.as_str(), None));
    let new = sent
        .iter()
        .filter(|(uid, place)| had.get(*uid) != Some(*place))
        .map(|(uid, place)| (uid.as_str(), Some(place.as_str())));
    gone.chain(new).collect()
}

/// Takes in the places of the devices `sources` (their records directory
/// names) under the library folder `root` whose file changed, and drops those
/// of the devices not in `keep`. Whether anything changed. Stopped half way,
/// it goes on the next time.
pub(crate) fn follow<'a>(
    conn: &mut Connection,
    root: &Path,
    sources: impl Iterator<Item = &'a String>,
    keep: &BTreeSet<String>,
) -> Result<bool> {
    let mut changed = false;
    for source in sources {
        let dir = root.join(RECORDS_DIR).join(source);
        let (key, now) = (stamp_key(source), stamp(&dir));
        if db::meta(conn, &key)?.unwrap_or_default() == now {
            continue;
        }
        let (had, sent) = (stored(conn, source)?, places::read_at(&dir));
        let changes = changes(&had, &sent);
        for some in changes.chunks(ROWS) {
            let tx = conn.transaction()?;
            for (uid, place) in some {
                match place {
                    Some(place) => tx.execute(
                        "INSERT OR REPLACE INTO sync_places (source, uid, place) VALUES (?1, ?2, ?3)",
                        params![source, uid, place],
                    )?,
                    None => tx.execute(
                        "DELETE FROM sync_places WHERE source = ?1 AND uid = ?2",
                        params![source, uid],
                    )?,
                };
            }
            tx.commit()?;
        }
        db::set_meta(conn, &key, &now)?;
        changed |= !changes.is_empty();
    }
    for source in others(conn, keep)? {
        conn.execute("DELETE FROM sync_places WHERE source = ?1", [&source])?;
        conn.execute("DELETE FROM sync_meta WHERE key = ?1", [stamp_key(&source)])?;
        changed = true;
    }
    Ok(changed)
}

/// The devices with places here that are not in `keep`.
fn others(conn: &Connection, keep: &BTreeSet<String>) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT DISTINCT source FROM sync_places")?;
    let all = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(all.into_iter().filter(|s| !keep.contains(s)).collect())
}

/// The places each track here (by its row) has on the other devices, where
/// they say more than its own path: of the devices in `listed` (their records
/// directory names), or of all. Nothing before this library first synced.
pub fn elsewhere(
    conn: &Connection,
    listed: Option<&BTreeSet<String>>,
) -> Result<HashMap<i64, Vec<String>>> {
    let installed = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sync_places'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !installed {
        return Ok(HashMap::new());
    }
    let mut stmt = conn.prepare(
        "SELECT t.id, t.path, p.place, p.source FROM sync_places p JOIN tracks t ON t.uid = p.uid \
         UNION ALL SELECT t.id, t.path, p.place, p.source FROM sync_places p \
         JOIN uid_aliases a ON a.old_uid = p.uid JOIN tracks t ON t.id = a.track_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut out: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    for row in rows {
        let (id, path, place, source) = row?;
        if listed.is_none_or(|l| l.contains(&source)) && !path.ends_with(&place) {
            out.entry(id).or_default().insert(place);
        }
    }
    Ok(out
        .into_iter()
        .map(|(id, places)| (id, places.into_iter().collect()))
        .collect())
}

#[cfg(test)]
mod tests {
    use fades_library::Library;

    use super::*;

    const MAC: &str = "MAC";

    fn library() -> Library {
        let mut lib = Library::open_in_memory().expect("lib");
        let conn = lib.sync_connection();
        db::install(conn).expect("install");
        for (id, path, uid) in [
            (1, "/pad/Rill/Molar/26 Molar.mp3", "u1"),
            (2, "/pad/Techno/b.mp3", "u2"),
        ] {
            conn.execute(
                "INSERT INTO tracks (id, path, uid) VALUES (?1, ?2, ?3)",
                params![id, path, uid],
            )
            .expect("track");
        }
        lib
    }

    fn says(root: &Path, places: &[(&str, &str)]) {
        let dir = root.join(RECORDS_DIR).join(MAC);
        fs::create_dir_all(&dir).expect("dir");
        let places = places
            .iter()
            .map(|(u, p)| ((*u).to_owned(), (*p).to_owned()))
            .collect();
        places::write_at(&dir, &places).expect("written");
    }

    fn heard(lib: &mut Library, root: &Path, devices: &[&str]) -> bool {
        let keep: BTreeSet<String> = devices.iter().map(|d| (*d).to_owned()).collect();
        follow(lib.sync_connection(), root, keep.iter(), &keep).expect("followed")
    }

    #[test]
    fn places_are_taken_in_once_follow_the_file_and_go_with_the_device() {
        let dir = tempfile::tempdir().expect("dir");
        let mut lib = library();
        assert!(!heard(&mut lib, dir.path(), &[MAC]), "no file yet");
        // u2 sits there as it does here: nothing to add.
        says(
            dir.path(),
            &[("u1", "(ingrid)/Molar.mp3"), ("u2", "Techno/b.mp3")],
        );
        assert!(heard(&mut lib, dir.path(), &[MAC]));
        assert!(!heard(&mut lib, dir.path(), &[MAC]), "the same file");
        let found = |lib: &mut Library| elsewhere(lib.sync_connection(), None).expect("read");
        assert_eq!(
            found(&mut lib),
            HashMap::from([(1, vec!["(ingrid)/Molar.mp3".to_owned()])])
        );
        let unlisted = elsewhere(lib.sync_connection(), Some(&BTreeSet::new()));
        assert!(unlisted.expect("read").is_empty(), "only listed devices");

        says(dir.path(), &[("u1", "moved to/Molar.mp3")]);
        assert!(heard(&mut lib, dir.path(), &[MAC]));
        assert_eq!(found(&mut lib)[&1], ["moved to/Molar.mp3"]);

        assert!(heard(&mut lib, dir.path(), &[]), "the device left the list");
        assert!(found(&mut lib).is_empty());
        assert!(
            heard(&mut lib, dir.path(), &[MAC]),
            "back: its file is read again"
        );
        assert_eq!(found(&mut lib).len(), 1);
    }

    #[test]
    fn a_library_that_never_synced_has_none() {
        let mut lib = Library::open_in_memory().expect("lib");
        assert!(
            elsewhere(lib.sync_connection(), None)
                .expect("read")
                .is_empty()
        );
    }
}
