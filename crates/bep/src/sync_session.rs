//! One connection of the sync engine: which folders both sides share,
//! the index exchange (full or delta), serving block requests, and for each
//! folder deciding what to fetch, create, delete or hand to the conflict
//! resolver.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use prost::Message as _;

use crate::blocks::{read_mapped, read_verified};
use crate::device_id::DeviceId;
use crate::engine::{Conflict, FileMeta, Resolution, SyncEngine, SyncEvent};
use crate::folder::Folder;
use crate::frame::Message;
use crate::names;
use crate::needs::{Decision, decide};
use crate::node::PeerConnection;
use crate::pathsafe;
use crate::proto::{self, ErrorCode, FileInfo, FileInfoType, FolderType};
use crate::puller::{Ctx, Puller, Router, record};
use crate::scan::{Block, LocalEntry};
use crate::session::{BATCH_FILES, MAX_PEER_FILES, SLICE};
use crate::vector::{self, bump, merge};
use crate::{Error, Result};

/// A batch of an index message stays under this many encoded bytes.
const BATCH_BYTES: usize = 4 * 1024 * 1024;

struct FolderSession {
    folder: Arc<Folder>,
    remote_index_id: u64,
    sent_seq: i64,
    puller: Puller,
    needs_dirty: bool,
    index_seen: bool,
    reported_up_to_date: bool,
    dir_deletes: Vec<FileInfo>,
    /// Remote versions the resolver deferred: not asked again until they change.
    deferred: HashMap<String, Vec<(u64, u64)>>,
    /// The byte counters of this folder with the peer.
    traffic: Arc<crate::traffic::PeerTraffic>,
}

/// Where a connection was with a folder the engine replaced.
struct Carried {
    seen: bool,
    remote_index_id: u64,
    sent_seq: i64,
    view: crate::folder::PeerView,
}

struct Session<'a> {
    engine: &'a SyncEngine,
    peer: DeviceId,
    folders: HashMap<String, FolderSession>,
    router: Router,
    remote: proto::ClusterConfig,
    seen_generation: u64,
}

pub(crate) fn run(engine: &SyncEngine, conn: &mut PeerConnection) -> Result<()> {
    let mut session = Session {
        engine,
        peer: conn.peer().device_id,
        folders: HashMap::new(),
        router: Router::default(),
        remote: conn.remote_cluster_config().clone(),
        seen_generation: crate::node::ConnectionHandler::generation(engine),
    };
    let result = session.main(conn);
    for fsn in session.folders.values_mut() {
        fsn.puller.abandon(&fsn.folder);
        for dir in fsn.dir_deletes.drain(..) {
            fsn.folder.release(&dir.name);
        }
        let _ = fsn.folder.save(engine.store.as_ref(), Duration::ZERO, true);
    }
    result
}

fn entries(folder: &proto::Folder, me: DeviceId, peer: DeviceId) -> ((u64, i64), (u64, i64)) {
    let pick = |id: DeviceId| {
        folder
            .devices
            .iter()
            .find(|d| d.id == id.as_bytes())
            .map_or((0, 0), |d| (d.index_id, d.max_sequence))
    };
    (pick(peer), pick(me))
}

