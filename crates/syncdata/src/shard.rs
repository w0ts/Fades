//! Record files: append-only JSON lines under `records/<device>/`.
//!
//! A device writes only its own directory, so two devices never write the
//! same file and the file-sync engine never sees a file conflict. A file is
//! `<kind>-<NNNN>.jsonl`: a header line (`format`, `epoch`, `device`, `kind`)
//! and one line per register. New registers are appended; a shard that grows
//! past [`MAX_SHARD_BYTES`] is followed by the next number; compaction
//! rewrites the files with only the registers still current and a new `epoch`,
//! which tells readers to read them from the start again.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use rand::RngCore as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::clock::Clock;
use crate::error::{Error, Result, io};
use crate::record::{Kind, Register};

/// The format this version writes and the newest it reads.
pub const FORMAT: u32 = 1;
/// A shard is closed once it is this big.
pub const MAX_SHARD_BYTES: u64 = 4 << 20;
/// Files bigger than this are not read.
pub const MAX_FILE_BYTES: u64 = 256 << 20;
/// The folder, inside a synced folder, that holds the record files.
pub const RECORDS_DIR: &str = "records";

#[derive(Debug, Serialize, Deserialize)]
struct Header {
    fades_sync: u32,
    #[serde(default)]
    epoch: String,
    #[serde(default)]
    device: String,
    #[serde(default)]
    kind: String,
    /// The device writes a scope file (`scope_file`): a reader takes no
    /// list from it until that file is there.
    #[serde(default)]
    scope: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Line {
    k: String,
    i: String,
    g: String,
    c: String,
    v: Value,
}

/// A device's directory name: its ID with anything unsafe replaced.
pub fn device_dir(device: &str) -> String {
    device
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn new_gen() -> String {
    let mut b = [0u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex(&b)
}

/// Lower-case hex text of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn shard_name(kind: Kind, n: u32) -> String {
    format!("{}-{n:04}.jsonl", kind.as_str())
}

fn header_line(kind: Kind, device: &str, epoch: &str) -> String {
    let h = Header {
        fades_sync: FORMAT,
        epoch: epoch.to_owned(),
        device: device.to_owned(),
        kind: kind.as_str().to_owned(),
        scope: true,
    };
    format!("{}\n", serde_json::to_string(&h).unwrap_or_default())
}

/// Whether the record file's header says its device writes a scope file.
pub fn header_scoped(path: &Path) -> bool {
    use std::io::{BufRead as _, Read as _};
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut first = String::new();
    let reader = std::io::BufReader::new(file);
    if reader.take(64 << 10).read_line(&mut first).is_err() {
        return false;
    }
    serde_json::from_str::<Header>(first.trim_end()).is_ok_and(|h| h.scope)
}

fn line_text(r: &Register) -> String {
    let l = Line {
        k: r.kind.as_str().to_owned(),
        i: r.key.clone(),
        g: r.group.clone(),
        c: r.clock.text(),
        v: r.value.clone(),
    };
    format!("{}\n", serde_json::to_string(&l).unwrap_or_default())
}

/// The shard numbers present for `kind` in `dir`, ascending.
fn shard_numbers(dir: &Path, kind: Kind) -> Vec<u32> {
    let prefix = format!("{}-", kind.as_str());
    let mut out: Vec<u32> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.strip_prefix(&prefix)?
                .strip_suffix(".jsonl")?
                .parse()
                .ok()
        })
        .collect();
    out.sort_unstable();
    out
}

/// Appends registers (all of one kind) to the device's shards in `dir`.
pub fn append(dir: &Path, device: &str, kind: Kind, registers: &[&Register]) -> Result<()> {
    if registers.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(io(dir))?;
    let numbers = shard_numbers(dir, kind);
    let mut n = numbers.last().copied().unwrap_or(0);
    let mut path = dir.join(shard_name(kind, n));
    let mut size = fs::metadata(&path).map_or(0, |m| m.len());
    let mut file = open_append(&path, kind, device, size)?;
    for r in registers {
        if size >= MAX_SHARD_BYTES {
            n += 1;
            path = dir.join(shard_name(kind, n));
            size = 0;
            file = open_append(&path, kind, device, 0)?;
        }
        let text = line_text(r);
        file.write_all(text.as_bytes()).map_err(io(&path))?;
        size += text.len() as u64;
    }
    file.flush().map_err(io(&path))
}

fn open_append(path: &Path, kind: Kind, device: &str, size: u64) -> Result<File> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(io(path))?;
    if size == 0 {
        file.write_all(header_line(kind, device, &new_gen()).as_bytes())
            .map_err(io(path))?;
    }
    Ok(file)
}

