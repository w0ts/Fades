//! Primitives both directions share: checking an entry the other side
//! announced before anything is written for it, the `.part` file name, block
//! hash checks on disk, and the verified read that answers a block request
//! (the file must still be what was indexed, else an error code, never wrong
//! data). Used by the sync engine and by the one-shot backup and restore.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use crate::names;
use crate::pathsafe;
use crate::proto::{self, ErrorCode, FileInfoType};
use crate::scan::{Block, LocalEntry, MAX_BLOCK, blocks_hash, valid_block_size};

#[derive(Debug)]
pub(crate) struct Item {
    pub name: String,
    pub rel: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub blocks: Vec<Block>,
    pub mtime: Option<SystemTime>,
}

pub(crate) fn mtime_of(info: &proto::FileInfo) -> Option<SystemTime> {
    let secs = u64::try_from(info.modified_s).ok()?;
    let nanos = u32::try_from(info.modified_ns)
        .ok()
        .filter(|n| *n < 1_000_000_000)?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(secs, nanos))
}

/// Checks one index entry; the entry is refused as a whole when anything is
/// off.
pub(crate) fn plan_entry(info: &proto::FileInfo) -> std::result::Result<Item, String> {
    names::check(&info.name).map_err(|e| e.to_string())?;
    let rel: PathBuf = info.name.split('/').collect();
    let kind = info.r#type;
    if kind == FileInfoType::Directory as i32 {
        return Ok(Item {
            name: info.name.clone(),
            rel,
            is_dir: true,
            size: 0,
            blocks: Vec::new(),
            mtime: None,
        });
    }
    if kind != FileInfoType::File as i32 {
        return Err("a link".into());
    }
    let size = u64::try_from(info.size).map_err(|_| "a negative size".to_string())?;
    let mut blocks = Vec::with_capacity(info.blocks.len());
    let mut offset = 0u64;
    let block_size = u64::try_from(info.block_size).unwrap_or(0);
    // An empty file comes as one block of size 0 (the hash of nothing) from
    // the other program, and as no block at all from earlier Fades builds.
    let listed = if size == 0 && info.blocks == crate::scan::empty_file_blocks() {
        &[][..]
    } else {
        &info.blocks[..]
    };
    for (n, b) in listed.iter().enumerate() {
        let bsize = u32::try_from(b.size)
            .ok()
            .filter(|s| *s > 0 && *s <= MAX_BLOCK);
        let hash: Option<[u8; 32]> = b.hash.as_slice().try_into().ok();
        let (Some(bsize), Some(hash)) = (bsize, hash) else {
            return Err("an inconsistent block list".into());
        };
        let last = n + 1 == listed.len();
        let fits = if last {
            u64::from(bsize) <= block_size
        } else {
            u64::from(bsize) == block_size
        };
        if b.offset < 0 || b.offset as u64 != offset || !valid_block_size(block_size) || !fits {
            return Err("an inconsistent block list".into());
        }
        offset += u64::from(bsize);
        blocks.push(Block {
            offset: b.offset as u64,
            size: bsize,
            hash,
        });
    }
    if offset != size {
        return Err("a block list that does not add up to the size".into());
    }
    if !info.blocks_hash.is_empty()
        && info.blocks_hash != blocks_hash(info.blocks.iter().map(|b| b.hash.as_slice()))
    {
        return Err("a block list that does not match its hash".into());
    }
    Ok(Item {
        name: info.name.clone(),
        rel,
        is_dir: false,
        size,
        blocks,
        mtime: mtime_of(info),
    })
}

pub(crate) fn part_path(final_path: &Path) -> PathBuf {
    let mut name = final_path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    final_path.with_file_name(name)
}

pub(crate) fn block_matches(file: &mut File, block: &Block) -> std::io::Result<bool> {
    let mut data = vec![0u8; block.size as usize];
    file.seek(SeekFrom::Start(block.offset))?;
    match file.read_exact(&mut data) {
        Ok(()) => Ok(Sha256::digest(&data).as_slice() == block.hash),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

pub(crate) fn holds_all(file: &mut File, blocks: &[Block]) -> std::io::Result<bool> {
    for block in blocks {
        if !block_matches(file, block)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Reads the block from disk and checks that the file is still what was
/// indexed: same size and time, same block hash. Anything else is an error
/// code, never wrong data.
pub(crate) fn read_verified(
    root: &Path,
    entry: &LocalEntry,
    block: &crate::scan::Block,
) -> std::result::Result<Vec<u8>, ErrorCode> {
    pathsafe::refuse_links(root, &entry.fs_rel).map_err(|_| ErrorCode::InvalidFile)?;
    read_checked(&root.join(&entry.fs_rel), false, entry, block)
}

/// [`read_verified`] for a file of a mapped folder: `path` is where this
/// device keeps it (a link to it is followed: the map is this device's own).
pub(crate) fn read_mapped(
    path: &Path,
    entry: &LocalEntry,
    block: &crate::scan::Block,
) -> std::result::Result<Vec<u8>, ErrorCode> {
    read_checked(path, true, entry, block)
}

fn read_checked(
    path: &Path,
    follow: bool,
    entry: &LocalEntry,
    block: &crate::scan::Block,
) -> std::result::Result<Vec<u8>, ErrorCode> {
    let path = path.to_path_buf();
    let generic = |_: std::io::Error| ErrorCode::Generic;
    let looked = if follow {
        std::fs::metadata(&path)
    } else {
        std::fs::symlink_metadata(&path)
    };
    let meta = looked.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ErrorCode::NoSuchFile
        } else {
            ErrorCode::Generic
        }
    })?;
    let same_time = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .is_some_and(|d| {
            d.as_secs() as i64 == entry.mtime_s && d.subsec_nanos() as i32 == entry.mtime_ns
        });
    if !meta.is_file() || meta.len() != entry.size || !same_time {
        return Err(ErrorCode::InvalidFile);
    }
    let mut file = File::open(&path).map_err(generic)?;
    file.seek(SeekFrom::Start(block.offset)).map_err(generic)?;
    let mut data = vec![0u8; block.size as usize];
    file.read_exact(&mut data).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            ErrorCode::InvalidFile
        } else {
            ErrorCode::Generic
        }
    })?;
    if Sha256::digest(&data).as_slice() != block.hash {
        return Err(ErrorCode::InvalidFile);
    }
    Ok(data)
}