impl Session<'_> {
    fn main(&mut self, conn: &mut PeerConnection) -> Result<()> {
        let cc = self.remote.clone();
        self.update_common(conn, &cc)?;
        loop {
            self.take_up_shared(conn)?;
            let message = conn.recv(SLICE)?;
            // Serving, pulling and merging go at the application's pace;
            // waiting for the next message does not hold a turn.
            let _turn = self.engine.turn();
            if let Some(message) = message {
                // Shared while this waited: first, see there.
                self.take_up_shared(conn)?;
                self.on_message(conn, message)?;
            }
            self.tick(conn)?;
        }
    }

    /// Folders shared since the last turn: the peer hears of them (our
    /// cluster config) before it gets their index, and they are taken up
    /// before the next message, which may already be the peer's index for
    /// them (one for a folder not taken up yet is lost).
    fn take_up_shared(&mut self, conn: &mut PeerConnection) -> Result<()> {
        let generation = crate::node::ConnectionHandler::generation(self.engine);
        if generation == self.seen_generation {
            return Ok(());
        }
        self.seen_generation = generation;
        conn.refresh_cluster_config()?;
        let cc = self.remote.clone();
        self.update_common(conn, &cc)
    }

    /// Folders both sides know, that we offer to this peer. New ones start
    /// with the index exchange; ones that are gone stop.
    fn update_common(
        &mut self,
        conn: &mut PeerConnection,
        cc: &proto::ClusterConfig,
    ) -> Result<()> {
        let me = self.engine.me;
        let mut keep = Vec::new();
        for rf in &cc.folders {
            let Some(folder) = self.engine.find_folder(&rf.id) else {
                continue;
            };
            if !folder.cfg.offered_to(self.peer) {
                continue;
            }
            keep.push(rf.id.clone());
            let (theirs, about_us) = entries(rf, me, self.peer);
            // A folder shared again (new settings) goes on with the engine's
            // new copy, where this connection was: the old one is let go.
            let carried = self.replaced(&rf.id, &folder);
            if let Some(existing) = self.folders.get_mut(&rf.id) {
                if existing.remote_index_id != theirs.0 {
                    existing.remote_index_id = theirs.0;
                    reset_view(&existing.folder, self.peer);
                    existing.needs_dirty = true;
                }
                continue;
            }
            // The peer's own index: continue where we were, or start over.
            let resumed = folder.with_db(|db| {
                if let Some(c) = &carried {
                    db.peers.insert(self.peer, c.view.clone());
                    db.dirty = true;
                    return c.seen;
                }
                let view = db.peers.entry(self.peer).or_default();
                if theirs.0 == 0 || view.index_id != theirs.0 || view.max_sequence > theirs.1 {
                    view.files.clear();
                    view.max_sequence = 0;
                    view.index_id = theirs.0;
                    false
                } else {
                    true
                }
            });
            let mut fsn = FolderSession {
                folder: Arc::clone(&folder),
                remote_index_id: carried.as_ref().map_or(theirs.0, |c| c.remote_index_id),
                sent_seq: 0,
                puller: Puller::default(),
                needs_dirty: true,
                // With a kept view the peer may have nothing new to send.
                index_seen: resumed,
                reported_up_to_date: false,
                dir_deletes: Vec::new(),
                deferred: HashMap::new(),
                traffic: self.engine.traffic.of(self.peer, &rf.id),
            };
            // Our index: only what the peer has not seen.
            let (start, held, files) = folder.with_db(|db| {
                let start = if let Some(c) = &carried {
                    c.sent_seq.min(db.max_sequence)
                } else if about_us.0 == db.index_id
                    && about_us.0 != 0
                    && about_us.1 <= db.max_sequence
                {
                    about_us.1
                } else {
                    0
                };
                let (files, held) = db.news_after(start);
                (start, held, files)
            });
            // A folder shared this very moment: the peer must know of it.
            conn.refresh_cluster_config()?;
            send_batches(conn, &rf.id, files, start == 0, start)?;
            fsn.sent_seq = held;
            self.folders.insert(rf.id.clone(), fsn);
        }
        let gone: Vec<String> = self
            .folders
            .keys()
            .filter(|k| !keep.contains(k))
            .cloned()
            .collect();
        for id in gone {
            if let Some(mut fsn) = self.folders.remove(&id) {
                fsn.puller.abandon(&fsn.folder);
            }
        }
        self.remote = cc.clone();
        Ok(())
    }

    /// When the engine shares `id` again (a new copy of the folder), lets
    /// this connection's session of the old copy go and says where it was.
    fn replaced(&mut self, id: &str, folder: &Arc<Folder>) -> Option<Carried> {
        if self
            .folders
            .get(id)
            .is_none_or(|f| Arc::ptr_eq(&f.folder, folder))
        {
            return None;
        }
        let mut old = self.folders.remove(id)?;
        old.puller.abandon(&old.folder);
        let view = old
            .folder
            .with_db(|db| db.peers.get(&self.peer).cloned())
            .unwrap_or_default();
        Some(Carried {
            seen: old.index_seen,
            remote_index_id: old.remote_index_id,
            sent_seq: old.sent_seq,
            view,
        })
    }

    fn on_message(&mut self, conn: &mut PeerConnection, message: Message) -> Result<()> {
        match message {
            Message::ClusterConfig(cc) => {
                self.update_common(conn, &cc)?;
            }
            Message::Index(index) => {
                if let Some(fsn) = self.folders.get_mut(&index.folder) {
                    fsn.take_index(self.engine, self.peer, index.files, true, 0)?;
                }
            }
            Message::IndexUpdate(update) => {
                if let Some(fsn) = self.folders.get_mut(&update.folder) {
                    fsn.take_index(
                        self.engine,
                        self.peer,
                        update.files,
                        false,
                        update.prev_sequence,
                    )?;
                }
            }
            Message::Request(request) => {
                let response = self.serve(&request);
                if let Some(fsn) = self.folders.get(&request.folder) {
                    fsn.traffic.add_sent(response.data.len());
                }
                conn.send(&Message::Response(response))?;
            }
            Message::Response(response) => {
                let Some(folder_id) = self.router.route.get(&response.id).cloned() else {
                    return Ok(());
                };
                if let Some(fsn) = self.folders.get_mut(&folder_id) {
                    fsn.traffic.add_received(response.data.len());
                    let folder = Arc::clone(&fsn.folder);
                    let mut ctx = Ctx {
                        engine: self.engine,
                        folder: &folder,
                        router: &mut self.router,
                        conn,
                    };
                    fsn.puller.on_response(&mut ctx, &response);
                }
            }
            Message::DownloadProgress(_) | Message::Ping | Message::Close(_) => {}
        }
        Ok(())
    }

    /// Answers a block request from our index, with data checked against it.
    fn serve(&self, request: &proto::Request) -> proto::Response {
        let (code, data) = match self.block_for(request) {
            Ok(data) => (ErrorCode::NoError, data),
            Err(code) => (code, Vec::new()),
        };
        proto::Response {
            id: request.id,
            data,
            code: code as i32,
        }
    }

    fn block_for(&self, request: &proto::Request) -> std::result::Result<Vec<u8>, ErrorCode> {
        let fsn = self
            .folders
            .get(&request.folder)
            .ok_or(ErrorCode::NoSuchFile)?;
        if names::check(&request.name).is_err()
            || request.offset < 0
            || request.size < 0
            || request.size as u32 > crate::scan::MAX_BLOCK
            || fsn.folder.ignore.is_ignored(&request.name, false)
        {
            return Err(ErrorCode::NoSuchFile);
        }
        let rec = fsn
            .folder
            .with_db(|db| db.files.get(&request.name).cloned())
            .ok_or(ErrorCode::NoSuchFile)?;
        if rec.deleted {
            return Err(ErrorCode::NoSuchFile);
        }
        if rec.r#type != FileInfoType::File as i32 {
            return Err(ErrorCode::InvalidFile);
        }
        if crate::scan::asks_for_empty_block(request.offset, request.size, &request.hash) {
            return if rec.size == 0 {
                Ok(Vec::new())
            } else {
                Err(ErrorCode::InvalidFile)
            };
        }
        let b = rec
            .blocks
            .iter()
            .find(|b| b.offset == request.offset)
            .ok_or(ErrorCode::NoSuchFile)?;
        let hash: [u8; 32] = b
            .hash
            .as_slice()
            .try_into()
            .map_err(|_| ErrorCode::InvalidFile)?;
        if i64::from(b.size) != i64::from(request.size)
            || (!request.hash.is_empty() && request.hash != b.hash)
        {
            return Err(ErrorCode::InvalidFile);
        }
        let entry = LocalEntry {
            name: rec.name.clone(),
            fs_rel: rec.name.split('/').collect(),
            is_dir: false,
            size: u64::try_from(rec.size).map_err(|_| ErrorCode::InvalidFile)?,
            mtime_s: rec.modified_s,
            mtime_ns: rec.modified_ns,
            block_size: 0,
            blocks: Vec::new(),
            version: 0,
            sequence: rec.sequence,
        };
        let block = Block {
            offset: request.offset as u64,
            size: request.size as u32,
            hash,
        };
        let result = match &fsn.folder.cfg.mapped {
            Some(map) => {
                let path = map.get(&rec.name).ok_or(ErrorCode::NoSuchFile)?;
                read_mapped(path, &entry, &block)
            }
            None => read_verified(&fsn.folder.cfg.path, &entry, &block),
        };
        if matches!(result, Err(ErrorCode::InvalidFile)) {
            // The file changed under the index: have it looked at soon.
            if let Ok(mut t) = fsn.folder.last_scan.lock() {
                *t = None;
            }
        }
        result
    }

    fn tick(&mut self, conn: &mut PeerConnection) -> Result<()> {
        let Self {
            engine,
            peer,
            folders,
            router,
            ..
        } = self;
        for fsn in folders.values_mut() {
            fsn.ship_local_changes(conn)?;
            fsn.plan_if_needed(engine, *peer);
            let folder = Arc::clone(&fsn.folder);
            {
                let mut ctx = Ctx {
                    engine,
                    folder: &folder,
                    router,
                    conn,
                };
                fsn.puller.pump(&mut ctx)?;
            }
            fsn.finish_up(engine, *peer);
        }
        Ok(())
    }
}

