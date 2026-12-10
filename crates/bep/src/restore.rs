//! The receive-only side: take the other side's index, check every entry,
//! request the missing blocks (several at once), verify each block against
//! the hash in the index, write to `name.part` and rename into place.
//! Nothing is written outside the target directory and no link is ever
//! followed or created.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rand::Rng as _;
use sha2::{Digest, Sha256};

use crate::blocks::{Item, block_matches, holds_all, part_path, plan_entry};
use crate::config::{CancelToken, Config, Event, Report};
use crate::frame::Message;
use crate::link::Link;
use crate::pathsafe;
use crate::proto::{self, ErrorCode, FolderType};
use crate::session::{self, PeerIndex, SLICE};
use crate::{Error, Result};

/// A block may be asked for again this many times after a bad answer.
const MAX_TRIES: u32 = 3;
/// The most bytes asked for and not yet answered.
const MAX_INFLIGHT_BYTES: u64 = 32 * 1024 * 1024;
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// The entries worth fetching, in name order, and the ones left out.
fn plan(peer: &PeerIndex, max_bytes: u64) -> Result<(Vec<Item>, Vec<String>)> {
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    let mut seen = HashSet::new();
    let mut names: Vec<&String> = peer.files.keys().collect();
    names.sort();
    let mut total = 0u64;
    for name in names {
        let info = &peer.files[name];
        if info.deleted || info.invalid {
            continue;
        }
        match plan_entry(info) {
            Ok(item) => {
                if !seen.insert(item.name.to_lowercase()) {
                    skipped.push(format!(
                        "{} (same name as another entry apart from case)",
                        item.name
                    ));
                    continue;
                }
                total = total.saturating_add(item.size);
                items.push(item);
            }
            Err(why) => skipped.push(format!("{name} ({why})")),
        }
    }
    if total > max_bytes {
        return Err(Error::TooBig(format!(
            "the folder holds {} MB, over the limit of {} MB",
            total / 1_000_000,
            max_bytes / 1_000_000
        )));
    }
    Ok((items, skipped))
}

#[derive(Debug, Clone, Copy)]
struct Task {
    item: usize,
    block: usize,
    tries: u32,
}

struct OpenFile {
    file: File,
    missing: usize,
}

struct Download<'a> {
    config: &'a Config,
    items: &'a [Item],
    open: HashMap<usize, OpenFile>,
    failed_items: HashSet<usize>,
    queue: VecDeque<Task>,
    pending: HashMap<i32, Task>,
    inflight: u64,
    next_item: usize,
    next_id: i32,
    report: Report,
    bytes_done: u64,
    files_done: usize,
    last_progress: Instant,
}

fn fail_io(name: &str, e: &std::io::Error) -> String {
    format!("{name}: {e}")
}

impl<'a> Download<'a> {
    fn new(config: &'a Config, items: &'a [Item], report: Report) -> Self {
        Self {
            config,
            items,
            open: HashMap::new(),
            failed_items: HashSet::new(),
            queue: VecDeque::new(),
            pending: HashMap::new(),
            inflight: 0,
            next_item: 0,
            next_id: 1,
            report,
            bytes_done: 0,
            files_done: 0,
            last_progress: Instant::now(),
        }
    }

    fn total_files(&self) -> usize {
        self.items.iter().filter(|i| !i.is_dir).count()
    }

    fn total_bytes(&self) -> u64 {
        self.items.iter().map(|i| i.size).sum()
    }

    fn progress(&mut self, events: &mut dyn FnMut(Event), force: bool) {
        if force || self.last_progress.elapsed() >= PROGRESS_EVERY {
            self.last_progress = Instant::now();
            events(Event::Progress {
                files_done: self.files_done,
                files_total: self.total_files(),
                bytes_done: self.bytes_done,
                bytes_total: self.total_bytes(),
            });
        }
    }

    fn fail(&mut self, item: usize, why: &str) {
        if self.failed_items.insert(item) {
            self.report
                .failed
                .push(format!("{} ({why})", self.items[item].name));
        }
        self.open.remove(&item);
        self.queue.retain(|t| t.item != item);
    }

    fn final_path(&self, item: &Item) -> PathBuf {
        self.config.dir.join(&item.rel)
    }

    fn make_dir(&self, item: &Item) -> std::io::Result<()> {
        pathsafe::refuse_links(&self.config.dir, &item.rel)?;
        fs::create_dir_all(self.final_path(item))
    }

    /// Makes the parent directories of a file, refusing links on the way.
    fn make_parents(&self, item: &Item) -> std::io::Result<()> {
        pathsafe::refuse_links(&self.config.dir, &item.rel)?;
        if let Some(parent) = self.final_path(item).parent() {
            fs::create_dir_all(parent)?;
        }
        Ok(())
    }

