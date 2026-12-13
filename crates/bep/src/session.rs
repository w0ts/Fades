//! What both directions share: dialling, the greeting, the cluster
//! configuration, and following the other side's index.

use std::collections::HashMap;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::config::{CancelToken, Config, DEFAULT_PORT, Event};
use crate::device_id::DeviceId;
use crate::frame::Message;
use crate::link::Link;
use crate::proto::{self, Compression, Device, FileInfoType, Folder, FolderType};
use crate::{Error, Result, tls};

/// The slice of time a loop waits for a message before it looks around.
pub(crate) const SLICE: Duration = Duration::from_millis(200);
/// The most files one Index message carries.
pub(crate) const BATCH_FILES: usize = 500;
/// The most files the other side's index may hold.
pub(crate) const MAX_PEER_FILES: usize = 2_000_000;

/// `host:port` as typed: a missing port means 22000, a `tcp://` prefix is
/// ignored.
pub(crate) fn with_port(addr: &str) -> String {
    let addr = addr
        .trim()
        .trim_start_matches("tcp://")
        .trim_end_matches('/');
    if addr.parse::<SocketAddr>().is_ok() {
        return addr.to_string();
    }
    let port_given = match addr.rsplit_once(':') {
        Some((head, tail)) => {
            tail.parse::<u16>().is_ok() && (!head.contains(':') || head.ends_with(']'))
        }
        None => false,
    };
    if port_given {
        addr.to_string()
    } else if addr.contains(':') && !addr.starts_with('[') {
        format!("[{addr}]:{DEFAULT_PORT}")
    } else {
        format!("{addr}:{DEFAULT_PORT}")
    }
}

/// Connects to the first address that answers. Addresses of both families
/// are tried interleaved, IPv6 first, each attempt starting a quarter of a
/// second after the one before (the usual "happy eyeballs" order), so a
/// broken IPv6 path costs a fraction of a second, not the whole timeout.
pub(crate) fn connect_tcp(addr: &str, timeout: Duration) -> Result<TcpStream> {
    let all: Vec<SocketAddr> = addr.to_socket_addrs()?.collect();
    let targets = interleave_families(&all);
    match targets.as_slice() {
        [] => {
            return Err(Error::Config(format!("the address {addr} did not resolve")));
        }
        [one] => return TcpStream::connect_timeout(one, timeout).map_err(Error::Io),
        _ => {}
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let stagger = Duration::from_millis(250);
    for (n, target) in targets.iter().copied().enumerate() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(stagger * n as u32);
            // The receiver is gone once another attempt won.
            let _ = tx.send(TcpStream::connect_timeout(&target, timeout));
        });
    }
    drop(tx);
    let mut last = None;
    for outcome in rx {
        match outcome {
            Ok(stream) => return Ok(stream),
            Err(e) => last = Some(e),
        }
    }
    Err(last.map_or_else(
        || Error::Config(format!("the address {addr} did not resolve")),
        Error::Io,
    ))
}

/// IPv6 and IPv4 addresses taking turns, IPv6 first.
pub(crate) fn interleave_families(all: &[SocketAddr]) -> Vec<SocketAddr> {
    let mut v6 = all.iter().copied().filter(SocketAddr::is_ipv6);
    let mut v4 = all.iter().copied().filter(SocketAddr::is_ipv4);
    let mut out = Vec::with_capacity(all.len());
    loop {
        let (a, b) = (v6.next(), v4.next());
        if a.is_none() && b.is_none() {
            return out;
        }
        out.extend(a);
        out.extend(b);
    }
}

pub(crate) fn our_hello(config: &Config) -> proto::Hello {
    proto::Hello {
        device_name: config.device_name.clone(),
        client_name: "Fades".into(),
        client_version: env!("CARGO_PKG_VERSION").into(),
        num_connections: 1,
        timestamp: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as i64),
        role: String::new(),
    }
}

/// Connects, secures, and greets. Returns the link and the peer's name.
pub(crate) fn dial(
    config: &Config,
    cancel: &CancelToken,
    events: &mut dyn FnMut(Event),
) -> Result<(Link, String)> {
    let addr = with_port(&config.nas_addr);
    events(Event::Connecting { addr: addr.clone() });
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let tcp = connect_tcp(&addr, config.tuning.connect_timeout)?;
    let io = tls::connect(
        &config.identity,
        config.nas_device_id,
        tcp,
        config.tuning.handshake_timeout,
    )?;
    let mut link = Link::new(io, cancel.clone(), config.tuning.clone());
    let theirs = link.hello(&our_hello(config))?;
    let name = if theirs.device_name.is_empty() {
        theirs.client_name
    } else {
        theirs.device_name
    };
    events(Event::Connected {
        peer_name: name.clone(),
    });
    Ok((link, name))
}