fn reset_view(folder: &Folder, peer: DeviceId) {
    folder.with_db(|db| {
        if let Some(view) = db.peers.get_mut(&peer) {
            view.files.clear();
            view.max_sequence = 0;
            view.index_id = 0;
            db.dirty = true;
        }
    });
}

/// Sends `files` as `Index` (first, when `as_index`) and `IndexUpdate`
/// messages, each batch small enough to stay far below the message limit.
fn send_batches(
    conn: &mut PeerConnection,
    folder: &str,
    files: Vec<FileInfo>,
    as_index: bool,
    mut prev: i64,
) -> Result<()> {
    let mut batches: Vec<Vec<FileInfo>> = Vec::new();
    let (mut current, mut size) = (Vec::new(), 0usize);
    for f in files {
        let f = crate::scan::complete_empty_file(f);
        size += f.encoded_len();
        current.push(f);
        if current.len() >= BATCH_FILES || size >= BATCH_BYTES {
            batches.push(std::mem::take(&mut current));
            size = 0;
        }
    }
    if !current.is_empty() {
        batches.push(current);
    }
    if batches.is_empty() && as_index {
        return conn.send(&Message::Index(proto::Index {
            folder: folder.to_string(),
            files: Vec::new(),
            last_sequence: 0,
        }));
    }
    for (n, batch) in batches.into_iter().enumerate() {
        let last = batch.last().map_or(0, |f| f.sequence);
        let message = if n == 0 && as_index {
            Message::Index(proto::Index {
                folder: folder.to_string(),
                files: batch,
                last_sequence: last,
            })
        } else {
            Message::IndexUpdate(proto::IndexUpdate {
                folder: folder.to_string(),
                files: batch,
                last_sequence: last,
                prev_sequence: prev,
            })
        };
        conn.send(&message)?;
        prev = last;
    }
    Ok(())
}

