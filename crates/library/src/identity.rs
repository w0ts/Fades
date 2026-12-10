//! A track's identity burned into the file's own tags.
//!
//! The identity used to be a hash of the audio file's bytes, which goes stale
//! the moment a tag is written. A burned identity is a random UUID (version 4,
//! 32 lowercase hex characters) written once into a hidden field named
//! `FADES_UID` and read back from there, so it survives every later tag edit
//! and travels with the file:
//!
//! - `ID3v2` (mp3, wav, aiff): a `TXXX` frame described `FADES_UID`;
//! - Vorbis comments (flac, ogg, opus): the comment `FADES_UID`;
//! - MP4 (m4a, aac, alac): the free-form atom `----:com.fades:FADES_UID`.
//!
//! Formats that cannot be written, files that are read-only and drives that
//! are away keep the content-hash identity (`Library::track_uid`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use lofty::TextEncoding;
use lofty::file::{AudioFile, FileType};
use lofty::flac::FlacFile;
use lofty::id3::v2::{ExtendedTextFrame, Frame, FrameId, Id3v2Tag};
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::WavFile;
use lofty::mp4::{Atom, AtomData, AtomIdent, Ilst, Mp4File};
use lofty::mpeg::MpegFile;
use lofty::ogg::tag::VorbisComments;
use lofty::ogg::{OpusFile, VorbisFile};
use rand::RngCore as _;
use rusqlite::{Connection, OptionalExtension as _, params};

use crate::tags::{edit, parse_options};
use crate::{Library, Result, drives};

/// The name of the hidden field.
pub const UID_FIELD: &str = "FADES_UID";
/// The `mean` part of the MP4 free-form atom.
const MP4_MEAN: &str = "com.fades";

/// What `Library::burn_uid` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BurnOutcome {
    /// The identity (given here) was written into the file and is now the
    /// track's.
    Burned(String),
    /// The file already carried an identity, which is now the track's.
    AlreadyHad,
    /// The file cannot be written to (a format without a writer, read-only,
    /// not there): the content-hash identity stays, and it is not tried again.
    Unsupported,
    /// The write did not work this time (the original is untouched); worth
    /// trying again later.
    Failed(String),
}

/// Whether `uid` has the shape of an identity read from a file: 32 hex digits.
pub fn is_burned_shape(uid: &str) -> bool {
    uid.len() == 32 && uid.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A new random identity: UUID version 4, as 32 lowercase hex characters.
pub fn new_uid() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes
        .iter()
        .flat_map(|b| [b >> 4, b & 0x0f])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect()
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

/// The identity carried in the tags of the file at `path`, if it has a valid
/// one. Reads the tags only.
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

fn txxx() -> FrameId<'static> {
    FrameId::Valid(std::borrow::Cow::Borrowed("TXXX"))
}

fn id3_uid(tag: &Id3v2Tag) -> Option<String> {
    tag.into_iter().find_map(|frame| match frame {
        Frame::UserText(f) if f.description == UID_FIELD => Some(f.content.trim().to_owned()),
        _ => None,
    })
}

