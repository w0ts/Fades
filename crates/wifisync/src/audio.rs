//! Stage 2: the audio files of chosen playlists, pulled from the desktop.
//!
//! The tablet asks by track identity (`uid`), never by path; the desktop
//! looks the identity up in its own library, so only files of the library
//! can be asked for. A file crosses in raw blobs of at most [`CHUNK`] bytes
//! and is never held whole in memory. The receiver keeps a `<uid>.part`
//! file: a cut transfer, a stop or a closed app goes on from its length.
//! A file is accepted only when the SHA-256 of the whole file (which the
//! desktop sends last) and the track's own identity hash both match what
//! arrived.
//!
//! This module holds what both ends and the tests use; the desktop's side
//! is `server::serve_file`, the tablet's `Client::fetch_audio`.

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fades_library::storage::{Hasher as UidHasher, hash_text};
use sha2::{Digest, Sha256};

use crate::client::{Peer, Session, refusal};
use crate::hex;
use crate::wire::{AUDIO_VERSION, Incoming, Message, read_incoming, write_message};
use crate::{Client, Error, Result};

/// The most a blob carries: 1 MiB, far under the 8 MiB frame cap, so memory
/// stays small and progress moves often.
pub const CHUNK: usize = 1024 * 1024;
const MAX_UID_LEN: usize = 64;
const MAX_EXT_LEN: usize = 8;

/// An identity that can be asked for and used in a file name: letters and
/// digits only, so it can never reach outside a folder.
pub fn valid_uid(uid: &str) -> bool {
    !uid.is_empty() && uid.len() <= MAX_UID_LEN && uid.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A file extension a receiver may use: lower case letters and digits, 1 to
/// 8 of them; anything else gives an empty text.
pub fn safe_ext(ext: &str) -> String {
    let lower = ext.to_ascii_lowercase();
    if (1..=MAX_EXT_LEN).contains(&lower.len()) && lower.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        lower
    } else {
        String::new()
    }
}

/// The extension of a path as it is sent.
pub(crate) fn ext_of(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map_or_else(String::new, safe_ext)
}

/// Walks a file of `size` bytes: everything is hashed (SHA-256), the part
/// from `offset` on is handed to `give` in pieces of at most [`CHUNK`].
/// Gives the whole file's hash as hex. A file that ends early is an error.
pub(crate) fn stream_hashed(
    file: &mut impl Read,
    size: u64,
    offset: u64,
    mut give: impl FnMut(&[u8]) -> Result<()>,
) -> Result<String> {
    let mut sha = Sha256::new();
    let mut buffer = vec![0u8; CHUNK];
    let mut at = 0u64;
    while at < size {
        let room = (size - at).min(CHUNK as u64);
        // The prefix is read in pieces that end at the offset, so the first
        // piece that is given starts exactly there.
        let want = if at < offset {
            room.min(offset - at)
        } else {
            room
        };
        let want = usize::try_from(want).unwrap_or(CHUNK);
        let got = match file.read(&mut buffer[..want]) {
            Ok(0) => return Err(Error::Protocol("the file is shorter than it was".into())),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        sha.update(&buffer[..got]);
        if at >= offset {
            give(&buffer[..got])?;
        }
        at += got as u64;
    }
    Ok(hex::encode(&sha.finalize()))
}

/// A track to bring over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub uid: String,
    /// What the track's size is thought to be (bytes; 0 when unknown): only
    /// for the progress bar.
    pub size: u64,
    /// What to call it on the screen.
    pub label: String,
}

/// How far a transfer is, told after every chunk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioProgress {
    /// The file being brought over, from 0.
    pub index: usize,
    pub files: usize,
    pub label: String,
    /// Bytes of this file in place (resumed ones included) and its size.
    pub file_bytes: u64,
    pub file_size: u64,
    /// Bytes of all files brought over so far, and the sum of the sizes asked.
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// The connection in use (1 until one is cut).
    pub attempt: u32,
}

type AudioCallback = Arc<dyn Fn(&AudioProgress) + Send + Sync>;