impl FolderSession {
    /// Sends records that got a sequence since the last message.
    fn ship_local_changes(&mut self, conn: &mut PeerConnection) -> Result<()> {
        let (files, held) = self.folder.with_db(|db| {
            if db.max_sequence > self.sent_seq {
                db.news_after(self.sent_seq)
            } else {
                (Vec::new(), self.sent_seq)
            }
        });
        if files.is_empty() {
            return Ok(());
        }
        send_batches(conn, &self.folder.cfg.id, files, false, self.sent_seq)?;
        self.sent_seq = held;
        Ok(())
    }

    /// Takes an `Index` (replaces what we hold of the peer's) or an
    /// `IndexUpdate` (amends it).
    fn take_index(
        &mut self,
        engine: &SyncEngine,
        peer: DeviceId,
        files: Vec<FileInfo>,
        replace: bool,
        prev: i64,
    ) -> Result<()> {
        let remote_index_id = self.remote_index_id;
        let folder_id = self.folder.cfg.id.clone();
        let mut skipped = Vec::new();
        let outcome = self.folder.with_db(|db| -> Result<()> {
            let view = db.peers.entry(peer).or_default();
            if replace {
                view.files.clear();
                view.max_sequence = 0;
                view.index_id = remote_index_id;
            } else if view.index_id != remote_index_id || (prev > view.max_sequence) {
                view.files.clear();
                view.max_sequence = 0;
                view.index_id = 0;
                db.dirty = true;
                return Err(Error::Protocol(
                    "an index update that does not follow the last one".into(),
                ));
            }
            for f in files {
                view.max_sequence = view.max_sequence.max(f.sequence);
                if let Err(e) = names::check(&f.name) {
                    skipped.push((f.name.clone(), e.to_string()));
                    continue;
                }
                if view.files.len() >= MAX_PEER_FILES && !view.files.contains_key(&f.name) {
                    return Err(Error::TooBig("the other side's index is too big".into()));
                }
                view.files.insert(f.name.clone(), f);
            }
            db.dirty = true;
            Ok(())
        });
        for (name, reason) in skipped {
            engine.emit(SyncEvent::Skipped {
                folder: folder_id.clone(),
                name,
                reason,
            });
        }
        outcome?;
        self.index_seen = true;
        self.needs_dirty = true;
        self.reported_up_to_date = false;
        Ok(())
    }

