//! Reading a directory as the sender of a folder: names in NFC, a hash per
//! block, a version counter, the `FileInfo` of every entry. Links are never
//! followed or announced; bookkeeping and temporary names are never listed.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization as _;

use crate::config::CancelToken;
use crate::names;
use crate::proto::{BlockInfo, Counter, FileInfo, FileInfoType, Vector};
use crate::{Error, Result};

pub const MIN_BLOCK: u32 = 128 * 1024;
pub const MAX_BLOCK: u32 = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 128;
const MAX_ENTRIES: usize = 2_000_000;

/// The block size for a file of `size` bytes: the smallest power of two from
/// 128 KiB to 16 MiB that gives fewer than 2000 blocks.
pub fn block_size_for(size: u64) -> u32 {
    let mut block = u64::from(MIN_BLOCK);
    while block < u64::from(MAX_BLOCK) && size / block >= 2000 {
        block *= 2;
    }
    block as u32
}

/// Whether `size` is a block size the protocol allows.
pub fn valid_block_size(size: u64) -> bool {
    size.is_power_of_two() && (u64::from(MIN_BLOCK)..=u64::from(MAX_BLOCK)).contains(&size)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub offset: u64,
    pub size: u32,
    pub hash: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEntry {
    /// The name announced: NFC, `/` between parts.
    pub name: String,
    /// The path on disk below the root (may differ from `name` in
    /// normalisation).
    pub fs_rel: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_s: i64,
    pub mtime_ns: i32,
    pub block_size: u32,
    pub blocks: Vec<Block>,
    /// The counter value of this device in the version vector.
    pub version: u64,
    pub sequence: i64,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub entries: Vec<LocalEntry>,
    pub skipped: Vec<String>,
}

/// SHA-256 over the block hashes, in order.
pub fn blocks_hash<'a>(hashes: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut sha = Sha256::new();
    for h in hashes {
        sha.update(h);
    }
    sha.finalize().to_vec()
}

/// The block list of an empty file on the wire: one block of size 0 whose
/// hash is the SHA-256 of nothing. The other program writes empty files this
/// way and closes the connection on an empty file without blocks ("file with
/// empty block list", version 2.2.0, 2026-12-08).
pub(crate) fn empty_file_blocks() -> Vec<BlockInfo> {
    vec![BlockInfo {
        offset: 0,
        size: 0,
        hash: Sha256::digest([]).to_vec(),
    }]
}

/// True for a request of the one empty block an empty file is announced
/// with (offset 0, size 0, the hash of nothing or no hash). It is answered
/// with no bytes; a peer may ask for it like any other block.
pub(crate) fn asks_for_empty_block(offset: i64, size: i32, hash: &[u8]) -> bool {
    offset == 0 && size == 0 && (hash.is_empty() || hash == Sha256::digest([]).as_slice())
}

/// Gives a live empty file its one empty block (see [`empty_file_blocks`]);
/// anything else is returned as it is. Records kept from before this rule
/// pass through here on their way out.
pub(crate) fn complete_empty_file(mut info: FileInfo) -> FileInfo {
    let plain_file = info.r#type == FileInfoType::File as i32;
    if plain_file && !info.deleted && !info.invalid && info.size == 0 && info.blocks.is_empty() {
        info.blocks = empty_file_blocks();
        info.blocks_hash = blocks_hash(info.blocks.iter().map(|b| b.hash.as_slice()));
    }
    info
}

impl LocalEntry {
    pub fn to_file_info(&self, device_short: u64) -> FileInfo {
        complete_empty_file(self.file_info(device_short))
    }

    fn file_info(&self, device_short: u64) -> FileInfo {
        FileInfo {
            name: self.name.clone(),
            r#type: if self.is_dir {
                FileInfoType::Directory
            } else {
                FileInfoType::File
            } as i32,
            size: self.size as i64,
            permissions: 0,
            modified_s: self.mtime_s,
            modified_ns: self.mtime_ns,
            no_permissions: true,
            version: Some(Vector {
                counters: vec![Counter {
                    id: device_short,
                    value: self.version,
                }],
            }),
            sequence: self.sequence,
            modified_by: device_short,
            block_size: if self.is_dir {
                0
            } else {
                self.block_size as i32
            },
            blocks: self
                .blocks
                .iter()
                .map(|b| BlockInfo {
                    offset: b.offset as i64,
                    size: b.size as i32,
                    hash: b.hash.to_vec(),
                })
                .collect(),
            blocks_hash: if self.blocks.is_empty() {
                Vec::new()
            } else {
                blocks_hash(self.blocks.iter().map(|b| b.hash.as_slice()))
            },
            ..FileInfo::default()
        }
    }
}