fn id3_with_uid(mut tag: Id3v2Tag, uid: &str) -> Id3v2Tag {
    let others: Vec<Frame<'static>> = tag
        .remove(&txxx())
        .filter(|frame| !matches!(frame, Frame::UserText(f) if f.description == UID_FIELD))
        .collect();
    for frame in others {
        tag.insert(frame);
    }
    tag.insert(Frame::UserText(ExtendedTextFrame::new(
        TextEncoding::Latin1,
        UID_FIELD,
        uid.to_owned(),
    )));
    tag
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

/// Writes `uid` into the tags of `path`, in place (the caller makes it safe).
/// `None` for a format with no writer here.
fn write_uid(path: &Path, kind: FileType, uid: &str) -> Option<std::result::Result<(), String>> {
    Some(match kind {
        FileType::Mpeg => edit::<MpegFile>(path, |f| {
            let tag = id3_with_uid(f.remove_id3v2().unwrap_or_default(), uid);
            f.set_id3v2(tag);
        }),
        FileType::Wav => edit::<WavFile>(path, |f| {
            let tag = id3_with_uid(f.remove_id3v2().unwrap_or_default(), uid);
            f.set_id3v2(tag);
        }),
        FileType::Aiff => edit::<AiffFile>(path, |f| {
            let tag = id3_with_uid(f.remove_id3v2().unwrap_or_default(), uid);
            f.set_id3v2(tag);
        }),
        FileType::Flac => edit::<FlacFile>(path, |f| {
            let mut tag = f.remove_vorbis_comments().unwrap_or_default();
            tag.insert(UID_FIELD.to_owned(), uid.to_owned());
            f.set_vorbis_comments(tag);
        }),
        FileType::Vorbis => edit::<VorbisFile>(path, |f| {
            f.vorbis_comments_mut()
                .insert(UID_FIELD.to_owned(), uid.to_owned());
        }),
        FileType::Opus => edit::<OpusFile>(path, |f| {
            f.vorbis_comments_mut()
                .insert(UID_FIELD.to_owned(), uid.to_owned());
        }),
        FileType::Mp4 => edit::<Mp4File>(path, |f| {
            let mut tag = f.remove_ilst().unwrap_or_default();
            tag.insert(Atom::new(mp4_ident(), AtomData::UTF8(uid.to_owned())));
            f.set_ilst(tag);
        }),
        _ => return None,
    })
}

/// Why a file was not burned.
#[derive(Debug)]
enum Refused {
    Unsupported,
    Failed(String),
}

fn failed(what: &str, e: impl std::fmt::Display) -> Refused {
    Refused::Failed(format!("{what}: {e}"))
}

/// The audio's length as the tag reader sees it, to check a copy still holds
/// the same audio.
fn audio_length(path: &Path) -> Option<std::time::Duration> {
    let tagged = lofty::probe::Probe::open(path)
        .ok()?
        .options(parse_options())
        .read()
        .ok()?;
    Some(tagged.properties().duration())
}

static TEMP_COUNT: AtomicU32 = AtomicU32::new(0);

/// A hidden name next to `path`, with its extension (the tag reader tells
/// formats apart by it first).
fn temp_beside(path: &Path) -> PathBuf {
    let n = TEMP_COUNT.fetch_add(1, Ordering::Relaxed);
    let ext = path
        .extension()
        .map_or_default(|e| format!(".{}", e.to_string_lossy()));
    path.with_file_name(format!(".fades-burn-{}-{n}{ext}", std::process::id()))
}

/// Writes `uid` into the file at `path` without ever leaving it half
/// written: a copy beside it is written, checked by reading it back and
/// given the original's permissions and modification time, then renamed
/// over the original. Any failure removes the copy and leaves the original
/// as it was. A file written by someone else while the copy was being made
/// is not replaced (the copy would lose that write).
fn burn_file(path: &Path, uid: &str) -> std::result::Result<(), Refused> {
    let before = std::fs::metadata(path).map_err(|e| failed("cannot read the file", e))?;
    if !before.is_file() || before.permissions().readonly() {
        return Err(Refused::Unsupported);
    }
    let kind = file_type(path).ok_or(Refused::Unsupported)?;
    if !write_uid_supported(kind) {
        return Err(Refused::Unsupported);
    }
    let copy = temp_beside(path);
    let result = burn_through(path, &copy, kind, uid, &before);
    if result.is_err() {
        let _ = std::fs::remove_file(&copy);
    }
    result
}

fn write_uid_supported(kind: FileType) -> bool {
    matches!(
        kind,
        FileType::Mpeg
            | FileType::Wav
            | FileType::Aiff
            | FileType::Flac
            | FileType::Vorbis
            | FileType::Opus
            | FileType::Mp4
    )
}

fn burn_through(
    path: &Path,
    copy: &Path,
    kind: FileType,
    uid: &str,
    before: &std::fs::Metadata,
) -> std::result::Result<(), Refused> {
    // A file the tag reader cannot make sense of is not one to write to.
    let original_length = audio_length(path).ok_or(Refused::Unsupported)?;
    std::fs::copy(path, copy).map_err(|e| failed("cannot make a copy beside the file", e))?;
    match write_uid(copy, kind, uid) {
        Some(Ok(())) => {}
        Some(Err(e)) => return Err(failed("the tags could not be written", e)),
        None => return Err(Refused::Unsupported),
    }
    if tag_uid_of(copy).as_deref() != Some(uid) {
        return Err(Refused::Failed("the identity did not read back".into()));
    }
    if audio_length(copy) != Some(original_length) {
        return Err(Refused::Failed("the audio changed in the copy".into()));
    }
    let modified = before
        .modified()
        .map_err(|e| failed("no modification time", e))?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(copy)
        .and_then(|f| f.set_modified(modified))
        .map_err(|e| failed("cannot keep the modification time", e))?;
    let now = std::fs::metadata(path).map_err(|e| failed("cannot read the file", e))?;
    if now.len() != before.len() || now.modified().ok() != Some(modified) {
        return Err(Refused::Failed("the file changed meanwhile".into()));
    }
    std::fs::rename(copy, path).map_err(|e| failed("cannot replace the file", e))
}

impl Library {
    /// Burns the track's identity into its file (see the module). A track
    /// whose file already carries one takes it; otherwise a new one is
    /// written, and replaces the track's content-hash identity, which stays
    /// as an alias (`track_by_uid`, `audio_file_of`) so that a device that
    /// still lists it is answered.
    pub fn burn_uid(&mut self, id: i64) -> Result<BurnOutcome> {
        let row: Option<(String, Option<String>)> = self
            .conn
            .query_row("SELECT path, uid FROM tracks WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let Some((path, uid)) = row else {
            return Ok(BurnOutcome::Unsupported);
        };
        let file = PathBuf::from(drives::file_part(&path));
        if !file.is_file() {
            return Ok(BurnOutcome::Unsupported);
        }
        if let Some(found) = tag_uid_of(&file) {
            self.take_burned_uid(id, uid.as_deref(), &found)?;
            return Ok(BurnOutcome::AlreadyHad);
        }
        let fresh = new_uid();
        match burn_file(&file, &fresh) {
            Ok(()) => {
                self.take_burned_uid(id, uid.as_deref(), &fresh)?;
                self.update_from_file(id)?;
                Ok(BurnOutcome::Burned(fresh))
            }
            Err(Refused::Unsupported) => {
                self.conn
                    .execute("UPDATE tracks SET uid_burn = 'skip' WHERE id = ?1", [id])?;
                Ok(BurnOutcome::Unsupported)
            }
            Err(Refused::Failed(reason)) => {
                log::debug!("uid: not burned into {}: {reason}", file.display());
                Ok(BurnOutcome::Failed(reason))
            }
        }
    }

    /// Makes `uid` (the one in the file) the track's identity, keeping the
    /// old one as an alias.
    fn take_burned_uid(&mut self, id: i64, old: Option<&str>, uid: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        if let Some(old) = old.filter(|old| *old != uid) {
            tx.execute(
                "INSERT OR IGNORE INTO uid_aliases (old_uid, track_id) VALUES (?1, ?2)",
                params![old, id],
            )?;
        }
        tx.execute(
            "UPDATE tracks SET uid = ?2, uid_burn = 'burned' WHERE id = ?1",
            params![id, uid],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The tracks after `after` whose identity has not been burned into the
    /// file, nor found impossible to: the burn pass's work, in order.
    pub fn tracks_to_burn(&self, after: i64, limit: usize) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM tracks WHERE id > ?1 AND uid_burn IS NULL ORDER BY id LIMIT ?2",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let ids = stmt.query_map(params![after, limit], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// The identity a file asked for under `uid` now answers to: `uid` is an
    /// old (content-hash) identity of a track that has a burned one since.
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