    /// Decides what the peer's index asks of us, and queues it.
    fn plan_if_needed(&mut self, engine: &SyncEngine, peer: DeviceId) {
        let kind = self.folder.cfg.kind;
        if kind == FolderType::SendOnly {
            self.needs_dirty = false;
            return;
        }
        let now = Instant::now();
        let before = self.puller.failed.len();
        self.puller.failed.retain(|_, until| *until > now);
        if self.puller.failed.len() != before {
            self.needs_dirty = true;
        }
        if !self.needs_dirty || !self.index_seen {
            return;
        }
        self.needs_dirty = false;
        let folder = Arc::clone(&self.folder);
        let candidates: Vec<FileInfo> = folder.with_db(|db| {
            let Some(view) = db.peers.get(&peer) else {
                return Vec::new();
            };
            let mut list: Vec<FileInfo> = view
                .files
                .values()
                .filter(|r| !(r.deleted && folder.cfg.keep_deleted))
                .filter(|r| decide(r, db.files.get(&r.name)) != Decision::Skip)
                .cloned()
                .collect();
            list.sort_by(|a, b| a.name.cmp(&b.name));
            list
        });
        let total: u64 = candidates
            .iter()
            .map(|r| u64::try_from(r.size).unwrap_or(0))
            .sum();
        if total > engine.cfg.max_pull_bytes {
            engine.emit(SyncEvent::FolderError {
                folder: folder.cfg.id.clone(),
                reason: format!(
                    "the other side offers {} MB, over the limit of {} MB",
                    total / 1_000_000,
                    engine.cfg.max_pull_bytes / 1_000_000
                ),
            });
            return;
        }
        for remote in candidates {
            if self.puller.failed.contains_key(&remote.name)
                || self.puller.waiting.iter().any(|w| w.name == remote.name)
                || folder.ignore.is_ignored(
                    &remote.name,
                    remote.r#type == FileInfoType::Directory as i32,
                )
                || folder
                    .cfg
                    .max_file
                    .is_some_and(|max| u64::try_from(remote.size).map_or(true, |s| s > max))
            {
                continue;
            }
            if self.deferred.get(&remote.name) == Some(&meta_version(&remote)) {
                continue;
            }
            self.act(engine, peer, remote);
        }
        if !self.puller.is_idle() || !self.dir_deletes.is_empty() {
            self.reported_up_to_date = false;
        }
    }

    /// One name: take it, look at the local state once more, and act.
    fn act(&mut self, engine: &SyncEngine, peer: DeviceId, remote: FileInfo) {
        let folder = Arc::clone(&self.folder);
        let name = remote.name.clone();
        if !folder.claim(&name) {
            // Another connection is working on it: look again later.
            self.needs_dirty = true;
            return;
        }
        // Something may have changed on this device since the last scan.
        if let Err(e) = folder.refresh_one(&name, &engine.cancel) {
            folder.release(&name);
            engine.emit(SyncEvent::PullFailed {
                folder: folder.cfg.id.clone(),
                name,
                reason: e.to_string(),
            });
            return;
        }
        let local = folder.with_db(|db| db.files.get(&name).cloned());
        match decide(&remote, local.as_ref()) {
            Decision::Skip => folder.release(&name),
            Decision::Adopt => {
                if let Some(mut rec) = local {
                    rec.version = Some(merge(rec.version.as_ref(), remote.version.as_ref()));
                    folder.with_db(|db| db.put_local(rec));
                }
                folder.release(&name);
            }
            Decision::Apply => self.apply(engine, remote),
            Decision::Conflict => {
                if let Some(local) = local {
                    self.conflict(engine, peer, remote, &local);
                } else {
                    folder.release(&name);
                }
            }
        }
    }

