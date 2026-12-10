//! The pull pipeline of one folder on one connection: several files at a
//! time, a window of block requests in flight, every block checked against
//! its hash from the index, written into `name.part`, blocks that already
//! exist locally (in the partial file or in any file of the folder) reused
//! instead of requested, and a finished file synced, time-stamped and
//! renamed into place before the index records it.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use sha2::{Digest, Sha256};

use crate::Result;
use crate::blocks::{Item, block_matches, holds_all, part_path, plan_entry};
use crate::engine::{SyncEngine, SyncEvent};
use crate::folder::Folder;
use crate::frame::Message;
use crate::node::PeerConnection;
use crate::pathsafe;
use crate::proto::{self, ErrorCode, FileInfo};

const MAX_TRIES: u32 = 3;
const MAX_INFLIGHT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_REUSE_ENTRIES: usize = 2_000_000;

/// Request numbers of one connection, and which folder each belongs to.
#[derive(Debug, Default)]
pub(crate) struct Router {
    next: i32,
    pub route: HashMap<i32, String>,
}

impl Router {
    pub fn next_id(&mut self, folder: &str) -> i32 {
        self.next = if self.next == i32::MAX {
            1
        } else {
            self.next + 1
        };
        self.route.insert(self.next, folder.to_string());
        self.next
    }
}

/// What the puller needs from the session around it.
pub(crate) struct Ctx<'a> {
    pub engine: &'a SyncEngine,
    pub folder: &'a Folder,
    pub router: &'a mut Router,
    pub conn: &'a mut PeerConnection,
}

struct Active {
    remote: FileInfo,
    item: Item,
    file: File,
    path: PathBuf,
    part: PathBuf,
    queue: VecDeque<usize>,
    missing: usize,
    tries: HashMap<usize, u32>,
}

#[derive(Default)]
pub(crate) struct Puller {
    /// Files claimed and waiting for a free slot.
    pub waiting: VecDeque<FileInfo>,
    active: HashMap<u64, Active>,
    pending: HashMap<i32, (u64, usize)>,
    next_file: u64,
    inflight: u64,
    /// Names that failed, and when they may be tried again.
    pub failed: HashMap<String, Instant>,
    reuse: Option<HashMap<[u8; 32], (PathBuf, u64, u32)>>,
}

impl Puller {
    pub fn is_idle(&self) -> bool {
        self.waiting.is_empty() && self.active.is_empty()
    }

    /// Gives up everything in flight (the connection ended): the part files
    /// stay for a later resume, the names are free again.
    pub fn abandon(&mut self, folder: &Folder) {
        for remote in self.waiting.drain(..) {
            folder.release(&remote.name);
        }
        for (_, a) in self.active.drain() {
            folder.release(&a.remote.name);
        }
        self.pending.clear();
        self.inflight = 0;
    }

    fn fail(&mut self, ctx: &Ctx<'_>, remote: &FileInfo, reason: &str) {
        ctx.folder.release(&remote.name);
        self.failed.insert(
            remote.name.clone(),
            Instant::now() + ctx.engine.cfg.retry_after,
        );
        ctx.engine.emit(SyncEvent::PullFailed {
            folder: ctx.folder.cfg.id.clone(),
            name: remote.name.clone(),
            reason: reason.to_string(),
        });
    }

    fn fail_active(&mut self, ctx: &Ctx<'_>, fid: u64, reason: &str) {
        if let Some(a) = self.active.remove(&fid) {
            let mut freed = 0u64;
            self.pending.retain(|_, (f, n)| {
                let gone = *f == fid;
                if gone {
                    freed += u64::from(a.item.blocks[*n].size);
                }
                !gone
            });
            self.inflight = self.inflight.saturating_sub(freed);
            self.fail(ctx, &a.remote, reason);
        }
    }

    /// Starts files and asks for blocks until the window is full.
    pub fn pump(&mut self, ctx: &mut Ctx<'_>) -> Result<()> {
        let window = ctx.engine.cfg.window_requests.max(1);
        let max_active = ctx.engine.cfg.max_active_files.max(1);
        loop {
            while self.active.len() < max_active
                && let Some(remote) = self.waiting.pop_front()
            {
                self.start_file(ctx, &remote);
            }
            if self.pending.len() >= window || self.inflight >= MAX_INFLIGHT_BYTES {
                return Ok(());
            }
            let Some(fid) = self
                .active
                .iter()
                .filter(|(_, a)| !a.queue.is_empty())
                .map(|(f, _)| *f)
                .min()
            else {
                return Ok(());
            };
            self.request(ctx, fid)?;
        }
    }