/// What a transfer tells its caller: it runs on the transferring thread, so
/// it must be quick.
#[derive(Clone, Default)]
pub struct AudioProgressFn(Option<AudioCallback>);

impl AudioProgressFn {
    pub fn new(f: impl Fn(&AudioProgress) + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(f)))
    }

    fn tell(&self, progress: &AudioProgress) {
        if let Some(f) = &self.0 {
            f(progress);
        }
    }
}

impl std::fmt::Debug for AudioProgressFn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AudioProgressFn(..)")
    }
}

/// Where the files go once they are verified.
pub trait AudioSink {
    /// This track is here already (asked before each file): skip it.
    fn have(&mut self, uid: &str) -> bool;
    /// A verified file is at `path`: take it (move it, add it to the
    /// library). An error is reported for that track and the transfer goes on.
    fn accept(&mut self, wanted: &Wanted, path: &Path) -> std::io::Result<()>;
}

#[derive(Debug, Clone)]
pub struct AudioOptions {
    /// Reconnections, in a row without a byte arriving, before giving up.
    pub retries: u32,
    pub retry_delay: Duration,
    pub progress: AudioProgressFn,
}

impl Default for AudioOptions {
    fn default() -> Self {
        Self {
            retries: 5,
            retry_delay: Duration::from_millis(500),
            progress: AudioProgressFn::default(),
        }
    }
}

/// A track that did not come, and why (plain words for the screen).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub uid: String,
    pub label: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioReport {
    pub received: usize,
    /// Tracks the sink already had.
    pub skipped: usize,
    pub failed: Vec<Failed>,
    /// Bytes that crossed the network in this run (a resumed file counts
    /// only what was missing).
    pub bytes: u64,
    /// Connections used.
    pub attempts: u32,
}

/// The file a transfer in progress is written to.
pub fn partial_path(dir: &Path, uid: &str) -> PathBuf {
    dir.join(format!("{uid}.part"))
}

/// A partial file being written, with the hashes of what it holds so far.
struct Receiving {
    file: File,
    sha: Sha256,
    uid: UidHasher,
    len: u64,
}

impl Receiving {
    /// Opens (or makes) the partial file at `path`; what it holds is hashed,
    /// so the transfer goes on from its length.
    fn open(path: &Path) -> Result<Self> {
        let mut sha = Sha256::new();
        let mut uid = UidHasher::new();
        let mut len = 0u64;
        if let Ok(mut old) = File::open(path) {
            let mut buffer = vec![0u8; CHUNK];
            loop {
                match old.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        sha.update(&buffer[..n]);
                        uid.update(&buffer[..n]);
                        len += n as u64;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e.into()),
                }
            }
        }
        let file = OpenOptions::new().append(true).create(true).open(path)?;
        Ok(Self {
            file,
            sha,
            uid,
            len,
        })
    }

    /// Throws what is held away: the transfer starts from byte 0.
    fn restart(&mut self) -> Result<()> {
        self.file.set_len(0)?;
        self.sha = Sha256::new();
        self.uid = UidHasher::new();
        self.len = 0;
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> Result<()> {
        use std::io::Write as _;
        self.file.write_all(data)?;
        self.sha.update(data);
        self.uid.update(data);
        self.len += data.len() as u64;
        Ok(())
    }
}

/// How one file ended, when no error cut the connection.
enum Fetched {
    Done {
        path: PathBuf,
        size: u64,
    },
    /// The desktop does not have it (or will not give it).
    Missing,
    /// What arrived does not match. `clean` says the partial copy was the
    /// suspect (it was resumed): a new try from byte 0 is worth it.
    Mismatch {
        clean: bool,
        reason: &'static str,
    },
}

/// What the loop knows between files.
struct Tally {
    done_bytes: u64,
    total: u64,
    files: usize,
    attempt: u32,
}

