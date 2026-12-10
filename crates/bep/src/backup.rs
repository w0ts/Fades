//! The send-only side: announce the folder, send the index, answer block
//! requests with data that is checked against the index, and finish when the
//! other side's own index shows every file.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use rand::Rng as _;

use crate::blocks::read_verified;
use crate::config::{Config, Event, Report};
use crate::frame::Message;
use crate::link::Link;
use crate::names;
use crate::proto::{self, ErrorCode, FileInfo, FolderType};
use crate::scan::{LocalEntry, MAX_BLOCK, Scan};
use crate::session::{self, BATCH_FILES, PeerIndex, SLICE};
use crate::{Error, Result};

/// One attempt: connect, send, serve until confirmed or settled.
pub(crate) fn run_once(
    config: &Config,
    scan: &Scan,
    link_events: &mut dyn FnMut(Event),
    cancel: &crate::config::CancelToken,
) -> Result<Report> {
    let (mut link, _peer) = session::dial(config, cancel, link_events)?;
    let me = config.identity.device_id().short();
    let index_id: u64 = rand::thread_rng().r#gen::<u64>().max(1);
    let max_sequence = scan.entries.last().map_or(0, |e| e.sequence);
    link.send(&Message::ClusterConfig(session::cluster_config(
        config,
        FolderType::SendOnly,
        index_id,
        max_sequence,
    )))?;
    session::await_folder(&mut link, config, link_events)?;
    send_index(&mut link, config, scan, me)?;
    let mut run = Serving::new(config, scan, me);
    run.report_pending(link_events);
    let result = run.serve(&mut link, link_events);
    match &result {
        Ok(_) => link.close("done"),
        Err(Error::Cancelled) => link.close("stopped"),
        Err(_) => {}
    }
    result
}

fn send_index(link: &mut Link, config: &Config, scan: &Scan, me: u64) -> Result<()> {
    let infos: Vec<FileInfo> = scan.entries.iter().map(|e| e.to_file_info(me)).collect();
    let mut sent_up_to = 0i64;
    let mut first = true;
    for batch in infos.chunks(BATCH_FILES) {
        let last = batch.last().map_or(0, |f| f.sequence);
        let message = if first {
            Message::Index(proto::Index {
                folder: config.folder_id.clone(),
                files: batch.to_vec(),
                last_sequence: last,
            })
        } else {
            Message::IndexUpdate(proto::IndexUpdate {
                folder: config.folder_id.clone(),
                files: batch.to_vec(),
                last_sequence: last,
                prev_sequence: sent_up_to,
            })
        };
        link.send(&message)?;
        sent_up_to = last;
        first = false;
    }
    Ok(())
}

struct Serving<'a> {
    config: &'a Config,
    scan: &'a Scan,
    me: u64,
    by_name: HashMap<&'a str, &'a LocalEntry>,
    peer: PeerIndex,
    served_names: HashSet<String>,
    bytes_served: u64,
    last_pending: Option<(usize, u64)>,
}

impl<'a> Serving<'a> {
    fn new(config: &'a Config, scan: &'a Scan, me: u64) -> Self {
        Self {
            config,
            scan,
            me,
            by_name: scan.entries.iter().map(|e| (e.name.as_str(), e)).collect(),
            peer: PeerIndex::default(),
            served_names: HashSet::new(),
            bytes_served: 0,
            last_pending: None,
        }
    }

    fn is_confirmed(&self, ours: &LocalEntry) -> bool {
        let Some(theirs) = self.peer.files.get(&ours.name) else {
            return false;
        };
        let counter_ok = theirs.version.as_ref().is_some_and(|v| {
            v.counters
                .iter()
                .any(|c| c.id == self.me && c.value >= ours.version)
        });
        !theirs.deleted
            && !theirs.invalid
            && session::is_directory(theirs) == ours.is_dir
            && (ours.is_dir || theirs.size == ours.size as i64)
            && counter_ok
    }