struct Stamp {
    size: u64,
    mtime_s: i64,
    mtime_ns: i32,
    version: u64,
}

fn stamp(meta: &fs::Metadata) -> Stamp {
    let since = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    Stamp {
        size: meta.len(),
        mtime_s: since.as_secs() as i64,
        mtime_ns: since.subsec_nanos() as i32,
        // Nanoseconds since 1970: grows with every change of the file, and
        // needs no state kept between runs.
        version: u64::try_from(since.as_nanos()).unwrap_or(u64::MAX).max(1),
    }
}

/// Hashes a file block by block. `Ok(None)` when the file changed while it
/// was read.
fn hash_file(path: &Path, before: &Stamp, cancel: &CancelToken) -> Result<Option<Vec<Block>>> {
    let block_size = block_size_for(before.size);
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; block_size as usize];
    let mut blocks = Vec::new();
    let mut offset = 0u64;
    while offset < before.size {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let want = (before.size - offset).min(u64::from(block_size)) as usize;
        match file.read_exact(&mut buf[..want]) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        blocks.push(Block {
            offset,
            size: want as u32,
            hash: Sha256::digest(&buf[..want]).into(),
        });
        offset += want as u64;
    }
    let after = stamp(&file.metadata()?);
    let unchanged = after.size == before.size
        && after.mtime_s == before.mtime_s
        && after.mtime_ns == before.mtime_ns;
    Ok(unchanged.then_some(blocks))
}

fn nfc_name(parts: &[String]) -> String {
    parts.join("/").nfc().collect()
}

/// The entry of a plain file, hashed; `None` when it kept changing while it
/// was read.
pub(crate) fn file_entry(
    path: &Path,
    name: String,
    fs_rel: PathBuf,
    meta: &fs::Metadata,
    cancel: &CancelToken,
) -> Result<Option<LocalEntry>> {
    let mut st = stamp(meta);
    for _ in 0..3 {
        if let Some(blocks) = hash_file(path, &st, cancel)? {
            return Ok(Some(LocalEntry {
                name,
                fs_rel,
                is_dir: false,
                size: st.size,
                mtime_s: st.mtime_s,
                mtime_ns: st.mtime_ns,
                block_size: block_size_for(st.size),
                blocks,
                version: st.version,
                sequence: 0,
            }));
        }
        st = stamp(&fs::metadata(path)?);
    }
    Ok(None)
}

