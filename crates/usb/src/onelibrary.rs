//! `PIONEER/rekordbox/exportLibrary.db`, the `OneLibrary` database the 2023+ players read
//!: SQLite under `SQLCipher` 4, keyed with rekordbox's shared
//! passphrase, written from the finished `export.pdb` so the two always list the same
//! tracks and playlists. Cues, grids and waveforms stay in the analysis files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use rusqlite::{Connection, params};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

use crate::pdb::read::Database;
use crate::{Result, sqlcipher};

pub const DB_NAME: &str = "exportLibrary.db";
pub use fades_library::outside::onelibrary::PASSPHRASE;
pub const DB_VERSION: &str = "1000";
pub const ANALYSED_BITS: i64 = 41;
pub const CONTENT_LINK: i64 = 0x000C_0700;

#[path = "onelibrary_schema.rs"]
mod schema;
pub use schema::{CATEGORIES, COLORS, MENU_ITEMS, MYTAG_ROOTS, SCHEMA, SORT_OPTIONS};

/// `content.fileType` by extension.
pub fn file_type(path: &str) -> Option<i64> {
    let ext = Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())?;
    Some(match ext.as_str() {
        "mp3" => 1,
        "m4a" | "aac" | "mp4" => 4,
        "flac" => 5,
        "wav" => 11,
        "aif" | "aiff" => 12,
        _ => return None,
    })
}

/// Everything `export.pdb` says that the `OneLibrary` database repeats.
#[derive(Debug, Clone, Default)]
pub struct Library {
    pub tracks: Vec<crate::pdb::read::Track>,
    pub artists: Vec<(u32, String)>,
    /// (id, name, artist id).
    pub albums: Vec<(u32, String, u32)>,
    pub genres: Vec<(u32, String)>,
    pub labels: Vec<(u32, String)>,
    pub keys: Vec<(u32, String)>,
    /// (id, the path of the picture).
    pub images: Vec<(u32, String)>,
    pub playlists: Vec<crate::pdb::read::TreeNode>,
    /// Playlist id -> track ids in playlist order (playlists by id).
    pub entries: BTreeMap<u32, Vec<u32>>,
}

/// Python's dict of `{id: name}` built row by row: one entry an id, the last row wins, in
/// the order the ids first appear.
fn by_id<T: Clone>(rows: impl Iterator<Item = (u32, T)>) -> Vec<(u32, T)> {
    let mut out: Vec<(u32, T)> = Vec::new();
    for (id, v) in rows {
        match out.iter_mut().find(|(i, _)| *i == id) {
            Some(slot) => slot.1 = v,
            None => out.push((id, v)),
        }
    }
    out
}

/// Reads what the `OneLibrary` database repeats; lookups keep only the rows a track uses.
pub fn read_pdb(db: &Database) -> Library {
    let tracks: Vec<_> = db
        .tracks
        .iter()
        .filter(|t| !t.file_path().is_empty())
        .cloned()
        .collect();
    let mut used_artists: BTreeSet<u32> = tracks
        .iter()
        .flat_map(|t| {
            [
                t.artist_id,
                t.remixer_id,
                t.original_artist_id,
                t.composer_id,
            ]
        })
        .collect();
    let used = |f: fn(&crate::pdb::read::Track) -> u32| -> BTreeSet<u32> {
        tracks.iter().map(f).collect()
    };
    let (albums_used, genres_used, labels_used, keys_used) = (
        used(|t| t.album_id),
        used(|t| t.genre_id),
        used(|t| t.label_id),
        used(|t| t.key_id),
    );
    let albums: Vec<(u32, String, u32)> = by_id(
        db.albums
            .iter()
            .filter(|a| albums_used.contains(&a.id))
            .map(|a| (a.id, (a.name.clone(), a.artist_id))),
    )
    .into_iter()
    .map(|(id, (name, artist))| (id, name, artist))
    .collect();
    used_artists.extend(albums.iter().map(|a| a.2));
    let names = |rows: &[crate::pdb::read::Named], keep: &BTreeSet<u32>| {
        by_id(
            rows.iter()
                .filter(|r| keep.contains(&r.id))
                .map(|r| (r.id, r.name.clone())),
        )
    };
    let known: BTreeSet<u32> = tracks.iter().map(|t| t.id).collect();
    let mut sorted = db.entries.clone();
    sorted.sort_by_key(|e| (e.playlist_id, e.entry_index));
    let mut entries: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for e in sorted.iter().filter(|e| known.contains(&e.track_id)) {
        entries.entry(e.playlist_id).or_default().push(e.track_id);
    }
    Library {
        artists: names(&db.artists, &used_artists),
        genres: names(&db.genres, &genres_used),
        labels: names(&db.labels, &labels_used),
        keys: names(&db.keys, &keys_used),
        images: by_id(db.artwork.iter().map(|a| (a.id, a.name.clone()))),
        albums,
        playlists: db.tree.clone(),
        entries,
        tracks,
    }
}