    /// (files, bytes) the other side still lacks.
    fn pending(&self) -> (usize, u64) {
        self.scan
            .entries
            .iter()
            .filter(|e| !self.is_confirmed(e))
            .fold((0, 0), |(n, b), e| (n + 1, b + e.size))
    }

    fn report_pending(&mut self, events: &mut dyn FnMut(Event)) {
        let now = self.pending();
        if self.last_pending != Some(now) {
            self.last_pending = Some(now);
            if now.0 > 0 {
                events(Event::FilesToSend {
                    files: now.0,
                    bytes: now.1,
                });
            }
        }
    }

    fn report(&self, complete: bool) -> Report {
        let files = self.scan.entries.iter().filter(|e| !e.is_dir).count();
        Report {
            files,
            directories: self.scan.entries.len() - files,
            bytes: self.scan.entries.iter().map(|e| e.size).sum(),
            bytes_transferred: self.bytes_served,
            files_transferred: self.served_names.len(),
            complete,
            skipped: self.scan.skipped.clone(),
            failed: Vec::new(),
            attempts: 1,
        }
    }

    fn serve(&mut self, link: &mut Link, events: &mut dyn FnMut(Event)) -> Result<Report> {
        let mut quiet_since = Instant::now();
        loop {
            if self.pending().0 == 0 && self.peer.messages > 0 {
                events(Event::UpToDate);
                return Ok(self.report(true));
            }
            let Some(message) = link.recv(SLICE)? else {
                if quiet_since.elapsed() >= self.config.tuning.settle {
                    events(Event::UpToDate);
                    return Ok(self.report(false));
                }
                continue;
            };
            quiet_since = Instant::now();
            let Some(message) = self.peer.take(&self.config.folder_id, message)? else {
                self.report_pending(events);
                continue;
            };
            match message {
                Message::Request(request) => {
                    let response = self.answer(&request);
                    link.send(&Message::Response(response))?;
                }
                Message::Close(c) => return Err(Error::Closed(session::close_reason(&c))),
                Message::ClusterConfig(_)
                | Message::Response(_)
                | Message::DownloadProgress(_)
                | Message::Ping
                | Message::Index(_)
                | Message::IndexUpdate(_) => {}
            }
        }
    }

    fn answer(&mut self, request: &proto::Request) -> proto::Response {
        let (code, data) = match self.block_for(request) {
            Ok(data) => {
                self.bytes_served += data.len() as u64;
                self.served_names.insert(request.name.clone());
                (ErrorCode::NoError, data)
            }
            Err(code) => (code, Vec::new()),
        };
        proto::Response {
            id: request.id,
            data,
            code: code as i32,
        }
    }

    /// The bytes of one block, or the error code to answer with. The request
    /// name is only a key into our own index: it is never turned into a path.
    fn block_for(&self, request: &proto::Request) -> std::result::Result<Vec<u8>, ErrorCode> {
        if request.folder != self.config.folder_id
            || names::check(&request.name).is_err()
            || request.offset < 0
            || request.size < 0
            || request.size as u32 > MAX_BLOCK
        {
            return Err(ErrorCode::NoSuchFile);
        }
        let entry = self
            .by_name
            .get(request.name.as_str())
            .ok_or(ErrorCode::NoSuchFile)?;
        if entry.is_dir {
            return Err(ErrorCode::InvalidFile);
        }
        if crate::scan::asks_for_empty_block(request.offset, request.size, &request.hash) {
            return if entry.size == 0 {
                Ok(Vec::new())
            } else {
                Err(ErrorCode::InvalidFile)
            };
        }
        let block = entry
            .blocks
            .iter()
            .find(|b| b.offset == request.offset as u64)
            .ok_or(ErrorCode::NoSuchFile)?;
        if i64::from(block.size) != i64::from(request.size)
            || (!request.hash.is_empty() && request.hash != block.hash)
        {
            return Err(ErrorCode::InvalidFile);
        }
        read_verified(&self.config.dir, entry, block)
    }
}
