//! The blank `export.pdb` an export builds on:
//! the one kept in the app's folder when it is still blank, else a blank one a stick
//! holds, else one generated. Only an empty database will do: seeding from a populated
//! one would carry its tracks onto every key.

use std::path::{Path, PathBuf};

use crate::manifest::DB_DIR;
use crate::pdb::read::Database;
use crate::pdb::seed;

pub const SEED_NAME: &str = "export-seed.pdb";
/// Where removable volumes are mounted.
const VOLUME_ROOTS: [&str; 3] = ["/Volumes", "/media", "/mnt"];

/// The database at `pdb` reads and lists no track and no artwork.
pub fn seed_is_blank(pdb: &Path) -> bool {
    Database::from_file(pdb).is_ok_and(|db| db.tracks.is_empty() && db.artwork.is_empty())
}

/// Every blank `export.pdb` on a mounted volume. Read only.
pub fn scan_for_seed() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in VOLUME_ROOTS {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for vol in entries.flatten() {
            let pdb = vol.path().join(DB_DIR).join("export.pdb");
            if pdb.is_file() && seed_is_blank(&pdb) {
                found.push(pdb);
            }
        }
    }
    found
}

/// The blank database's bytes, kept as `<cache_dir>/export-seed.pdb`.
pub fn find_seed(cache_dir: &Path) -> crate::Result<Vec<u8>> {
    find_seed_among(cache_dir, &scan_for_seed())
}

/// [`find_seed`] with the volumes' blanks given.
pub fn find_seed_among(cache_dir: &Path, on_volumes: &[PathBuf]) -> crate::Result<Vec<u8>> {
    let cached = cache_dir.join(SEED_NAME);
    if cached.is_file() {
        if seed_is_blank(&cached) {
            return std::fs::read(&cached).map_err(crate::io_error(&cached));
        }
        log::warn!("cached seed {} is not blank: discarding", cached.display());
        let _ = std::fs::remove_file(&cached);
    }
    std::fs::create_dir_all(cache_dir).map_err(crate::io_error(cache_dir))?;
    for found in on_volumes {
        match std::fs::read(found) {
            Ok(bytes) => {
                crate::write_atomic(&cached, &bytes)?;
                log::info!("cached a blank export.pdb seed from {}", found.display());
                return Ok(bytes);
            }
            Err(e) => log::warn!("could not cache seed from {}: {e}", found.display()),
        }
    }
    let bytes = seed::build();
    crate::write_atomic(&cached, &bytes)?;
    if !seed_is_blank(&cached) {
        let _ = std::fs::remove_file(&cached);
        return Err(crate::format_error(
            "the generated seed did not read back as blank",
        ));
    }
    log::info!(
        "no blank export.pdb found: generated one at {}",
        cached.display()
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdb::edit::{Editor, TrackFields};

    #[test]
    fn only_a_blank_database_seeds() {
        let dir = tempfile::tempdir().expect("dir");
        let full = dir.path().join("full.pdb");
        let mut ed = Editor::new(seed::build()).expect("seed");
        ed.add_track(&TrackFields {
            title: "x".into(),
            file_path: "/Contents/x.mp3".into(),
            ..TrackFields::default()
        })
        .expect("row");
        std::fs::write(&full, ed.into_bytes()).expect("write");
        assert!(!seed_is_blank(&full));
        let cache = dir.path().join("cache");
        std::fs::create_dir(&cache).expect("dir");
        std::fs::copy(&full, cache.join(SEED_NAME)).expect("poison");
        let bytes = find_seed_among(&cache, &[]).expect("seed");
        assert_eq!(bytes, seed::build());
        assert!(seed_is_blank(&cache.join(SEED_NAME)));
    }
}