    /// Opens the `.part` file and queues the blocks it does not hold yet.
    /// Returns false when the file is complete already.
    fn prepare(&mut self, index: usize, events: &mut dyn FnMut(Event)) -> std::io::Result<()> {
        let item = &self.items[index];
        self.make_parents(item)?;
        let path = self.final_path(item);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && meta.len() == item.size => {
                if holds_all(&mut File::open(&path)?, &item.blocks)? {
                    self.bytes_done += item.size;
                    self.files_done += 1;
                    self.progress(events, false);
                    return Ok(());
                }
            }
            Ok(meta) if meta.is_dir() || meta.file_type().is_symlink() => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "something else is there",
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
                    "something else is there",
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
        let mut missing = Vec::new();
        for (n, block) in item.blocks.iter().enumerate() {
            if existed && block_matches(&mut file, block)? {
                self.bytes_done += u64::from(block.size);
            } else {
                missing.push(n);
            }
        }
        if missing.is_empty() {
            self.finish(index, file, events)?;
            return Ok(());
        }
        for &block in &missing {
            self.queue.push_back(Task {
                item: index,
                block,
                tries: 0,
            });
        }
        self.open.insert(
            index,
            OpenFile {
                file,
                missing: missing.len(),
            },
        );
        Ok(())
    }

    fn finish(
        &mut self,
        index: usize,
        file: File,
        events: &mut dyn FnMut(Event),
    ) -> std::io::Result<()> {
        let item = &self.items[index];
        if let Some(time) = item.mtime {
            // A time that cannot be set is not worth failing the file for.
            let _ = file.set_modified(time);
        }
        file.sync_all()?;
        drop(file);
        let path = self.final_path(item);
        pathsafe::refuse_links(&self.config.dir, &item.rel)?;
        fs::rename(part_path(&path), &path)?;
        self.files_done += 1;
        self.report.files_transferred += 1;
        self.progress(events, true);
        Ok(())
    }

    /// The next block to ask for, getting the next file ready when the
    /// queue runs dry. `None` when nothing is left to ask for.
    fn next_task(&mut self, events: &mut dyn FnMut(Event)) -> Option<Task> {
        loop {
            if let Some(task) = self.queue.pop_front() {
                if self.failed_items.contains(&task.item) {
                    continue;
                }
                return Some(task);
            }
            if self.next_item >= self.items.len() {
                return None;
            }
            let index = self.next_item;
            self.next_item += 1;
            let item = &self.items[index];
            if item.is_dir || item.blocks.is_empty() {
                if let Err(e) = self.make_empty(index) {
                    let why = fail_io(&item.name, &e);
                    self.fail(index, &why);
                } else {
                    self.files_done += usize::from(!item.is_dir);
                    self.progress(events, false);
                }
            } else if let Err(e) = self.prepare(index, events) {
                let why = e.to_string();
                self.fail(index, &why);
            }
        }
    }

    /// Asks for queued blocks until the window is full.
    fn request_more(&mut self, link: &mut Link, events: &mut dyn FnMut(Event)) -> Result<()> {
        let window = self.config.tuning.window_requests.max(1);
        while self.pending.len() < window && self.inflight < MAX_INFLIGHT_BYTES {
            let Some(task) = self.next_task(events) else {
                break;
            };
            let id = self.next_id;
            self.next_id = if id == i32::MAX { 1 } else { id + 1 };
            let item = &self.items[task.item];
            let block = &item.blocks[task.block];
            link.send(&Message::Request(proto::Request {
                id,
                folder: self.config.folder_id.clone(),
                name: item.name.clone(),
                offset: block.offset as i64,
                size: block.size as i32,
                hash: block.hash.to_vec(),
                from_temporary: false,
                block_no: task.block as i32,
            }))?;
            self.inflight += u64::from(block.size);
            self.pending.insert(id, task);
        }
        Ok(())
    }

    /// A directory, or a file with no blocks (empty): created in place.
    fn make_empty(&mut self, index: usize) -> std::io::Result<()> {
        let item = &self.items[index];
        if item.is_dir {
            return self.make_dir(item);
        }
        self.make_parents(item)?;
        let path = self.final_path(item);
        let part = part_path(&path);
        File::create(&part)?;
        fs::rename(part, &path)?;
        self.report.files_transferred += 1;
        Ok(())
    }