/// Rewrites the device's shards of `kind` to hold exactly `registers`, with
/// a new generation; the old files are replaced one by one (each is written
/// aside and renamed), and shards left over are removed.
pub fn rewrite(dir: &Path, device: &str, kind: Kind, registers: &[Register]) -> Result<()> {
    fs::create_dir_all(dir).map_err(io(dir))?;
    let old = shard_numbers(dir, kind);
    let mut n = 0u32;
    let mut buf = String::new();
    let flush = |n: u32, buf: &mut String| -> Result<()> {
        let path = dir.join(shard_name(kind, n));
        let part = dir.join(format!("{}.part", shard_name(kind, n)));
        let mut text = header_line(kind, device, &new_gen());
        text.push_str(buf);
        fs::write(&part, text).map_err(io(&part))?;
        fs::rename(&part, &path).map_err(io(&path))?;
        buf.clear();
        Ok(())
    };
    for r in registers {
        buf.push_str(&line_text(r));
        if buf.len() as u64 >= MAX_SHARD_BYTES {
            flush(n, &mut buf)?;
            n += 1;
        }
    }
    if !buf.is_empty() || n == 0 {
        flush(n, &mut buf)?;
        n += 1;
    }
    for extra in old.into_iter().filter(|&o| o >= n) {
        let path = dir.join(shard_name(kind, extra));
        fs::remove_file(&path).map_err(io(&path))?;
    }
    Ok(())
}

/// Why a file was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// Written by a newer version of the format.
    NewerFormat(u32),
    /// Not a record file, or damaged: nothing of it is applied.
    Corrupt(String),
    TooBig,
    /// The device's scope file (`scope_file`) is missing or unreadable: of
    /// its records only tracks and history are taken until it can be read.
    Scope(String),
}

/// What reading a file gave.
#[derive(Debug)]
pub struct Read {
    pub epoch: String,
    /// Where the next read starts (after the last complete line).
    pub offset: u64,
    pub registers: Vec<Register>,
    /// Lines of a kind this version does not know.
    pub unknown: usize,
}

/// Reads the registers of a record file from `from` (the offset kept for
/// `known_epoch`; a different generation reads from the start). The whole new
/// part is parsed before anything is returned: a bad line rejects it all.
pub fn read(path: &Path, known_epoch: &str, from: u64) -> std::result::Result<Read, Skip> {
    let meta = fs::metadata(path).map_err(|e| Skip::Corrupt(e.to_string()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(Skip::TooBig);
    }
    let bytes = fs::read(path).map_err(|e| Skip::Corrupt(e.to_string()))?;
    let Some(end) = bytes.iter().position(|&b| b == b'\n') else {
        return Err(Skip::Corrupt("no header line".into()));
    };
    let header: Header =
        serde_json::from_slice(&bytes[..end]).map_err(|e| Skip::Corrupt(format!("header: {e}")))?;
    if header.fades_sync > FORMAT {
        return Err(Skip::NewerFormat(header.fades_sync));
    }
    if header.fades_sync == 0 {
        return Err(Skip::Corrupt("format 0".into()));
    }
    let header_end = end + 1;
    let start = if header.epoch == known_epoch
        && usize::try_from(from).is_ok_and(|f| f >= header_end && f <= bytes.len())
    {
        usize::try_from(from).unwrap_or(header_end)
    } else {
        header_end
    };
    let complete = bytes[start..]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(start, |p| start + p + 1);
    let mut out = Read {
        epoch: header.epoch,
        offset: complete as u64,
        registers: Vec::new(),
        unknown: 0,
    };
    for raw in bytes[start..complete]
        .split(|&b| b == b'\n')
        .filter(|l| !l.is_empty())
    {
        let line: Line =
            serde_json::from_slice(raw).map_err(|e| Skip::Corrupt(format!("line: {e}")))?;
        let clock =
            Clock::parse(&line.c).ok_or_else(|| Skip::Corrupt(format!("clock {}", line.c)))?;
        let Some(kind) = Kind::parse(&line.k) else {
            out.unknown += 1;
            continue;
        };
        out.registers.push(Register {
            kind,
            key: line.i,
            group: line.g,
            clock,
            value: line.v,
        });
    }
    Ok(out)
}

/// Every record file of the other devices under `root/records`, as
/// `(device dir name, file name, path)`.
pub fn other_devices_files(root: &Path, own: &str) -> Result<Vec<(String, String, PathBuf)>> {
    let base = root.join(RECORDS_DIR);
    let own = device_dir(own);
    let mut out = Vec::new();
    let Ok(devices) = fs::read_dir(&base) else {
        return Ok(out);
    };
    for dev in devices.flatten() {
        let Ok(name) = dev.file_name().into_string() else {
            continue;
        };
        if name == own || !dev.path().is_dir() {
            continue;
        }
        let mut files: Vec<String> = fs::read_dir(dev.path())
            .map_err(io(&dev.path()))?
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|f| Path::new(f).extension().is_some_and(|e| e == "jsonl"))
            .collect();
        files.sort();
        out.extend(files.into_iter().map(|f| {
            let path = dev.path().join(&f);
            (name.clone(), f, path)
        }));
    }
    Ok(out)
}

/// The directory a device writes its record files in.
pub fn own_dir(root: &Path, device: &str) -> PathBuf {
    root.join(RECORDS_DIR).join(device_dir(device))
}

impl From<Skip> for Error {
    fn from(s: Skip) -> Self {
        Self::Invalid(format!("{s:?}"))
    }
}
