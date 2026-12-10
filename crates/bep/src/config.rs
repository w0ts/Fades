//! What the caller hands in and gets back: settings, stop flag, status
//! events, the final report.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::device_id::DeviceId;
use crate::identity::Identity;

/// The default port of the other side.
pub const DEFAULT_PORT: u16 = 22000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Send this directory; the other side keeps a copy.
    Backup,
    /// Fetch the folder into this directory.
    Restore,
}

#[derive(Debug, Clone)]
pub struct Config {
    /// This device's identity (see [`Identity::load_or_create`]).
    pub identity: Identity,
    /// `host:port` typed by the user; the port defaults to 22000.
    pub nas_addr: String,
    pub nas_device_id: DeviceId,
    pub folder_id: String,
    /// Shown by the other side; empty means the folder ID.
    pub folder_label: String,
    /// The snapshot root (backup) or the directory to restore into.
    pub dir: PathBuf,
    pub mode: Mode,
    /// The name this device shows on the other side.
    pub device_name: String,
    pub tuning: Tuning,
}

impl Config {
    pub fn new(
        identity: Identity,
        nas_addr: impl Into<String>,
        nas_device_id: DeviceId,
        folder_id: impl Into<String>,
        dir: impl Into<PathBuf>,
        mode: Mode,
    ) -> Self {
        let folder_id = folder_id.into();
        Self {
            identity,
            nas_addr: nas_addr.into(),
            nas_device_id,
            folder_label: folder_id.clone(),
            folder_id,
            dir: dir.into(),
            mode,
            device_name: "Fades".into(),
            tuning: Tuning::default(),
        }
    }
}

/// Timers and limits. The defaults are for real use; tests shorten them.
#[derive(Debug, Clone)]
pub struct Tuning {
    pub connect_timeout: Duration,
    /// For the secure handshake and the greeting.
    pub handshake_timeout: Duration,
    /// A Ping goes out when nothing was sent for this long (the protocol says 90 s).
    pub ping_interval: Duration,
    /// The connection is dropped when nothing at all arrives for this long.
    pub receive_timeout: Duration,
    /// How long to wait for the other side to offer the folder.
    pub folder_wait: Duration,
    /// Backup: with no request and no news for this long, the run ends
    /// without confirmation from the other side's index.
    pub settle: Duration,
    pub backoff_start: Duration,
    pub backoff_max: Duration,
    /// Connection attempts in one run, the first included.
    pub max_attempts: u32,
    /// Block requests in flight at once (restore).
    pub window_requests: usize,
    /// Restore refuses an index that is bigger than this many bytes.
    pub max_restore_bytes: u64,
    /// Node: how often a relayed connection tries to find a direct path.
    pub upgrade_interval: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            handshake_timeout: Duration::from_secs(20),
            ping_interval: Duration::from_secs(90),
            receive_timeout: Duration::from_secs(300),
            folder_wait: Duration::from_secs(60),
            settle: Duration::from_secs(30),
            backoff_start: Duration::from_secs(2),
            backoff_max: Duration::from_secs(60),
            max_attempts: 5,
            window_requests: 16,
            max_restore_bytes: 1 << 40,
            upgrade_interval: Duration::from_secs(60),
        }
    }
}

/// A stop flag shared with the thread that runs the work.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Status for the interface, in the order things happen.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Connecting {
        addr: String,
    },
    Connected {
        peer_name: String,
    },
    Scanning {
        files: usize,
    },
    /// The other side has not offered the folder yet.
    WaitingForFolder,
    /// Backup: this much still has to reach the other side.
    FilesToSend {
        files: usize,
        bytes: u64,
    },
    /// Restore: files and bytes written so far.
    Progress {
        files_done: usize,
        files_total: usize,
        bytes_done: u64,
        bytes_total: u64,
    },
    UpToDate,
    Reconnecting {
        attempt: u32,
        in_secs: u64,
        reason: String,
    },
    Error(String),
}

impl Event {
    /// A plain sentence for a status line.
    pub fn message(&self) -> String {
        match self {
            Self::Connecting { addr } => format!("Connecting to {addr}"),
            Self::Connected { peer_name } => format!("Connected to {peer_name}"),
            Self::Scanning { files } => format!("Reading the folder: {files} files"),
            Self::WaitingForFolder => {
                "Waiting for the other device to accept the folder".to_string()
            }
            Self::FilesToSend { files, bytes } => {
                format!("{files} files to send ({} MB)", bytes / 1_000_000)
            }
            Self::Progress {
                files_done,
                files_total,
                bytes_done,
                bytes_total,
            } => format!(
                "Restored {files_done} of {files_total} files ({} of {} MB)",
                bytes_done / 1_000_000,
                bytes_total / 1_000_000
            ),
            Self::UpToDate => "Up to date".to_string(),
            Self::Reconnecting {
                attempt,
                in_secs,
                reason,
            } => {
                format!("{reason}; trying again in {in_secs} s (attempt {attempt})")
            }
            Self::Error(text) => format!("Error: {text}"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Files and directories in the folder.
    pub files: usize,
    pub directories: usize,
    /// Total size of the files.
    pub bytes: u64,
    /// Bytes that actually crossed the wire as file data.
    pub bytes_transferred: u64,
    pub files_transferred: usize,
    /// Backup: the other side's own index showed every file. Restore: every
    /// file was written and verified.
    pub complete: bool,
    /// Entries left out on purpose: bad names, links, bookkeeping names.
    pub skipped: Vec<String>,
    /// Restore: files that could not be fetched.
    pub failed: Vec<String>,
    /// Connection attempts used.
    pub attempts: u32,
}