    fn on_response(&mut self, response: &proto::Response, events: &mut dyn FnMut(Event)) {
        let Some(task) = self.pending.remove(&response.id) else {
            return;
        };
        let block = &self.items[task.item].blocks[task.block];
        self.inflight = self.inflight.saturating_sub(u64::from(block.size));
        if self.failed_items.contains(&task.item) {
            return;
        }
        if response.code != ErrorCode::NoError as i32 {
            let why = match ErrorCode::try_from(response.code) {
                Ok(ErrorCode::NoSuchFile) => "the other side no longer has it",
                Ok(ErrorCode::InvalidFile) => "the other side's copy changed",
                _ => "the other side could not read it",
            };
            self.fail(task.item, why);
            return;
        }
        let good = response.data.len() == block.size as usize
            && Sha256::digest(&response.data).as_slice() == block.hash;
        if !good {
            if task.tries + 1 >= MAX_TRIES {
                self.fail(task.item, "a block failed its check three times");
            } else {
                self.queue.push_front(Task {
                    tries: task.tries + 1,
                    ..task
                });
            }
            return;
        }
        let size = block.size;
        let offset = block.offset;
        let Some(open) = self.open.get_mut(&task.item) else {
            return;
        };
        let written = open
            .file
            .seek(SeekFrom::Start(offset))
            .and_then(|_| open.file.write_all(&response.data));
        if let Err(e) = written {
            let why = e.to_string();
            self.fail(task.item, &why);
            return;
        }
        open.missing -= 1;
        self.bytes_done += u64::from(size);
        self.report.bytes_transferred += u64::from(size);
        if open.missing > 0 {
            self.progress(events, false);
        } else if let Some(done) = self.open.remove(&task.item)
            && let Err(e) = self.finish(task.item, done.file, events)
        {
            let why = e.to_string();
            self.fail(task.item, &why);
        }
    }

    fn all_done(&self) -> bool {
        self.pending.is_empty() && self.queue.is_empty() && self.next_item >= self.items.len()
    }
}

/// Waits for the other side's whole index of the folder.
fn collect_index(
    link: &mut Link,
    config: &Config,
    announced: session::PeerFolder,
) -> Result<PeerIndex> {
    let mut peer = PeerIndex::default();
    let started = Instant::now();
    let mut quiet_since = Instant::now();
    loop {
        if peer.messages > 0
            && announced.max_sequence > 0
            && peer.max_sequence >= announced.max_sequence
        {
            return Ok(peer);
        }
        let Some(message) = link.recv(SLICE)? else {
            if peer.messages > 0 && quiet_since.elapsed() >= config.tuning.settle {
                return Ok(peer);
            }
            if peer.messages == 0 && started.elapsed() >= config.tuning.folder_wait {
                return Err(Error::NothingOffered(config.folder_id.clone()));
            }
            continue;
        };
        quiet_since = Instant::now();
        match peer.take(&config.folder_id, message)? {
            Some(Message::Request(r)) => {
                link.send(&Message::Response(proto::Response {
                    id: r.id,
                    data: Vec::new(),
                    code: ErrorCode::NoSuchFile as i32,
                }))?;
            }
            Some(Message::Close(c)) => return Err(Error::Closed(session::close_reason(&c))),
            _ => {}
        }
    }
}

pub(crate) fn run_once(
    config: &Config,
    events: &mut dyn FnMut(Event),
    cancel: &CancelToken,
) -> Result<Report> {
    let (mut link, _peer) = session::dial(config, cancel, events)?;
    let index_id: u64 = rand::thread_rng().r#gen::<u64>().max(1);
    link.send(&Message::ClusterConfig(session::cluster_config(
        config,
        FolderType::ReceiveOnly,
        index_id,
        0,
    )))?;
    let announced = session::await_folder(&mut link, config, events)?;
    link.send(&Message::Index(proto::Index {
        folder: config.folder_id.clone(),
        files: Vec::new(),
        last_sequence: 0,
    }))?;
    let peer = collect_index(&mut link, config, announced)?;
    let (items, skipped) = plan(&peer, config.tuning.max_restore_bytes)?;
    if items.is_empty() && skipped.is_empty() {
        return Err(Error::NothingOffered(config.folder_id.clone()));
    }
    fs::create_dir_all(&config.dir)?;
    let report = Report {
        files: items.iter().filter(|i| !i.is_dir).count(),
        directories: items.iter().filter(|i| i.is_dir).count(),
        bytes: items.iter().map(|i| i.size).sum(),
        skipped,
        attempts: 1,
        ..Report::default()
    };
    let mut download = Download::new(config, &items, report);
    download.progress(events, true);
    let outcome = fetch_all(&mut link, &mut download, events);
    match outcome {
        Ok(()) => {
            let mut report = download.report;
            report.complete = report.failed.is_empty() && report.skipped.is_empty();
            link.close("done");
            events(Event::UpToDate);
            Ok(report)
        }
        Err(Error::Cancelled) => {
            link.close("stopped");
            Err(Error::Cancelled)
        }
        Err(e) => Err(e),
    }
}

fn fetch_all(
    link: &mut Link,
    download: &mut Download<'_>,
    events: &mut dyn FnMut(Event),
) -> Result<()> {
    loop {
        download.request_more(link, events)?;
        if download.all_done() {
            return Ok(());
        }
        match link.recv(SLICE)? {
            Some(Message::Response(r)) => download.on_response(&r, events),
            Some(Message::Request(r)) => link.send(&Message::Response(proto::Response {
                id: r.id,
                data: Vec::new(),
                code: ErrorCode::NoSuchFile as i32,
            }))?,
            Some(Message::Close(c)) => return Err(Error::Closed(session::close_reason(&c))),
            _ => {}
        }
    }
}