/// The `*ForSearch` twin of a name: accents dropped, upper-cased.
pub fn for_search(name: &str) -> String {
    name.nfkd()
        .filter(|&c| canonical_combining_class(c) == 0)
        .collect::<String>()
        .to_uppercase()
}

fn or_none(v: u32) -> Option<i64> {
    (v != 0).then_some(i64::from(v))
}

fn text_or_none(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}

fn write_rows(conn: &Connection, lib: &Library, created: &str) -> rusqlite::Result<()> {
    for (id, kind, name) in MENU_ITEMS {
        let name = format!("\u{FFFA}{name}\u{FFFB}");
        conn.execute(
            "INSERT INTO menuItem VALUES (?,?,?)",
            params![id, kind, name],
        )?;
    }
    for c in CATEGORIES {
        conn.execute(
            "INSERT INTO category VALUES (?,?,?,?)",
            params![c.0, c.1, c.2, c.3],
        )?;
    }
    for s in SORT_OPTIONS {
        conn.execute(
            "INSERT INTO sort VALUES (?,?,?,?,?)",
            params![s.0, s.1, s.2, s.3, s.4],
        )?;
    }
    for (id, name) in COLORS {
        conn.execute("INSERT INTO color VALUES (?,?)", params![id, name])?;
    }
    for (id, seq, name) in MYTAG_ROOTS {
        conn.execute(
            "INSERT INTO myTag (myTag_id, sequenceNo, name, attribute, myTag_id_parent) VALUES (?,?,?,?,0)",
            params![id, seq, name, 1],
        )?;
    }
    for (id, name) in &lib.artists {
        conn.execute(
            "INSERT INTO artist VALUES (?,?,?)",
            params![id, name, for_search(name)],
        )?;
    }
    for (id, name, artist) in &lib.albums {
        conn.execute(
            "INSERT INTO album VALUES (?,?,?,NULL,0,?)",
            params![id, name, or_none(*artist), for_search(name)],
        )?;
    }
    for (table, rows) in [
        ("genre", &lib.genres),
        ("label", &lib.labels),
        ("key", &lib.keys),
    ] {
        for (id, name) in rows {
            conn.execute(
                &format!("INSERT INTO {table} VALUES (?,?)"),
                params![id, name],
            )?;
        }
    }
    for (id, path) in &lib.images {
        conn.execute("INSERT INTO image VALUES (?,?)", params![id, path])?;
    }
    write_content(conn, lib)?;
    for p in &lib.playlists {
        conn.execute(
            "INSERT INTO playlist (playlist_id, sequenceNo, name, image_id, attribute, playlist_id_parent) VALUES (?,?,?,NULL,?,?)",
            params![p.id, p.sort_order, p.name, i64::from(p.is_folder), p.parent_id],
        )?;
    }
    for (pid, cids) in &lib.entries {
        for (n, cid) in cids.iter().enumerate() {
            conn.execute(
                "INSERT INTO playlist_content VALUES (?,?,?)",
                params![pid, cid, n as i64 + 1],
            )?;
        }
    }
    conn.execute(
        "INSERT INTO property VALUES ('',?,?,?,0,0)",
        params![DB_VERSION, lib.tracks.len() as i64, created],
    )?;
    Ok(())
}