    fn apply(&mut self, engine: &SyncEngine, remote: FileInfo) {
        let folder = Arc::clone(&self.folder);
        let rel: PathBuf = remote.name.split('/').collect();
        let path = folder.cfg.path.join(&rel);
        let is_dir = remote.r#type == FileInfoType::Directory as i32;
        let fail = |why: String| {
            folder.release(&remote.name);
            engine.emit(SyncEvent::PullFailed {
                folder: folder.cfg.id.clone(),
                name: remote.name.clone(),
                reason: why,
            });
        };
        if let Err(e) = pathsafe::refuse_links(&folder.cfg.path, &rel) {
            return fail(e.to_string());
        }
        if remote.deleted && folder.cfg.keep_deleted {
            folder.release(&remote.name);
            return;
        }
        if remote.deleted {
            if is_dir {
                self.dir_deletes.push(remote);
                return;
            }
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return fail(e.to_string()),
            }
            let mut rec = remote.clone();
            rec.sequence = 0;
            folder.with_db(|db| db.put_local(rec));
            folder.release(&remote.name);
            engine.emit(SyncEvent::Removed {
                folder: folder.cfg.id.clone(),
                name: remote.name.clone(),
            });
            return;
        }
        if is_dir {
            // A file in the way of a directory is superseded by it.
            if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                let _ = fs::remove_file(&path);
            }
            if let Err(e) = fs::create_dir_all(&path) {
                return fail(e.to_string());
            }
            record(&folder, &remote, &path);
            folder.release(&remote.name);
            return;
        }
        if fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) && fs::remove_dir(&path).is_err() {
            return fail("a folder with files is where this file belongs".into());
        }
        self.puller.waiting.push_back(remote);
    }

    fn conflict(
        &mut self,
        engine: &SyncEngine,
        peer: DeviceId,
        remote: FileInfo,
        local: &FileInfo,
    ) {
        let folder = Arc::clone(&self.folder);
        let name = remote.name.clone();
        if folder.cfg.kind == FolderType::ReceiveOnly {
            // A receive-only folder never wins: the peer's state is taken.
            return self.apply(engine, remote);
        }
        let conflict = Conflict {
            folder: folder.cfg.id.clone(),
            name: name.clone(),
            local: FileMeta::of(local),
            remote: FileMeta::of(&remote),
            remote_device: peer,
            local_path: folder.cfg.path.join(name.split('/').collect::<PathBuf>()),
            local_device: engine.me.short(),
        };
        let resolution = engine.resolver.resolve(&conflict);
        let how = match &resolution {
            Resolution::KeepLocal => "kept this device's version",
            Resolution::TakeRemote => "took the other device's version",
            Resolution::KeepBoth => "kept a copy of this device's version",
            Resolution::Merged(_) => "merged by the app",
            Resolution::Defer => "left for the other device to settle",
        };
        engine.emit(SyncEvent::Conflict {
            folder: folder.cfg.id.clone(),
            name: name.clone(),
            how: how.to_string(),
        });
        match resolution {
            Resolution::Defer => {
                self.deferred.insert(name.clone(), meta_version(&remote));
                folder.release(&name);
            }
            Resolution::KeepLocal => {
                let mut rec = local.clone();
                rec.version = Some(bump(
                    Some(&merge(local.version.as_ref(), remote.version.as_ref())),
                    engine.me.short(),
                    vector::now_secs(),
                ));
                folder.with_db(|db| db.put_local(rec));
                folder.release(&name);
            }
            Resolution::TakeRemote => self.apply(engine, remote),
            Resolution::KeepBoth => {
                if !local.deleted
                    && local.r#type == FileInfoType::File as i32
                    && let Err(e) = copy_aside(engine, &folder, local)
                {
                    folder.release(&name);
                    engine.emit(SyncEvent::PullFailed {
                        folder: folder.cfg.id.clone(),
                        name,
                        reason: format!("could not keep a copy: {e}"),
                    });
                    return;
                }
                self.apply(engine, remote);
            }
            Resolution::Merged(bytes) => {
                let merged = merge(local.version.as_ref(), remote.version.as_ref());
                match write_merged(engine, &folder, &name, &bytes, &merged) {
                    Ok(()) => engine.emit(SyncEvent::Pulled {
                        folder: folder.cfg.id.clone(),
                        name: name.clone(),
                        bytes: bytes.len() as u64,
                    }),
                    Err(e) => engine.emit(SyncEvent::PullFailed {
                        folder: folder.cfg.id.clone(),
                        name: name.clone(),
                        reason: e.to_string(),
                    }),
                }
                folder.release(&name);
            }
        }
    }

    /// Deletes directories once their files are gone, deepest first; saves
    /// the index; reports when nothing is left to do.
    fn finish_up(&mut self, engine: &SyncEngine, peer: DeviceId) {
        let folder = Arc::clone(&self.folder);
        if self.puller.is_idle() && !self.dir_deletes.is_empty() {
            let mut dirs = std::mem::take(&mut self.dir_deletes);
            dirs.sort_by(|a, b| b.name.cmp(&a.name));
            for remote in dirs {
                let path = folder
                    .cfg
                    .path
                    .join(remote.name.split('/').collect::<PathBuf>());
                match fs::remove_dir(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        // Not empty (ignored files inside?): kept, tried again later.
                        folder.release(&remote.name);
                        self.puller
                            .failed
                            .insert(remote.name.clone(), Instant::now() + engine.cfg.retry_after);
                        engine.emit(SyncEvent::PullFailed {
                            folder: folder.cfg.id.clone(),
                            name: remote.name.clone(),
                            reason: format!("the folder was kept: {e}"),
                        });
                        continue;
                    }
                }
                let mut rec = remote.clone();
                rec.sequence = 0;
                folder.with_db(|db| db.put_local(rec));
                folder.release(&remote.name);
                engine.emit(SyncEvent::Removed {
                    folder: folder.cfg.id.clone(),
                    name: remote.name.clone(),
                });
            }
            self.needs_dirty = true;
        }
        let _ = folder.save(engine.store.as_ref(), engine.cfg.save_gap, false);
        if self.index_seen
            && self.puller.is_idle()
            && self.dir_deletes.is_empty()
            && !self.needs_dirty
            && self.puller.failed.is_empty()
            && !self.reported_up_to_date
        {
            self.reported_up_to_date = true;
            engine.emit(SyncEvent::UpToDate {
                folder: folder.cfg.id.clone(),
                peer,
            });
        }
    }
}