/// Reads `root`. `progress` is told how many entries were listed so far.
pub fn scan(root: &Path, cancel: &CancelToken, progress: &mut dyn FnMut(usize)) -> Result<Scan> {
    let mut found = Scan::default();
    let mut stack: Vec<(PathBuf, Vec<String>)> = vec![(root.to_path_buf(), Vec::new())];
    while let Some((dir, parts)) = stack.pop() {
        if parts.len() > MAX_DEPTH {
            found
                .skipped
                .push(format!("{} (too deep)", parts.join("/")));
            continue;
        }
        for item in fs::read_dir(&dir)? {
            let item = item?;
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let Some(file_name) = item.file_name().to_str().map(str::to_owned) else {
                found
                    .skipped
                    .push(format!("{} (name is not UTF-8)", item.path().display()));
                continue;
            };
            let nfc_part: String = file_name.nfc().collect();
            if names::is_reserved_component(&nfc_part) || names::is_reserved_component(&file_name) {
                continue;
            }
            let mut here = parts.clone();
            here.push(file_name);
            let shown = nfc_name(&here);
            let kind = item.file_type()?;
            if kind.is_symlink() {
                found.skipped.push(format!("{shown} (a link)"));
                continue;
            }
            if let Err(e) = names::check(&shown) {
                found.skipped.push(format!("{shown} ({e})"));
                continue;
            }
            let fs_rel: PathBuf = here.iter().collect();
            let meta = item.metadata()?;
            if kind.is_dir() {
                let st = stamp(&meta);
                found.entries.push(LocalEntry {
                    name: shown,
                    fs_rel,
                    is_dir: true,
                    size: 0,
                    mtime_s: st.mtime_s,
                    mtime_ns: st.mtime_ns,
                    block_size: 0,
                    blocks: Vec::new(),
                    version: st.version,
                    sequence: 0,
                });
                stack.push((item.path(), here));
            } else if kind.is_file() {
                match file_entry(&item.path(), shown.clone(), fs_rel, &meta, cancel)? {
                    Some(entry) => found.entries.push(entry),
                    None => found.skipped.push(format!("{shown} (kept changing)")),
                }
            } else {
                found.skipped.push(format!("{shown} (not a plain file)"));
            }
            progress(found.entries.len());
            if found.entries.len() > MAX_ENTRIES {
                return Err(Error::TooBig("the folder has too many files".into()));
            }
        }
    }
    found.entries.sort_by(|a, b| a.name.cmp(&b.name));
    let mut seen = std::collections::HashSet::new();
    found.entries.retain(|e| {
        let fresh = seen.insert(e.name.clone());
        if !fresh {
            found
                .skipped
                .push(format!("{} (same name after normalisation)", e.name));
        }
        fresh
    });
    for (n, e) in found.entries.iter_mut().enumerate() {
        e.sequence = n as i64 + 1;
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan_dir(path: &Path) -> Scan {
        scan(path, &CancelToken::new(), &mut |_| {}).unwrap()
    }

    /// Version 2.2.0 closed the connection on our index ("file with empty
    /// block list") and sends empty files as one block of size 0.
    #[test]
    fn an_empty_file_travels_as_one_empty_block_both_ways() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("empty.txt"), "").unwrap();
        let info = scan_dir(dir.path()).entries[0].to_file_info(7);
        assert_eq!(info.blocks.len(), 1);
        assert_eq!((info.blocks[0].offset, info.blocks[0].size), (0, 0));
        assert_eq!(info.blocks[0].hash, Sha256::digest([]).to_vec());
        assert_eq!(
            info.blocks_hash,
            blocks_hash(std::iter::once(info.blocks[0].hash.as_slice()))
        );
        // Read back: an empty file with nothing to fetch.
        let item = crate::blocks::plan_entry(&info).unwrap();
        assert_eq!((item.size, item.blocks.len()), (0, 0));
        // Records kept from earlier builds (no block) still read, and are
        // completed on the way out.
        let old = FileInfo {
            blocks: Vec::new(),
            blocks_hash: Vec::new(),
            ..info.clone()
        };
        assert!(crate::blocks::plan_entry(&old).is_ok());
        assert_eq!(complete_empty_file(old), info);
        // Deleted files, directories and non-empty files are left alone.
        let gone = FileInfo {
            deleted: true,
            blocks: Vec::new(),
            ..info.clone()
        };
        assert_eq!(complete_empty_file(gone.clone()), gone);
        let dir_info = FileInfo {
            r#type: FileInfoType::Directory as i32,
            blocks: Vec::new(),
            ..info.clone()
        };
        assert_eq!(complete_empty_file(dir_info.clone()), dir_info);
        // A zero-size block in a file that is not empty is still refused.
        let bad = FileInfo { size: 5, ..info };
        assert!(crate::blocks::plan_entry(&bad).is_err());
    }

    #[test]
    fn block_sizes_follow_the_table() {
        const MIB: u64 = 1024 * 1024;
        assert_eq!(block_size_for(0), MIN_BLOCK);
        assert_eq!(block_size_for(1), MIN_BLOCK);
        assert_eq!(block_size_for(250 * MIB - 1), 128 * 1024);
        assert_eq!(block_size_for(250 * MIB), 256 * 1024);
        assert_eq!(block_size_for(500 * MIB), 512 * 1024);
        assert_eq!(block_size_for(1024 * MIB), 1024 * 1024);
        assert_eq!(block_size_for(2048 * MIB), 2 * MIB as u32);
        assert_eq!(block_size_for(100 * 1024 * MIB), MAX_BLOCK);
        assert_eq!(block_size_for(u64::MAX / 2), MAX_BLOCK);
        for size in [0u64, 5, 1 << 20, 1 << 30, 1 << 40] {
            assert!(valid_block_size(u64::from(block_size_for(size))));
        }
        assert!(!valid_block_size(100_000));
        assert!(!valid_block_size(64 * 1024));
        assert!(!valid_block_size(32 * MIB));
    }

    #[test]
    fn blocks_of_one_file_cover_it_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let block = MIN_BLOCK as usize;
        for (name, len) in [
            ("zero", 0),
            ("one", 1),
            ("exact", block),
            ("plus", block + 1),
            ("two", 2 * block),
        ] {
            fs::write(dir.path().join(name), vec![7u8; len]).unwrap();
        }
        let found = scan_dir(dir.path());
        let by: std::collections::HashMap<_, _> =
            found.entries.iter().map(|e| (e.name.as_str(), e)).collect();
        assert_eq!(by["zero"].blocks.len(), 0);
        assert_eq!(by["one"].blocks.len(), 1);
        assert_eq!(by["exact"].blocks.len(), 1);
        assert_eq!(by["plus"].blocks.len(), 2);
        assert_eq!(by["plus"].blocks[1].size, 1);
        assert_eq!(by["plus"].blocks[1].offset, block as u64);
        assert_eq!(by["two"].blocks.len(), 2);
        for e in &found.entries {
            assert_eq!(
                e.blocks.iter().map(|b| u64::from(b.size)).sum::<u64>(),
                e.size
            );
        }
        assert_eq!(
            by["one"].blocks[0].hash,
            <[u8; 32]>::from(Sha256::digest([7u8]))
        );
    }

    #[test]
    fn names_are_sorted_nfc_and_bookkeeping_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("b/inner")).unwrap();
        fs::write(dir.path().join("b/inner/x.txt"), "x").unwrap();
        fs::write(dir.path().join("a.txt"), "a").unwrap();
        fs::write(dir.path().join("half.part"), "partial").unwrap();
        fs::write(dir.path().join(".stignore"), "").unwrap();
        fs::create_dir(dir.path().join(".stfolder")).unwrap();
        fs::create_dir(dir.path().join(".stversions")).unwrap();
        fs::write(dir.path().join(".stversions/old"), "").unwrap();
        fs::write(dir.path().join(".syncthing.tmp.1"), "").unwrap();
        let found = scan_dir(dir.path());
        let names: Vec<_> = found.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a.txt", "b", "b/inner", "b/inner/x.txt"]);
        let seq: Vec<_> = found.entries.iter().map(|e| e.sequence).collect();
        assert_eq!(seq, [1, 2, 3, 4]);
        assert!(found.skipped.is_empty(), "{:?}", found.skipped);
        assert!(found.entries[1].is_dir);
        let info = found.entries[3].to_file_info(42);
        assert_eq!(info.name, "b/inner/x.txt");
        assert!(info.no_permissions);
        assert_eq!(info.version.unwrap().counters[0].id, 42);
        assert_eq!(info.blocks_hash.len(), 32);
    }

    #[test]
    fn an_nfd_file_name_is_announced_in_nfc() {
        let dir = tempfile::tempdir().unwrap();
        let nfd = "cafe\u{301}.txt";
        if fs::write(dir.path().join(nfd), "x").is_err() {
            return;
        }
        let found = scan_dir(dir.path());
        assert_eq!(found.entries.len(), 1);
        assert_eq!(found.entries[0].name, "caf\u{e9}.txt");
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_followed_or_announced() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret"), "secret").unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("dirlink")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret"), dir.path().join("filelink"))
            .unwrap();
        fs::write(dir.path().join("real"), "r").unwrap();
        let found = scan_dir(dir.path());
        let names: Vec<_> = found.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["real"]);
        assert_eq!(found.skipped.len(), 2);
    }

    #[test]
    fn the_version_grows_when_a_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        fs::write(&path, "one").unwrap();
        let first = scan_dir(dir.path()).entries[0].version;
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&path, "two").unwrap();
        let second = scan_dir(dir.path()).entries[0].version;
        assert!(second > first);
    }

    #[test]
    fn a_cancelled_scan_stops() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("f"), "x").unwrap();
        let cancel = CancelToken::new();
        cancel.cancel();
        assert!(matches!(
            scan(dir.path(), &cancel, &mut |_| {}),
            Err(Error::Cancelled)
        ));
    }
}
