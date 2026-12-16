//! A track's cover as the library keeps it: a small JPEG, stored once per picture and shared
//! by every track that shows it. The pictures themselves come from [`crate::covers`].
//!
//! What this relies on, in our words:
//! - An `AlbumArt` row stands for one picture; tracks point at it through `albumArtId`, and
//!   row 1 (empty hash, no picture) means "no cover".
//! - From layout 3 on with Engine DJ 4.5, the row's `hash` is a 20-byte binary value and the
//!   picture is the file `Artwork/<that value in unpadded URL-safe base64>.jpg` beside the
//!   database folder. Players look the file up by that value; they do not check how it was
//!   worked out, so we take the SHA-1 of the tag's picture as it is.
//! - The picture also goes into `albumArt`, which readers prefer when it is there.
//! - Covers are kept at most 256 pixels on their longer side.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::LIBRARY_DIR;
use crate::covers::{Art, Hash, remove_cover_file};
use crate::{Result, io_error};

/// The folder of cover files, beside the database's folder.
pub const ARTWORK_DIR: &str = "Artwork";
/// The row every track without a cover points at.
pub const NO_ART: i64 = 1;

/// The cover file's name for `hash`.
pub fn file_name(hash: &Hash) -> String {
    format!("{}.jpg", URL_SAFE_NO_PAD.encode(hash))
}

fn folder(dest: &Path) -> PathBuf {
    dest.join(LIBRARY_DIR).join(ARTWORK_DIR)
}

/// Writes each cover's file into the library's `Artwork` folder on the key at `dest`,
/// leaving one already there as it is.
pub fn write_files(dest: &Path, arts: &[Art]) -> Result<()> {
    if arts.is_empty() {
        return Ok(());
    }
    let dir = folder(dest);
    std::fs::create_dir_all(&dir).map_err(io_error(&dir))?;
    for a in arts {
        let file = dir.join(file_name(&a.hash));
        if !file.is_file() {
            std::fs::write(&file, &a.jpeg).map_err(io_error(&file))?;
        }
    }
    Ok(())
}

/// Deletes the files of the covers known by `hashes`, whose rows are gone; what went wrong.
pub fn remove_files(dest: &Path, hashes: &[Hash]) -> Vec<String> {
    let dir = folder(dest);
    hashes
        .iter()
        .filter_map(|h| remove_cover_file(dest, &dir, Path::new(&file_name(h))).err())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::covers::hash_of;

    #[test]
    fn file_names_are_the_hash_in_url_safe_base64() {
        let name = file_name(&[0xFF; 20]);
        assert_eq!(name, "__________________________8.jpg");
        assert_eq!(name.len(), 27 + 4);
        assert_eq!(hash_of(b"abc")[..4], [0xA9, 0x99, 0x3E, 0x36]);
    }
}