fn write_content(conn: &Connection, lib: &Library) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(
        "INSERT INTO content (content_id, title, titleForSearch, bpmx100, length, \
         trackNo, discNo, artist_id_artist, artist_id_remixer, \
         artist_id_originalArtist, artist_id_composer, album_id, genre_id, \
         label_id, key_id, color_id, djComment, rating, releaseYear, releaseDate, \
         dateAdded, path, fileName, fileSize, fileType, bitrate, bitDepth, \
         samplingRate, analysisDataFilePath, analysedBits, contentLink, image_id) \
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )?;
    for t in &lib.tracks {
        let filename = if t.filename().is_empty() {
            Path::new(t.file_path())
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
        } else {
            t.filename().to_owned()
        };
        stmt.execute(params![
            t.id,
            t.title(),
            for_search(t.title()),
            t.tempo,
            t.duration,
            or_none(t.track_number),
            or_none(u32::from(t.disc_number)),
            or_none(t.artist_id),
            or_none(t.remixer_id),
            or_none(t.original_artist_id),
            or_none(t.composer_id),
            or_none(t.album_id),
            or_none(t.genre_id),
            or_none(t.label_id),
            or_none(t.key_id),
            or_none(u32::from(t.color_id)),
            text_or_none(t.comment()),
            t.rating,
            or_none(u32::from(t.year)),
            text_or_none(t.release_date()),
            text_or_none(t.date_added()),
            t.file_path(),
            filename,
            t.file_size,
            file_type(t.file_path()),
            t.bitrate,
            or_none(u32::from(t.sample_depth)),
            t.sample_rate,
            text_or_none(t.analyze_path()),
            (!t.analyze_path().is_empty()).then_some(ANALYSED_BITS),
            CONTENT_LINK,
            or_none(t.artwork_id),
        ])?;
    }
    Ok(())
}

/// The plain (unencrypted) database for `lib`, built in a file under `work`.
pub fn build_plain(lib: &Library, created: &str, work: &Path) -> Result<Vec<u8>> {
    let path = work.join(DB_NAME);
    std::fs::write(&path, sqlcipher::blank_database()).map_err(crate::io_error(&path))?;
    {
        let mut conn = Connection::open(&path)?;
        conn.execute_batch("PRAGMA journal_mode = DELETE")?;
        let tx = conn.transaction()?;
        for statement in SCHEMA {
            tx.execute_batch(statement)?;
        }
        write_rows(&tx, lib, created)?;
        tx.commit()?;
    }
    std::fs::read(&path).map_err(crate::io_error(&path))
}

/// Writes so far, so each gets a work folder of its own even in the same instant: the clock
/// alone can repeat.
static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Writes `lib` as a fresh, encrypted `exportLibrary.db` at `out`, replacing it in one step.
pub fn write(lib: &Library, out: &Path, created: &str) -> Result<()> {
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(crate::io_error(parent))?;
    }
    for stale in ["-wal", "-shm"] {
        let mut name = out.file_name().unwrap_or_default().to_os_string();
        name.push(stale);
        let _ = std::fs::remove_file(out.with_file_name(name));
    }
    let work = std::env::temp_dir().join(format!(
        "onelibrary-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
        WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&work).map_err(crate::io_error(&work))?;
    let built = build_plain(lib, created, &work);
    let _ = std::fs::remove_dir_all(&work);
    let encrypted = sqlcipher::encrypt(&built?, PASSPHRASE)?;
    crate::write_atomic(out, &encrypted)
}

/// The `OneLibrary` twin of a finished `export.pdb`, on the key at `dest`. Artwork ids are
/// the same in both; each names its own copy of the picture.
pub fn write_from_pdb(dest: &Path, pdb: &Path, out: &Path, created: &str) -> Result<()> {
    let lib = read_pdb(&Database::from_file(pdb)?);
    let images = lib
        .images
        .iter()
        .map(|(id, path)| (*id, crate::artwork::one_library_path(dest, path)))
        .collect();
    write(&Library { images, ..lib }, out, created)
}

#[cfg(test)]
#[path = "onelibrary_tests.rs"]
mod tests;
