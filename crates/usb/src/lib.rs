//! The USB export for DJ players: the audio copied under `Contents/`, the `PIONEER` database
//! (`export.pdb` and its `OneLibrary` twin `exportLibrary.db`), each track's analysis files
//! (`ANLZ0000.DAT`/`.EXT`/`.2EX`), the covers, the player-settings files, our record of what is on the
//! key, plain `.m3u8` playlists, and the NML collection and playlists.
//!
//! Everything here is pure or works on paths it is given; the app's page decides where.

pub mod anlz;
pub mod anlz_path;
pub mod artwork;
pub mod covers;
pub mod cue_types;
pub mod drive_file;
pub mod engine;
pub mod existing;
pub mod export;
pub mod header;
pub mod job;
pub mod key_files;
#[cfg(test)]
mod key_fixture;
pub mod key_guest;
pub mod key_read;
pub mod m3u;
pub mod manifest;
pub mod names;
pub mod nml_out;
pub mod onelibrary;
pub mod orphans;
pub mod own_match;
pub mod pdb;
pub mod plan;
pub mod pool;
pub mod seed_file;
pub mod settings_files;
pub mod sqlcipher;
pub mod summary;
pub mod track;
pub mod waveform;
pub mod waveform_cache;

use std::path::{Path, PathBuf};

/// What can go wrong writing a key.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{0}")]
    Format(String),
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// An I/O error on `path`.
pub fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_owned(),
        source,
    }
}

/// A value the format cannot hold.
pub fn format_error(text: impl Into<String>) -> Error {
    Error::Format(text.into())
}

/// Writes `data` to a sibling of `path`, flushes it, and moves it over `path` in one step
///: a reader sees the old file or the new one, never half.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    let part = path.with_file_name(name);
    let attempt = (|| -> std::io::Result<()> {
        let _ = std::fs::remove_file(&part);
        let mut file = std::fs::File::create(&part)?;
        std::io::Write::write_all(&mut file, data)?;
        file.sync_all()?;
        std::fs::rename(&part, path)
    })();
    if let Err(e) = attempt {
        let _ = std::fs::remove_file(&part);
        return Err(io_error(path)(e));
    }
    Ok(())
}

/// [`write_atomic`], unless `path` already holds `data`; true if written. A re-export mostly
/// writes what the key already has, and leaving those files alone spares the key the writes.
pub fn write_atomic_if_changed(path: &Path, data: &[u8]) -> Result<bool> {
    if std::fs::read(path).is_ok_and(|old| old == data) {
        return Ok(false);
    }
    write_atomic(path, data)?;
    Ok(true)
}