    fn request(&mut self, ctx: &mut Ctx<'_>, fid: u64) -> Result<()> {
        let Some(a) = self.active.get_mut(&fid) else {
            return Ok(());
        };
        let Some(block_no) = a.queue.pop_front() else {
            return Ok(());
        };
        let block = &a.item.blocks[block_no];
        let id = ctx.router.next_id(&ctx.folder.cfg.id);
        let request = proto::Request {
            id,
            folder: ctx.folder.cfg.id.clone(),
            name: a.item.name.clone(),
            offset: block.offset as i64,
            size: block.size as i32,
            hash: block.hash.to_vec(),
            from_temporary: false,
            block_no: block_no as i32,
        };
        self.inflight += u64::from(block.size);
        self.pending.insert(id, (fid, block_no));
        ctx.conn.send(&Message::Request(request))
    }

    /// An answer to one of our requests.
    pub fn on_response(&mut self, ctx: &mut Ctx<'_>, response: &proto::Response) {
        ctx.router.route.remove(&response.id);
        let Some((fid, block_no)) = self.pending.remove(&response.id) else {
            return;
        };
        let Some(a) = self.active.get_mut(&fid) else {
            return;
        };
        let block = a.item.blocks[block_no].clone();
        self.inflight = self.inflight.saturating_sub(u64::from(block.size));
        if response.code != ErrorCode::NoError as i32 {
            let why = match ErrorCode::try_from(response.code) {
                Ok(ErrorCode::NoSuchFile) => "the other side no longer has it",
                Ok(ErrorCode::InvalidFile) => "the other side's copy changed",
                _ => "the other side could not read it",
            };
            self.fail_active(ctx, fid, why);
            return;
        }
        let good = response.data.len() == block.size as usize
            && Sha256::digest(&response.data).as_slice() == block.hash;
        if !good {
            let tries = a.tries.entry(block_no).or_insert(0);
            *tries += 1;
            if *tries >= MAX_TRIES {
                self.fail_active(ctx, fid, "a block failed its check three times");
            } else {
                a.queue.push_front(block_no);
            }
            return;
        }
        let written = a
            .file
            .seek(SeekFrom::Start(block.offset))
            .and_then(|_| a.file.write_all(&response.data));
        if let Err(e) = written {
            self.fail_active(ctx, fid, &e.to_string());
            return;
        }
        a.missing -= 1;
        if a.missing == 0 {
            self.finish(ctx, fid);
        }
    }

    fn start_file(&mut self, ctx: &Ctx<'_>, remote: &FileInfo) {
        let item = match plan_entry(remote) {
            Ok(item) => item,
            Err(why) => {
                ctx.folder.release(&remote.name);
                ctx.engine.emit(SyncEvent::Skipped {
                    folder: ctx.folder.cfg.id.clone(),
                    name: remote.name.clone(),
                    reason: why,
                });
                return;
            }
        };
        match self.prepare(ctx, remote, item) {
            Ok(Some(active)) => {
                let fid = self.next_file;
                self.next_file += 1;
                self.active.insert(fid, active);
            }
            Ok(None) => {}
            Err(e) => self.fail(ctx, remote, &e.to_string()),
        }
    }