impl Client {
    /// Brings the audio of `wanted` over from `peer` into `dir`, one file
    /// at a time, each verified before `sink` is given it. A cut connection
    /// is reconnected and the file goes on from its `<uid>.part`; a stop
    /// ends it at the next chunk and keeps the partial files. The desktop
    /// must be pinned (`pair` first).
    pub fn fetch_audio(
        &self,
        peer: &Peer,
        wanted: &[Wanted],
        dir: &Path,
        sink: &mut dyn AudioSink,
        options: &AudioOptions,
    ) -> Result<AudioReport> {
        if !self.pins().contains(&peer.fingerprint) {
            return Err(Error::Unpaired);
        }
        std::fs::create_dir_all(dir)?;
        let mut report = AudioReport::default();
        let mut tally = Tally {
            done_bytes: 0,
            total: wanted.iter().map(|w| w.size).sum(),
            files: wanted.len(),
            attempt: 0,
        };
        let mut session: Option<Session> = None;
        let mut stalls = 0u32;
        let mut clean_tried = false;
        let mut index = 0;
        while index < wanted.len() {
            let item = &wanted[index];
            if self.stop_flag().is_stopped() {
                return Err(Error::Stopped);
            }
            if sink.have(&item.uid) {
                report.skipped += 1;
                tally.total = tally.total.saturating_sub(item.size);
                index += 1;
                continue;
            }
            if session.is_none() {
                let opened = self.open(&peer.host, peer.port, peer.fingerprint)?;
                if opened.version < AUDIO_VERSION {
                    return Err(Error::Refused(
                        "this computer's Fades is too old to send audio".into(),
                    ));
                }
                tally.attempt += 1;
                report.attempts = tally.attempt;
                session = Some(opened);
            }
            let Some(live) = session.as_mut() else {
                continue;
            };
            let before = report.bytes;
            let outcome = fetch_one(live, item, index, dir, &tally, options, &mut report.bytes);
            if report.bytes > before {
                stalls = 0;
            }
            match outcome {
                Ok(Fetched::Done { path, size }) => {
                    clean_tried = false;
                    tally.done_bytes += size;
                    match sink.accept(item, &path) {
                        Ok(()) => report.received += 1,
                        Err(e) if e.kind() == std::io::ErrorKind::StorageFull => {
                            return Err(Error::StorageFull);
                        }
                        Err(e) => report
                            .failed
                            .push(failed(item, &format!("cannot keep it: {e}"))),
                    }
                    index += 1;
                }
                Ok(Fetched::Missing) => {
                    report.failed.push(failed(
                        item,
                        "the computer does not have this file any more",
                    ));
                    index += 1;
                }
                Ok(Fetched::Mismatch { clean, reason }) => {
                    if clean && !clean_tried {
                        clean_tried = true;
                    } else {
                        clean_tried = false;
                        report.failed.push(failed(item, reason));
                        index += 1;
                    }
                }
                Err(e) if e.is_retryable() && stalls < options.retries => {
                    log::info!("wifisync: audio connection lost ({e}), resuming");
                    stalls += 1;
                    session = None;
                    self.wait(options.retry_delay)?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(report)
    }
}

fn failed(item: &Wanted, reason: &str) -> Failed {
    Failed {
        uid: item.uid.clone(),
        label: item.label.clone(),
        reason: reason.to_owned(),
    }
}

/// Fetches one file over the open session, to `dir/<uid>.part` and, once
/// verified, `dir/<uid>.<ext>`.
fn fetch_one(
    session: &mut Session,
    item: &Wanted,
    index: usize,
    dir: &Path,
    tally: &Tally,
    options: &AudioOptions,
    crossed: &mut u64,
) -> Result<Fetched> {
    if !valid_uid(&item.uid) {
        return Ok(Fetched::Missing);
    }
    let part = partial_path(dir, &item.uid);
    let mut rx = Receiving::open(&part)?;
    let resumed = rx.len > 0;
    write_message(
        &mut session.io,
        &Message::File {
            uid: item.uid.clone(),
            offset: rx.len,
        },
    )?;
    let (size, offset, ext) = match read_incoming(&mut session.io, &session.ctl)? {
        Incoming::Message(Message::FileInfo {
            uid,
            size,
            offset,
            ext,
        }) if uid == item.uid => (size, offset, safe_ext(&ext)),
        Incoming::Message(Message::Error { code, message }) => {
            return if code == "not_found" {
                Ok(Fetched::Missing)
            } else if code == "changed" {
                if !resumed {
                    std::fs::remove_file(&part).ok();
                }
                Ok(Fetched::Mismatch {
                    clean: false,
                    reason: "the file was edited on the computer after it was listed: pull again, then copy the audio",
                })
            } else {
                Err(refusal(&code, message))
            };
        }
        _ => return Err(Error::Protocol("expected file_info".into())),
    };
    if offset > size || (offset != rx.len && offset != 0) {
        return Err(Error::Protocol("the offset of the file is not ours".into()));
    }
    if offset != rx.len {
        rx.restart()?;
    }
    let expected = size - offset;
    let mut got = 0u64;
    let tell = |rx: &Receiving| {
        options.progress.tell(&AudioProgress {
            index,
            files: tally.files,
            label: item.label.clone(),
            file_bytes: rx.len,
            file_size: size,
            bytes_done: tally.done_bytes + rx.len,
            bytes_total: tally.total.max(tally.done_bytes + size),
            attempt: tally.attempt,
        });
    };
    tell(&rx);
    loop {
        match read_incoming(&mut session.io, &session.ctl)? {
            Incoming::Blob(data) => {
                got += data.len() as u64;
                if got > expected {
                    return Err(Error::Protocol("more audio than the file holds".into()));
                }
                rx.write(&data)?;
                *crossed += data.len() as u64;
                tell(&rx);
            }
            Incoming::Message(Message::FileEnd { uid, sha256 }) if uid == item.uid => {
                if got != expected {
                    return Err(Error::Protocol("the file ended early".into()));
                }
                let at = Landing {
                    part: &part,
                    dir,
                    item,
                    ext: &ext,
                    resumed,
                    size,
                };
                return finish(rx, &at, &sha256);
            }
            Incoming::Message(Message::Error { code, message }) => {
                return Err(refusal(&code, message));
            }
            Incoming::Message(_) => return Err(Error::Protocol("expected audio".into())),
        }
    }
}

/// Where a finished file goes and what is known about it.
struct Landing<'a> {
    part: &'a Path,
    dir: &'a Path,
    item: &'a Wanted,
    ext: &'a str,
    /// The partial file was there before this connection.
    resumed: bool,
    size: u64,
}

/// Checks a complete file against the desktop's hash and its own identity,
/// then gives it its final name.
fn finish(rx: Receiving, at: &Landing<'_>, sha256: &str) -> Result<Fetched> {
    let Receiving { sha, uid, .. } = rx;
    if hex::encode(&sha.finalize()) != sha256.to_ascii_lowercase() {
        std::fs::remove_file(at.part).ok();
        return Ok(Fetched::Mismatch {
            clean: at.resumed,
            reason: "the file did not arrive intact",
        });
    }
    // The identity is the hash of the file's audio, which stays whatever
    // the tags are edited to; or, from an earlier version, the hash of all
    // the bytes or the identity written into the file's own tags.
    let wanted = Some(at.item.uid.as_str());
    let identified = hash_text(uid.finish()) == at.item.uid
        || fades_library::audio_hash(at.part)
            .ok()
            .map(hash_text)
            .as_deref()
            == wanted
        || fades_library::tag_uid_of(at.part).as_deref() == wanted;
    if !identified {
        std::fs::remove_file(at.part).ok();
        return Ok(Fetched::Mismatch {
            clean: false,
            reason: "the file on the computer is not the one the track was identified with",
        });
    }
    let name = if at.ext.is_empty() {
        format!("{}.audio", at.item.uid)
    } else {
        format!("{}.{}", at.item.uid, at.ext)
    };
    let path = at.dir.join(name);
    std::fs::rename(at.part, &path)?;
    Ok(Fetched::Done {
        path,
        size: at.size,
    })
}