/// Our `ClusterConfig`: one folder, both devices listed.
pub(crate) fn cluster_config(
    config: &Config,
    kind: FolderType,
    index_id: u64,
    max_sequence: i64,
) -> proto::ClusterConfig {
    let me = config.identity.device_id();
    let device = |id: DeviceId, name: &str, index_id: u64, max_sequence: i64| Device {
        id: id.as_bytes().to_vec(),
        name: name.to_string(),
        compression: Compression::Metadata as i32,
        cert_name: String::new(),
        index_id,
        max_sequence,
        ..Device::default()
    };
    proto::ClusterConfig {
        folders: vec![Folder {
            id: config.folder_id.clone(),
            label: if config.folder_label.is_empty() {
                config.folder_id.clone()
            } else {
                config.folder_label.clone()
            },
            r#type: kind as i32,
            stop_reason: 0,
            devices: vec![
                device(me, &config.device_name, index_id, max_sequence),
                device(config.nas_device_id, "", 0, 0),
            ],
        }],
        secondary: false,
    }
}

/// What the other side said about the folder in its `ClusterConfig`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PeerFolder {
    pub index_id: u64,
    pub max_sequence: i64,
}

fn read_peer_folder(config: &Config, cc: &proto::ClusterConfig) -> Option<PeerFolder> {
    let folder = cc.folders.iter().find(|f| f.id == config.folder_id)?;
    let theirs = folder
        .devices
        .iter()
        .find(|d| d.id == config.nas_device_id.as_bytes())
        .or_else(|| {
            folder
                .devices
                .iter()
                .filter(|d| d.id != config.identity.device_id().as_bytes())
                .max_by_key(|d| d.max_sequence)
        });
    Some(theirs.map_or_else(PeerFolder::default, |d| PeerFolder {
        index_id: d.index_id,
        max_sequence: d.max_sequence,
    }))
}

/// Reads the other side's `ClusterConfig` (it must come first) and waits, up
/// to `folder_wait`, for it to offer our folder.
pub(crate) fn await_folder(
    link: &mut Link,
    config: &Config,
    events: &mut dyn FnMut(Event),
) -> Result<PeerFolder> {
    let started = Instant::now();
    let mut first = true;
    let mut announced = false;
    loop {
        match link.recv(SLICE)? {
            Some(Message::ClusterConfig(cc)) => {
                if let Some(found) = read_peer_folder(config, &cc) {
                    return Ok(found);
                }
                first = false;
            }
            Some(Message::Ping) => {}
            Some(Message::Close(c)) => return Err(Error::Closed(close_reason(&c))),
            Some(_) if first => {
                return Err(Error::Protocol(
                    "the first message was not the cluster configuration".into(),
                ));
            }
            Some(_) | None => {}
        }
        if started.elapsed() >= config.tuning.folder_wait {
            return Err(Error::FolderNotShared(config.folder_id.clone()));
        }
        if !announced && !first {
            events(Event::WaitingForFolder);
            announced = true;
        }
    }
}

pub(crate) fn close_reason(close: &proto::Close) -> String {
    if close.reason.is_empty() {
        "no reason given".into()
    } else {
        close.reason.clone()
    }
}

/// The other side's index of the folder, kept as it arrives.
#[derive(Debug, Default)]
pub(crate) struct PeerIndex {
    pub files: HashMap<String, proto::FileInfo>,
    pub max_sequence: i64,
    /// `Index` and `IndexUpdate` messages taken so far.
    pub messages: u32,
}

impl PeerIndex {
    /// Takes an `Index` (replaces) or `IndexUpdate` (amends) of our folder.
    pub fn apply(
        &mut self,
        folder: &str,
        ours: &str,
        files: Vec<proto::FileInfo>,
        replace: bool,
    ) -> Result<()> {
        if folder != ours {
            return Ok(());
        }
        if replace {
            self.files.clear();
        }
        self.messages += 1;
        for f in files {
            self.max_sequence = self.max_sequence.max(f.sequence);
            if self.files.len() >= MAX_PEER_FILES && !self.files.contains_key(&f.name) {
                return Err(Error::TooBig("the other side's index is too big".into()));
            }
            self.files.insert(f.name.clone(), f);
        }
        Ok(())
    }

    /// Takes a message if it is an index message; any other comes back.
    pub fn take(&mut self, ours: &str, message: Message) -> Result<Option<Message>> {
        match message {
            Message::Index(i) => self.apply(&i.folder, ours, i.files, true)?,
            Message::IndexUpdate(i) => self.apply(&i.folder, ours, i.files, false)?,
            other => return Ok(Some(other)),
        }
        Ok(None)
    }
}

pub(crate) fn is_directory(info: &proto::FileInfo) -> bool {
    info.r#type == FileInfoType::Directory as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_take_turns_ipv6_first() {
        let a: Vec<SocketAddr> = ["1.1.1.1:1", "2.2.2.2:1", "[::1]:1", "[::2]:1", "[::3]:1"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        let got: Vec<String> = interleave_families(&a)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            got,
            ["[::1]:1", "1.1.1.1:1", "[::2]:1", "2.2.2.2:1", "[::3]:1"]
        );
    }
}