    /// Opens the part file, keeps the blocks it already holds, reuses blocks
    /// found elsewhere in the folder. `None` when the file is complete
    /// already (and was recorded).
    fn prepare(
        &mut self,
        ctx: &Ctx<'_>,
        remote: &FileInfo,
        item: Item,
    ) -> std::io::Result<Option<Active>> {
        let root = &ctx.folder.cfg.path;
        pathsafe::refuse_links(root, &item.rel)?;
        let path = root.join(&item.rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && meta.len() == item.size => {
                if holds_all(&mut File::open(&path)?, &item.blocks)? {
                    Self::adopt(ctx, remote, &item, &path);
                    return Ok(None);
                }
            }
            Ok(meta) if meta.is_dir() || meta.file_type().is_symlink() => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "something else is in the way",
                ));
            }
            Ok(_) | Err(_) => {}
        }
        let part = part_path(&path);
        let existed = match fs::symlink_metadata(&part) {
            Ok(meta) if meta.is_file() => true,
            Ok(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "something else is in the way",
                ));
            }
            Err(_) => false,
        };
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&part)?;
        if file.metadata()?.len() != item.size {
            file.set_len(item.size)?;
        }
        let mut missing: Vec<usize> = Vec::new();
        for (n, block) in item.blocks.iter().enumerate() {
            if !(existed && block_matches(&mut file, block)?) {
                missing.push(n);
            }
        }
        self.reuse_blocks(ctx, &mut file, &item, &mut missing);
        let active = Active {
            remote: remote.clone(),
            file,
            path,
            part,
            queue: missing.iter().copied().collect(),
            missing: missing.len(),
            tries: HashMap::new(),
            item,
        };
        if active.missing == 0 {
            // Empty file, or everything was there: finish it right away.
            let fid = self.next_file;
            self.next_file += 1;
            self.active.insert(fid, active);
            self.finish(ctx, fid);
            return Ok(None);
        }
        Ok(Some(active))
    }

    /// Fills blocks from files we already have (same hash, checked by
    /// reading them again), so changing one block of a big file costs one
    /// block on the wire.
    fn reuse_blocks(
        &mut self,
        ctx: &Ctx<'_>,
        file: &mut File,
        item: &Item,
        missing: &mut Vec<usize>,
    ) {
        if missing.is_empty() {
            return;
        }
        let map = self
            .reuse
            .get_or_insert_with(|| build_reuse_map(ctx.folder));
        let root = &ctx.folder.cfg.path;
        missing.retain(|&n| {
            let block = &item.blocks[n];
            let Some((rel, offset, size)) = map.get(&block.hash) else {
                return true;
            };
            if *size != block.size || pathsafe::refuse_links(root, rel).is_err() {
                return true;
            }
            let Ok(data) = read_at(&root.join(rel), *offset, *size) else {
                return true;
            };
            if Sha256::digest(&data).as_slice() != block.hash {
                return true;
            }
            file.seek(SeekFrom::Start(block.offset))
                .and_then(|_| file.write_all(&data))
                .is_err()
        });
    }

    /// A finished file that is already in place: just record it.
    fn adopt(ctx: &Ctx<'_>, remote: &FileInfo, item: &Item, path: &Path) {
        if let Some(time) = item.mtime {
            // A time that cannot be set is not worth failing for.
            let _ = File::options()
                .write(true)
                .open(path)
                .map(|f| f.set_modified(time));
        }
        record(ctx.folder, remote, path);
        ctx.folder.release(&remote.name);
    }

    fn finish(&mut self, ctx: &Ctx<'_>, fid: u64) {
        let Some(a) = self.active.remove(&fid) else {
            return;
        };
        let Active {
            remote,
            item,
            file,
            path,
            part,
            ..
        } = a;
        let renamed = (|| -> std::io::Result<()> {
            if let Some(time) = item.mtime {
                let _ = file.set_modified(time);
            }
            file.sync_all()?;
            drop(file);
            pathsafe::refuse_links(&ctx.folder.cfg.path, &item.rel)?;
            fs::rename(&part, &path)
        })();
        match renamed {
            Ok(()) => {
                record(ctx.folder, &remote, &path);
                ctx.folder.release(&remote.name);
                ctx.engine.emit(SyncEvent::Pulled {
                    folder: ctx.folder.cfg.id.clone(),
                    name: remote.name.clone(),
                    bytes: item.size,
                });
            }
            Err(e) => self.fail(ctx, &remote, &e.to_string()),
        }
    }
}

/// Stores the record of a file we now hold, with the modification time the
/// file system really holds (some file systems round it).
pub(crate) fn record(folder: &Folder, remote: &FileInfo, path: &Path) {
    let mut rec = remote.clone();
    if let Ok(meta) = fs::metadata(path)
        && let Some(d) = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
    {
        rec.modified_s = d.as_secs() as i64;
        rec.modified_ns = d.subsec_nanos() as i32;
    }
    folder.with_db(|db| db.put_local(rec));
}

fn read_at(path: &Path, offset: u64, size: u32) -> std::io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut data = vec![0u8; size as usize];
    file.read_exact(&mut data)?;
    Ok(data)
}

fn build_reuse_map(folder: &Folder) -> HashMap<[u8; 32], (PathBuf, u64, u32)> {
    let mut map = HashMap::new();
    folder.with_db(|db| {
        for rec in db
            .files
            .values()
            .filter(|f| !f.deleted && !f.blocks.is_empty())
        {
            let rel: PathBuf = rec.name.split('/').collect();
            for b in &rec.blocks {
                if map.len() >= MAX_REUSE_ENTRIES {
                    return;
                }
                if let (Ok(hash), Ok(size), Ok(offset)) = (
                    <[u8; 32]>::try_from(b.hash.as_slice()),
                    u32::try_from(b.size),
                    u64::try_from(b.offset),
                ) {
                    map.entry(hash)
                        .or_insert_with(|| (rel.clone(), offset, size));
                }
            }
        }
    });
    map
}
