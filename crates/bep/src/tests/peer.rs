//! A minimal counterpart of the protocol, written from the specification for
//! the tests: a TLS 1.3 server on loopback that either receives a folder
//! (acting like a receive-only device that pulls what is announced) or serves
//! one (acting like a send-only device). Its framing is its own, not the
//! crate's, so a mistake in the crate's framing is not mirrored here.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use prost::Message as _;
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    DigitallySignedStruct, DistinguishedName, ServerConfig, ServerConnection, SignatureScheme,
    StreamOwned,
};
use sha2::{Digest, Sha256};

use crate::proto::{self, FileInfo};
use crate::{DeviceId, Identity};

pub const BLOCK: usize = 128 * 1024;

#[derive(Debug)]
struct AnyClient(WebPkiSupportedAlgorithms);

impl ClientCertVerifier for AnyClient {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        _e: &CertificateDer<'_>,
        _i: &[CertificateDer<'_>],
        _n: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

#[derive(Clone, Default)]
pub struct Content {
    pub infos: Vec<FileInfo>,
    pub data: HashMap<String, Vec<u8>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Corrupt {
    No,
    Once,
    Always,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TlsMode {
    Normal,
    NoAlpn,
    Tls12Only,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    Normal,
    /// Never ask for anything and never confirm.
    Stall,
    /// Take everything but never say so.
    NoConfirm,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Rogue {
    No,
    /// A frame that claims 2 GiB, right after the cluster config.
    Oversize,
    CloseWith(String),
}

#[derive(Clone)]
pub enum Role {
    Receiver,
    Sender(Content),
}

#[derive(Clone)]
pub struct Opts {
    pub folder: String,
    pub role: Role,
    pub announce_folder: bool,
    pub expect_client: Option<DeviceId>,
    pub tls: TlsMode,
    pub lz4_index: bool,
    /// Drop the first connection after this many block transfers.
    pub drop_first_after: Option<usize>,
    pub mood: Mood,
    pub rogue: Rogue,
    pub extra_requests: Vec<proto::Request>,
    /// More folders announced in the cluster config (no index for them).
    pub also_announce: Vec<String>,
    pub before_requests: Option<Arc<dyn Fn() + Send + Sync>>,
    pub corrupt: Corrupt,
    pub response_delay: Duration,
    pub raw_index: Option<Vec<u8>>,
    pub max_sequence: Option<i64>,
}

impl Opts {
    pub fn receiver(folder: &str) -> Self {
        Self::base(folder, Role::Receiver)
    }

    pub fn sender(folder: &str, content: Content) -> Self {
        Self::base(folder, Role::Sender(content))
    }

    fn base(folder: &str, role: Role) -> Self {
        Self {
            folder: folder.into(),
            role,
            announce_folder: true,
            expect_client: None,
            tls: TlsMode::Normal,
            lz4_index: false,
            drop_first_after: None,
            mood: Mood::Normal,
            rogue: Rogue::No,
            extra_requests: Vec::new(),
            also_announce: Vec::new(),
            before_requests: None,
            corrupt: Corrupt::No,
            response_delay: Duration::ZERO,
            raw_index: None,
            max_sequence: None,
        }
    }
}

#[derive(Default)]
pub struct Stats {
    pub connections: AtomicUsize,
    pub rejected: AtomicUsize,
    pub pings: AtomicUsize,
    pub bad_blocks: AtomicUsize,
    pub block_bytes: AtomicU64,
    pub hellos: Mutex<Vec<proto::Hello>>,
    pub alpn: Mutex<Vec<Option<Vec<u8>>>>,
    pub client_configs: Mutex<Vec<proto::ClusterConfig>>,
    pub requests: Mutex<Vec<proto::Request>>,
    pub codes: Mutex<Vec<(i32, i32)>>,
    pub closes: Mutex<Vec<String>>,
}

#[derive(Default)]
pub struct Store {
    pub files: BTreeMap<String, (FileInfo, Vec<u8>)>,
    pub dirs: Vec<String>,
    pub sequence: i64,
}

pub struct Peer {
    pub addr: String,
    pub id: DeviceId,
    pub stats: Arc<Stats>,
    pub store: Arc<Mutex<Store>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct Ctx {
    opts: Opts,
    identity: Identity,
    stats: Arc<Stats>,
    store: Arc<Mutex<Store>>,
    stop: Arc<AtomicBool>,
}

impl Peer {
    pub fn start(identity: Identity, opts: Opts) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let stats = Arc::new(Stats::default());
        let store = Arc::new(Mutex::new(Store::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let id = identity.device_id();
        let ctx = Ctx {
            opts,
            identity,
            stats: stats.clone(),
            store: store.clone(),
            stop: stop.clone(),
        };
        let handle = std::thread::spawn(move || {
            let mut number = 0usize;
            while !ctx.stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((tcp, _)) => {
                        number += 1;
                        ctx.stats.connections.fetch_add(1, Ordering::SeqCst);
                        let _ = serve(&ctx, tcp, number);
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            id,
            stats,
            store,
            stop,
            handle: Some(handle),
        }
    }
}

type Tls = StreamOwned<ServerConnection, TcpStream>;

struct Wire<'a> {
    s: Tls,
    buf: Vec<u8>,
    stop: &'a AtomicBool,
}

fn gone() -> std::io::Error {
    std::io::Error::new(ErrorKind::ConnectionAborted, "stopped")
}

impl Wire<'_> {
    fn fill(&mut self, until: Instant) -> std::io::Result<bool> {
        let mut chunk = vec![0u8; 65536];
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err(gone());
            }
            match self.s.read(&mut chunk) {
                Ok(0) => return Err(std::io::Error::new(ErrorKind::UnexpectedEof, "closed")),
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                    return Ok(true);
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if Instant::now() >= until {
                        return Ok(false);
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn read_hello(&mut self) -> std::io::Result<proto::Hello> {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if self.buf.len() >= 6 {
                assert_eq!(&self.buf[..4], &[0x2E, 0xA7, 0xD9, 0x0B], "hello magic");
                let len = usize::from(u16::from_be_bytes([self.buf[4], self.buf[5]]));
                if self.buf.len() >= 6 + len {
                    let hello = proto::Hello::decode(&self.buf[6..6 + len]).unwrap();
                    self.buf.drain(..6 + len);
                    return Ok(hello);
                }
            }
            if !self.fill(until)? {
                return Err(std::io::Error::new(ErrorKind::TimedOut, "no hello"));
            }
        }
    }

    fn write_hello(&mut self) -> std::io::Result<()> {
        let hello = proto::Hello {
            device_name: "test-nas".into(),
            client_name: "testpeer".into(),
            client_version: "0".into(),
            num_connections: 1,
            timestamp: 1,
            role: String::new(),
        };
        let body = hello.encode_to_vec();
        let mut out = vec![0x2E, 0xA7, 0xD9, 0x0B];
        out.extend((body.len() as u16).to_be_bytes());
        out.extend(body);
        self.s.write_all(&out)?;
        self.s.flush()
    }

    /// One message: its type and its plain body.
    fn read_msg(&mut self, wait: Duration) -> std::io::Result<Option<(i32, Vec<u8>)>> {
        let until = Instant::now() + wait;
        loop {
            if self.buf.len() >= 2 {
                let hlen = usize::from(u16::from_be_bytes([self.buf[0], self.buf[1]]));
                if self.buf.len() >= 2 + hlen + 4 {
                    let header = proto::Header::decode(&self.buf[2..2 + hlen]).unwrap();
                    let at = 2 + hlen;
                    let blen = u32::from_be_bytes([
                        self.buf[at],
                        self.buf[at + 1],
                        self.buf[at + 2],
                        self.buf[at + 3],
                    ]) as usize;
                    if self.buf.len() >= at + 4 + blen {
                        let raw = self.buf[at + 4..at + 4 + blen].to_vec();
                        self.buf.drain(..at + 4 + blen);
                        let body = if header.compression == 1 {
                            let size =
                                u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
                            lz4_flex::block::decompress(&raw[4..], size).unwrap()
                        } else {
                            raw
                        };
                        return Ok(Some((header.r#type, body)));
                    }
                }
            }
            if !self.fill(until)? {
                return Ok(None);
            }
        }
    }

    fn write_msg(&mut self, kind: i32, body: &[u8], lz4: bool) -> std::io::Result<()> {
        let (compression, payload) = if lz4 {
            let mut p = (body.len() as u32).to_be_bytes().to_vec();
            p.extend(lz4_flex::block::compress(body));
            (1, p)
        } else {
            (0, body.to_vec())
        };
        let header = proto::Header {
            r#type: kind,
            compression,
        }
        .encode_to_vec();
        let mut out = (header.len() as u16).to_be_bytes().to_vec();
        out.extend(header);
        out.extend((payload.len() as u32).to_be_bytes());
        out.extend(payload);
        self.s.write_all(&out)?;
        self.s.flush()
    }
}

fn digest(data: &[u8]) -> Vec<u8> {
    Sha256::digest(data).to_vec()
}

/// A `FileInfo` for a file with these contents, as a real sender makes it.
pub fn info_for(name: &str, data: &[u8], sequence: i64, owner: u64) -> FileInfo {
    let blocks: Vec<proto::BlockInfo> = data
        .chunks(BLOCK)
        .enumerate()
        .map(|(n, c)| proto::BlockInfo {
            offset: (n * BLOCK) as i64,
            size: c.len() as i32,
            hash: digest(c),
        })
        .collect();
    let all: Vec<u8> = blocks.iter().flat_map(|b| b.hash.clone()).collect();
    FileInfo {
        name: name.into(),
        r#type: 0,
        size: data.len() as i64,
        modified_s: 1_700_000_000 + sequence,
        no_permissions: true,
        version: Some(proto::Vector {
            counters: vec![proto::Counter {
                id: owner,
                value: 1,
            }],
        }),
        sequence,
        block_size: BLOCK as i32,
        blocks_hash: if blocks.is_empty() {
            Vec::new()
        } else {
            digest(&all)
        },
        blocks,
        ..FileInfo::default()
    }
}

pub fn dir_info(name: &str, sequence: i64, owner: u64) -> FileInfo {
    FileInfo {
        name: name.into(),
        r#type: 1,
        modified_s: 1_700_000_000,
        no_permissions: true,
        version: Some(proto::Vector {
            counters: vec![proto::Counter {
                id: owner,
                value: 1,
            }],
        }),
        sequence,
        ..FileInfo::default()
    }
}

/// Content from (name, bytes) files and directory names, in sequence order.
pub fn content(files: &[(&str, Vec<u8>)], dirs: &[&str]) -> Content {
    let mut infos = Vec::new();
    let mut data = HashMap::new();
    let mut seq = 0;
    for d in dirs {
        seq += 1;
        infos.push(dir_info(d, seq, 1));
    }
    for (name, bytes) in files {
        seq += 1;
        infos.push(info_for(name, bytes, seq, 1));
        data.insert((*name).to_string(), bytes.clone());
    }
    Content { infos, data }
}

/// Deterministic bytes.
pub fn bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

fn tls_config(ctx: &Ctx) -> Arc<ServerConfig> {
    let provider: Arc<CryptoProvider> = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = AnyClient(provider.signature_verification_algorithms);
    let versions: Vec<&'static rustls::SupportedProtocolVersion> =
        if ctx.opts.tls == TlsMode::Tls12Only {
            vec![&rustls::version::TLS12]
        } else {
            vec![&rustls::version::TLS13]
        };
    let chain = vec![CertificateDer::from(ctx.identity.cert_der().to_vec())];
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&versions)
        .unwrap()
        .with_client_cert_verifier(Arc::new(verifier))
        .with_single_cert(chain, ctx.identity.key())
        .unwrap();
    if ctx.opts.tls != TlsMode::NoAlpn {
        config.alpn_protocols = vec![b"bep/1.0".to_vec()];
    }
    Arc::new(config)
}

fn folder_config(ctx: &Ctx, client: &[u8], max_sequence: i64, sends: bool) -> proto::ClusterConfig {
    let me = ctx.identity.device_id();
    let folders = if ctx.opts.announce_folder {
        std::iter::once(&ctx.opts.folder)
            .chain(&ctx.opts.also_announce)
            .map(|id| proto::Folder {
                id: id.clone(),
                label: "test".into(),
                r#type: if sends { 1 } else { 2 },
                stop_reason: 0,
                devices: vec![
                    proto::Device {
                        id: me.as_bytes().to_vec(),
                        name: "test-nas".into(),
                        index_id: 777,
                        max_sequence,
                        ..Default::default()
                    },
                    proto::Device {
                        id: client.to_vec(),
                        name: "fades".into(),
                        ..Default::default()
                    },
                ],
            })
            .collect()
    } else {
        vec![proto::Folder {
            id: "something-else".into(),
            ..Default::default()
        }]
    };
    proto::ClusterConfig {
        folders,
        secondary: false,
    }
}

fn serve(ctx: &Ctx, tcp: TcpStream, number: usize) -> std::io::Result<()> {
    tcp.set_nonblocking(false)?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(Duration::from_millis(50)))?;
    let conn =
        ServerConnection::new(tls_config(ctx)).map_err(|e| std::io::Error::other(e.to_string()))?;
    let mut s = StreamOwned::new(conn, tcp);
    let until = Instant::now() + Duration::from_secs(10);
    while s.conn.is_handshaking() {
        if Instant::now() > until || ctx.stop.load(Ordering::SeqCst) {
            return Err(gone());
        }
        match s.conn.complete_io(&mut s.sock) {
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e),
        }
    }
    ctx.stats
        .alpn
        .lock()
        .unwrap()
        .push(s.conn.alpn_protocol().map(<[u8]>::to_vec));
    let client = s
        .conn
        .peer_certificates()
        .and_then(<[CertificateDer<'_>]>::first)
        .map(|c| DeviceId::from_cert_der(c.as_ref()))
        .expect("client certificate");
    if ctx.opts.expect_client.is_some_and(|want| want != client) {
        ctx.stats.rejected.fetch_add(1, Ordering::SeqCst);
        return Ok(());
    }
    let mut wire = Wire {
        s,
        buf: Vec::new(),
        stop: &ctx.stop,
    };
    wire.write_hello()?;
    let hello = wire.read_hello()?;
    ctx.stats.hellos.lock().unwrap().push(hello);
    match &ctx.opts.role {
        Role::Receiver => receive(ctx, &mut wire, client, number),
        Role::Sender(content) => send(ctx, &mut wire, client, content, number),
    }
}

fn read_client_config(ctx: &Ctx, wire: &mut Wire<'_>) -> std::io::Result<()> {
    match wire.read_msg(Duration::from_secs(10))? {
        Some((0, body)) => {
            ctx.stats
                .client_configs
                .lock()
                .unwrap()
                .push(proto::ClusterConfig::decode(&body[..]).unwrap());
            Ok(())
        }
        other => panic!(
            "the client's first message was not a cluster config: {:?}",
            other.map(|o| o.0)
        ),
    }
}

fn early_exits(ctx: &Ctx, wire: &mut Wire<'_>) -> std::io::Result<bool> {
    if let Rogue::CloseWith(reason) = &ctx.opts.rogue {
        wire.write_msg(
            7,
            &proto::Close {
                reason: reason.clone(),
            }
            .encode_to_vec(),
            false,
        )?;
        // Takes what the client still sends until it hangs up: a socket
        // closed with unread data is reset, and on Windows the client then
        // loses the Close before it reads it.
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until && wire.read_msg(Duration::from_millis(100)).is_ok() {}
        return Ok(true);
    }
    if ctx.opts.rogue == Rogue::Oversize {
        let header = proto::Header {
            r#type: 1,
            compression: 0,
        }
        .encode_to_vec();
        let mut out = (header.len() as u16).to_be_bytes().to_vec();
        out.extend(header);
        out.extend(0x7FFF_FFFFu32.to_be_bytes());
        wire.s.write_all(&out)?;
        wire.s.flush()?;
        std::thread::sleep(Duration::from_millis(300));
        return Ok(true);
    }
    Ok(false)
}

fn send(
    ctx: &Ctx,
    wire: &mut Wire<'_>,
    client: DeviceId,
    content: &Content,
    number: usize,
) -> std::io::Result<()> {
    let max_seq = ctx
        .opts
        .max_sequence
        .unwrap_or_else(|| content.infos.iter().map(|f| f.sequence).max().unwrap_or(0));
    wire.write_msg(
        0,
        &folder_config(ctx, client.as_bytes(), max_seq, true).encode_to_vec(),
        false,
    )?;
    read_client_config(ctx, wire)?;
    if early_exits(ctx, wire)? {
        return Ok(());
    }
    if ctx.opts.announce_folder {
        let body = match &ctx.opts.raw_index {
            Some(raw) => raw.clone(),
            None => proto::Index {
                folder: ctx.opts.folder.clone(),
                files: content.infos.clone(),
                last_sequence: max_seq,
            }
            .encode_to_vec(),
        };
        wire.write_msg(1, &body, ctx.opts.lz4_index)?;
    }
    let mut served = 0usize;
    let mut corrupted = false;
    loop {
        let Some((kind, body)) = wire.read_msg(Duration::from_millis(50))? else {
            continue;
        };
        match kind {
            3 => {
                let req = proto::Request::decode(&body[..]).unwrap();
                ctx.stats.requests.lock().unwrap().push(req.clone());
                std::thread::sleep(ctx.opts.response_delay);
                let mut data = content.data.get(&req.name).map_or_else(Vec::new, |d| {
                    d[(req.offset as usize).min(d.len())
                        ..(req.offset as usize + req.size as usize).min(d.len())]
                        .to_vec()
                });
                let code = if data.is_empty() { 2 } else { 0 };
                let bad = match ctx.opts.corrupt {
                    Corrupt::No => false,
                    Corrupt::Once => !std::mem::replace(&mut corrupted, true) && number > 0,
                    Corrupt::Always => true,
                };
                if bad && !data.is_empty() {
                    data[0] ^= 0xFF;
                }
                ctx.stats.codes.lock().unwrap().push((req.id, code));
                wire.write_msg(
                    4,
                    &proto::Response {
                        id: req.id,
                        data,
                        code,
                    }
                    .encode_to_vec(),
                    false,
                )?;
                served += 1;
                if number == 1 && ctx.opts.drop_first_after.is_some_and(|n| served >= n) {
                    return Ok(());
                }
            }
            6 => {
                ctx.stats.pings.fetch_add(1, Ordering::SeqCst);
            }
            7 => {
                ctx.stats
                    .closes
                    .lock()
                    .unwrap()
                    .push(proto::Close::decode(&body[..]).unwrap().reason);
                return Ok(());
            }
            _ => {}
        }
    }
}

struct Active {
    info: FileInfo,
    parts: Vec<Option<Vec<u8>>>,
    waiting: HashMap<i32, usize>,
}

/// The pulling side's state for one connection.
struct Receiver {
    todo: VecDeque<FileInfo>,
    active: Option<Active>,
    next_id: i32,
    transfers: usize,
    extras_sent: bool,
    hook_ran: bool,
}

fn receive(ctx: &Ctx, wire: &mut Wire<'_>, client: DeviceId, number: usize) -> std::io::Result<()> {
    let (max_seq, held): (i64, Vec<FileInfo>) = {
        let store = ctx.store.lock().unwrap();
        (
            store.sequence,
            store.files.values().map(|(i, _)| i.clone()).collect(),
        )
    };
    wire.write_msg(
        0,
        &folder_config(ctx, client.as_bytes(), max_seq, false).encode_to_vec(),
        false,
    )?;
    read_client_config(ctx, wire)?;
    if early_exits(ctx, wire)? {
        return Ok(());
    }
    if ctx.opts.announce_folder {
        let index = proto::Index {
            folder: ctx.opts.folder.clone(),
            files: held,
            last_sequence: max_seq,
        };
        wire.write_msg(1, &index.encode_to_vec(), ctx.opts.lz4_index)?;
    }
    let mut rx = Receiver {
        todo: VecDeque::new(),
        active: None,
        next_id: 100,
        transfers: 0,
        extras_sent: false,
        hook_ran: false,
    };
    loop {
        if let Some((kind, body)) = wire.read_msg(Duration::from_millis(30))? {
            if !rx.on_message(ctx, wire, kind, &body)? {
                return Ok(());
            }
            if number == 1 && ctx.opts.drop_first_after.is_some_and(|n| rx.transfers >= n) {
                return Ok(());
            }
        }
        if ctx.opts.mood != Mood::Stall {
            rx.advance(ctx, wire)?;
        }
    }
}

impl Receiver {
    /// False when the connection is over.
    fn on_message(
        &mut self,
        ctx: &Ctx,
        wire: &mut Wire<'_>,
        kind: i32,
        body: &[u8],
    ) -> std::io::Result<bool> {
        match kind {
            1 | 2 => {
                let files = if kind == 1 {
                    proto::Index::decode(body).unwrap().files
                } else {
                    proto::IndexUpdate::decode(body).unwrap().files
                };
                self.todo.extend(files);
                if !self.extras_sent {
                    self.extras_sent = true;
                    for r in &ctx.opts.extra_requests {
                        wire.write_msg(3, &r.encode_to_vec(), false)?;
                    }
                }
            }
            4 => self.on_response(ctx, &proto::Response::decode(body).unwrap()),
            6 => {
                ctx.stats.pings.fetch_add(1, Ordering::SeqCst);
            }
            7 => {
                ctx.stats
                    .closes
                    .lock()
                    .unwrap()
                    .push(proto::Close::decode(body).unwrap().reason);
                return Ok(false);
            }
            _ => {}
        }
        Ok(true)
    }

    fn on_response(&mut self, ctx: &Ctx, r: &proto::Response) {
        ctx.stats.codes.lock().unwrap().push((r.id, r.code));
        let Some(a) = self.active.as_mut() else {
            return;
        };
        let Some(n) = a.waiting.remove(&r.id) else {
            return;
        };
        if r.code == 0 && digest(&r.data) == a.info.blocks[n].hash {
            ctx.stats
                .block_bytes
                .fetch_add(r.data.len() as u64, Ordering::SeqCst);
            a.parts[n] = Some(r.data.clone());
            self.transfers += 1;
        } else {
            ctx.stats.bad_blocks.fetch_add(1, Ordering::SeqCst);
            self.active = None;
        }
    }

    /// Finishes the file in hand when all its blocks are here, and starts
    /// the next one.
    fn advance(&mut self, ctx: &Ctx, wire: &mut Wire<'_>) -> std::io::Result<()> {
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.waiting.is_empty() && a.parts.iter().all(Option::is_some))
        {
            let done = self.active.take().unwrap();
            let data: Vec<u8> = done.parts.into_iter().flatten().flatten().collect();
            finish_file(ctx, wire, done.info, data)?;
        }
        if self.active.is_none()
            && let Some(info) = self.todo.pop_front()
        {
            self.start(ctx, wire, info)?;
        }
        Ok(())
    }

    fn start(&mut self, ctx: &Ctx, wire: &mut Wire<'_>, info: FileInfo) -> std::io::Result<()> {
        if info.deleted || info.r#type != 0 {
            if info.r#type == 1 {
                ctx.store.lock().unwrap().dirs.push(info.name.clone());
                confirm(ctx, wire, info)?;
            }
            return Ok(());
        }
        if !self.hook_ran {
            self.hook_ran = true;
            if let Some(h) = &ctx.opts.before_requests {
                h();
            }
        }
        let existing: HashMap<Vec<u8>, Vec<u8>> = ctx
            .store
            .lock()
            .unwrap()
            .files
            .get(&info.name)
            .map_or_else(HashMap::new, |(i, d)| {
                i.blocks
                    .iter()
                    .map(|b| {
                        (
                            b.hash.clone(),
                            d[b.offset as usize..b.offset as usize + b.size as usize].to_vec(),
                        )
                    })
                    .collect()
            });
        let mut parts = vec![None; info.blocks.len()];
        let mut waiting = HashMap::new();
        for (n, b) in info.blocks.iter().enumerate() {
            if let Some(data) = existing.get(&b.hash) {
                parts[n] = Some(data.clone());
                continue;
            }
            self.next_id += 1;
            let req = proto::Request {
                id: self.next_id,
                folder: ctx.opts.folder.clone(),
                name: info.name.clone(),
                offset: b.offset,
                size: b.size,
                hash: b.hash.clone(),
                block_no: n as i32,
                ..Default::default()
            };
            wire.write_msg(3, &req.encode_to_vec(), false)?;
            waiting.insert(self.next_id, n);
        }
        if waiting.is_empty() {
            let data: Vec<u8> = parts.into_iter().flatten().flatten().collect();
            finish_file(ctx, wire, info, data)?;
        } else {
            self.active = Some(Active {
                info,
                parts,
                waiting,
            });
        }
        Ok(())
    }
}

fn finish_file(
    ctx: &Ctx,
    wire: &mut Wire<'_>,
    info: FileInfo,
    data: Vec<u8>,
) -> std::io::Result<()> {
    let seq = {
        let mut store = ctx.store.lock().unwrap();
        store.sequence += 1;
        let mut stored = info.clone();
        stored.sequence = store.sequence;
        let seq = store.sequence;
        store.files.insert(info.name.clone(), (stored, data));
        seq
    };
    let _ = seq;
    confirm(ctx, wire, info)
}

/// Tells the client that this entry is held now (an `IndexUpdate`).
fn confirm(ctx: &Ctx, wire: &mut Wire<'_>, info: FileInfo) -> std::io::Result<()> {
    if ctx.opts.mood != Mood::NoConfirm {
        let seq = {
            let mut store = ctx.store.lock().unwrap();
            store.sequence = store.sequence.max(info.sequence) + 1;
            store.sequence
        };
        let mut confirmed = info;
        confirmed.sequence = seq;
        let update = proto::IndexUpdate {
            folder: ctx.opts.folder.clone(),
            files: vec![confirmed],
            last_sequence: seq,
            prev_sequence: seq - 1,
        };
        wire.write_msg(2, &update.encode_to_vec(), false)?;
    }
    Ok(())
}

/// Writes files (relative name, bytes) below `root`.
pub fn write_tree(root: &std::path::Path, files: &[(&str, Vec<u8>)]) {
    for (name, data) in files {
        let path: PathBuf = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }
}
