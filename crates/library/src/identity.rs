//! A track's identity across devices, without ever writing to its file.
//!
//! The identity is the hash of the file's audio only (`audio_hash`), so
//! that tag edits, in Fades or in any other program, leave it as it is, and
//! two copies of the same audio with different tags have the same one.
//!
//! Earlier versions had two other kinds, which are still honoured:
//!
//! - an identity written into the file's tags, a random UUID (32 lowercase
//!   hex characters) in a hidden field named `FADES_UID` (`ID3v2` `TXXX`,
//!   a Vorbis comment, or the MP4 free-form atom `----:com.fades:FADES_UID`).
//!   It is read and kept as the track's identity; it is never written now;
//! - the hash of all the file's bytes, stored in the library (and on other
//!   devices) before the audio hash existed. It stays the track's identity
//!   while the file is unchanged; once the file was written to, the track
//!   goes by its audio hash and the old identity is kept as an alias
//!   (`uid_aliases`), so a device that still lists it is answered.

use std::path::Path;

use lofty::file::{AudioFile, FileType};
use lofty::flac::FlacFile;
use lofty::id3::v2::{Frame, Id3v2Tag};
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::WavFile;
use lofty::mp4::{AtomData, AtomIdent, Ilst, Mp4File};
use lofty::mpeg::MpegFile;
use lofty::ogg::tag::VorbisComments;
use lofty::ogg::{OpusFile, VorbisFile};
use rusqlite::{Connection, OptionalExtension as _};

use crate::tags::parse_options;
use crate::{Library, Result};

/// The name of the hidden field earlier versions wrote.
pub const UID_FIELD: &str = "FADES_UID";
/// The `mean` part of the MP4 free-form atom.
const MP4_MEAN: &str = "com.fades";

/// Whether `uid` has the shape of an identity read from a file: 32 hex digits.
pub fn is_burned_shape(uid: &str) -> bool {
    uid.len() == 32 && uid.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS uid_aliases (
             old_uid TEXT NOT NULL,
             track_id INTEGER NOT NULL,
             PRIMARY KEY (old_uid, track_id)
         );
         CREATE INDEX IF NOT EXISTS uid_aliases_track ON uid_aliases(track_id);",
    )?;
    Ok(())
}

/// The identity an earlier version wrote into the tags of the file at
/// `path`, if it has a valid one. Reads the tags only.
pub fn tag_uid_of(path: &Path) -> Option<String> {
    let kind = file_type(path)?;
    let uid = match kind {
        FileType::Mpeg => read_with(path, |f: &MpegFile| f.id3v2().and_then(id3_uid)),
        FileType::Wav => read_with(path, |f: &WavFile| f.id3v2().and_then(id3_uid)),
        FileType::Aiff => read_with(path, |f: &AiffFile| f.id3v2().and_then(id3_uid)),
        FileType::Flac => read_with(path, |f: &FlacFile| {
            f.vorbis_comments().and_then(vorbis_uid)
        }),
        FileType::Vorbis => read_with(path, |f: &VorbisFile| vorbis_uid(f.vorbis_comments())),
        FileType::Opus => read_with(path, |f: &OpusFile| vorbis_uid(f.vorbis_comments())),
        FileType::Mp4 => read_with(path, |f: &Mp4File| f.ilst().and_then(mp4_uid)),
        _ => None,
    }
    .flatten()?;
    Some(uid).filter(|uid| is_burned_shape(uid))
}

fn file_type(path: &Path) -> Option<FileType> {
    lofty::probe::Probe::open(path)
        .ok()?
        .guess_file_type()
        .ok()?
        .file_type()
}

fn read_with<F: AudioFile, T>(path: &Path, get: impl FnOnce(&F) -> T) -> Option<T> {
    let mut file = std::fs::File::open(path).ok()?;
    let audio = F::read_from(&mut file, parse_options().read_properties(false)).ok()?;
    Some(get(&audio))
}

fn id3_uid(tag: &Id3v2Tag) -> Option<String> {
    tag.into_iter().find_map(|frame| match frame {
        Frame::UserText(f) if f.description == UID_FIELD => Some(f.content.trim().to_owned()),
        _ => None,
    })
}

fn vorbis_uid(tag: &VorbisComments) -> Option<String> {
    tag.get(UID_FIELD).map(|s| s.trim().to_owned())
}

fn mp4_ident() -> AtomIdent<'static> {
    AtomIdent::Freeform {
        mean: std::borrow::Cow::Borrowed(MP4_MEAN),
        name: std::borrow::Cow::Borrowed(UID_FIELD),
    }
}

fn mp4_uid(tag: &Ilst) -> Option<String> {
    tag.get(&mp4_ident())?.data().find_map(|d| match d {
        AtomData::UTF8(text) | AtomData::UTF16(text) => Some(text.trim().to_owned()),
        _ => None,
    })
}

impl Library {
    /// The identity a file asked for under `uid` now answers to: `uid` is an
    /// old identity of a track that goes by another one since.
    pub(crate) fn is_replaced_uid(&self, uid: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM uid_aliases WHERE old_uid = ?1 LIMIT 1",
                [uid],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }
}

#[cfg(test)]
mod tests;