fn meta_version(info: &FileInfo) -> Vec<(u64, u64)> {
    FileMeta::of(info).version
}

// ---- conflict files ----------------------------------------------------------------

fn civil(secs: i64) -> (i64, i64, i64, i64, i64, i64) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, rem / 3600, rem % 3600 / 60, rem % 60)
}

/// `dir/name.sync-conflict-20260102-150405-ABCDEFG.ext`
pub(crate) fn conflict_name(name: &str, secs: i64, device: DeviceId) -> String {
    let (dir, file) = name.rsplit_once('/').map_or(("", name), |(d, f)| (d, f));
    let (stem, ext) = match file.rfind('.') {
        Some(at) if at > 0 => (&file[..at], &file[at..]),
        _ => (file, ""),
    };
    let when = civil(secs);
    let tag = format!(
        "{stem}.sync-conflict-{:04}{:02}{:02}-{:02}{:02}{:02}-{}{ext}",
        when.0,
        when.1,
        when.2,
        when.3,
        when.4,
        when.5,
        device.short_text()
    );
    if dir.is_empty() {
        tag
    } else {
        format!("{dir}/{tag}")
    }
}

fn copy_aside(engine: &SyncEngine, folder: &Folder, local: &FileInfo) -> Result<()> {
    let copy = conflict_name(&local.name, local.modified_s, engine.me);
    names::check(&copy).map_err(|e| Error::Config(e.to_string()))?;
    let from = folder
        .cfg
        .path
        .join(local.name.split('/').collect::<PathBuf>());
    let rel: PathBuf = copy.split('/').collect();
    pathsafe::refuse_links(&folder.cfg.path, &rel)?;
    fs::copy(&from, folder.cfg.path.join(&rel))?;
    folder.refresh_one(&copy, &engine.cancel)?;
    Ok(())
}

fn write_merged(
    engine: &SyncEngine,
    folder: &Folder,
    name: &str,
    bytes: &[u8],
    merged: &proto::Vector,
) -> Result<()> {
    let rel: PathBuf = name.split('/').collect();
    pathsafe::refuse_links(&folder.cfg.path, &rel)?;
    let path = folder.cfg.path.join(&rel);
    let part = crate::blocks::part_path(&path);
    // Written and flushed through one handle with write access: Windows
    // refuses to flush a file opened only for reading.
    let mut file = fs::File::create(&part)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&part, &path)?;
    folder.refresh_one(name, &engine.cancel)?;
    folder.with_db(|db| {
        if let Some(mut rec) = db.files.get(name).cloned() {
            rec.version = Some(bump(Some(merged), engine.me.short(), vector::now_secs()));
            db.put_local(rec);
        }
    });
    Ok(())
}
