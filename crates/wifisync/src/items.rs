//! Stage 4: small named things kept in step between a person's own devices
//! (controller mappings, kits, preferences), over the same paired link.
//!
//! The crate knows nothing of what an item is: the app hands the server an
//! [`ItemSource`] and the client gets bytes back. An item is found by its
//! category and name (never a path), crosses in raw blobs of at most
//! [`crate::audio::CHUNK`] bytes, and is accepted only when the SHA-256 the
//! sender computed while sending, the one it listed, and the one computed
//! over what arrived all agree. Items are not resumable: they are small
//! (at most [`MAX_ITEM_BYTES`]) and a cut connection starts the item again.
//!
//! Who may ask: a device of the owner may list and read every category;
//! an offer only the one mapping put in it (by name), and a name
//! outside them gets the same answer as an unknown one.

use std::io::Cursor;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::audio::stream_hashed;
use crate::client::{Peer, Session, refusal};
use crate::hex;
use crate::wire::{ITEMS_VERSION, Incoming, Message, read_incoming, write_message};
use crate::{Client, Error, Result};

pub const CAT_MAPPINGS: &str = "mappings";
pub const CAT_KITS: &str = "kits";
pub const CAT_PREFS: &str = "prefs";
/// The categories a device of the owner may ask for.
pub const CATEGORIES: [&str; 3] = [CAT_MAPPINGS, CAT_KITS, CAT_PREFS];

/// The biggest item either side accepts: 64 MiB.
pub const MAX_ITEM_BYTES: u64 = 64 * 1024 * 1024;
/// The longest item name read or answered.
pub const MAX_NAME_LEN: usize = 300;
/// The most items a listing carries.
pub const MAX_ITEMS: usize = 2000;
/// What a refused or unknown request is answered with: the same words for
/// both, so nothing tells a private item from none.
pub const NOT_AVAILABLE: &str = "nothing to give under that name";

/// One item as listed: its name, size, SHA-256 (hex) and the time it was
/// last changed (seconds since the epoch, 0 when unknown).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemInfo {
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub at: u64,
}

impl ItemInfo {
    /// The listing of `bytes` under `name`.
    pub fn of(name: &str, bytes: &[u8], at: u64) -> Self {
        Self {
            name: name.to_owned(),
            size: bytes.len() as u64,
            sha256: sha256_hex(bytes),
            at,
        }
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(&Sha256::digest(bytes))
}

/// Whether a name may be asked for: not empty, not long, no NUL.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME_LEN && !name.contains('\0')
}

/// What the app gives the server. Called on connection threads, so it must
/// read from something thread safe (a file, a snapshot).
pub trait ItemSource: Send + Sync {
    /// Every item of the category, as listed. An unknown category lists none.
    fn list(&self, cat: &str) -> Vec<ItemInfo>;
    /// The bytes of one item; `None` when there is none by that name.
    fn read(&self, cat: &str, name: &str) -> Option<Vec<u8>>;
    /// What an offer may give: the mappings, made fit to share with
    /// another person (nothing personal in them), named as in `list`. A
    /// offer never reaches `list` or `read`.
    fn list_shared(&self) -> Vec<ItemInfo>;
    fn read_shared(&self, name: &str) -> Option<Vec<u8>>;
}

#[derive(Clone)]
pub struct Items(Arc<dyn ItemSource>);

impl Items {
    pub fn new(source: impl ItemSource + 'static) -> Self {
        Self(Arc::new(source))
    }

    pub(crate) fn list(&self, cat: &str) -> Vec<ItemInfo> {
        self.0.list(cat)
    }

    pub(crate) fn read(&self, cat: &str, name: &str) -> Option<Vec<u8>> {
        self.0.read(cat, name)
    }

    pub(crate) fn list_shared(&self) -> Vec<ItemInfo> {
        self.0.list_shared()
    }

    pub(crate) fn read_shared(&self, name: &str) -> Option<Vec<u8>> {
        self.0.read_shared(name)
    }
}

impl std::fmt::Debug for Items {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Items(..)")
    }
}

/// Sends one item: `item_data`, the blobs, `item_end`. `ctl_ended` is asked
/// before every blob (an offer cancelled mid-item ends it).
pub(crate) fn send_item(
    io: &mut impl std::io::Write,
    cat: &str,
    name: &str,
    bytes: &[u8],
    mut ended: impl FnMut() -> bool,
) -> Result<()> {
    let size = bytes.len() as u64;
    write_message(
        io,
        &Message::ItemData {
            cat: cat.to_owned(),
            name: name.to_owned(),
            size,
        },
    )?;
    let sha256 = stream_hashed(&mut Cursor::new(bytes), size, 0, |chunk| {
        if ended() {
            return Err(Error::Stopped);
        }
        crate::wire::write_blob(io, chunk, false)
    })?;
    write_message(
        io,
        &Message::ItemEnd {
            cat: cat.to_owned(),
            name: name.to_owned(),
            sha256,
        },
    )
}

/// One item that arrived and checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    pub info: ItemInfo,
    pub bytes: Vec<u8>,
}

/// What a fetch brought: the items that arrived intact and, for the others,
/// the name and the reason.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemsReport {
    pub received: Vec<Received>,
    pub failed: Vec<(String, String)>,
    /// Connections used (1 when nothing was cut).
    pub attempts: u32,
}

/// How a single item ended.
enum One {
    Got(Vec<u8>),
    Failed(&'static str),
}

fn fetch_one(session: &mut Session, cat: &str, want: &ItemInfo) -> Result<One> {
    write_message(
        &mut session.io,
        &Message::Item {
            cat: cat.to_owned(),
            name: want.name.clone(),
        },
    )?;
    let size = match read_incoming(&mut session.io, &session.ctl)? {
        Incoming::Message(Message::ItemData { name, size, .. }) if name == want.name => size,
        Incoming::Message(Message::Error { code, message }) => {
            return if code == "not_found" {
                Ok(One::Failed("the computer no longer has it"))
            } else {
                Err(refusal(&code, message))
            };
        }
        _ => return Err(Error::Protocol("expected item_data".into())),
    };
    if size > MAX_ITEM_BYTES {
        return Err(Error::Protocol("an item over the size limit".into()));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
    loop {
        match read_incoming(&mut session.io, &session.ctl)? {
            Incoming::Blob(data) => {
                if bytes.len() as u64 + data.len() as u64 > size {
                    return Err(Error::Protocol("more than the item holds".into()));
                }
                bytes.extend_from_slice(&data);
            }
            Incoming::Message(Message::ItemEnd { name, sha256, .. }) if name == want.name => {
                if bytes.len() as u64 != size {
                    return Err(Error::Protocol("the item ended early".into()));
                }
                let ours = sha256_hex(&bytes);
                if ours != sha256.to_ascii_lowercase() {
                    return Ok(One::Failed("it did not arrive intact"));
                }
                if !want.sha256.is_empty() && ours != want.sha256.to_ascii_lowercase() {
                    return Ok(One::Failed("it changed on the computer meanwhile"));
                }
                return Ok(One::Got(bytes));
            }
            Incoming::Message(Message::Error { code, message }) => {
                return Err(refusal(&code, message));
            }
            Incoming::Message(_) => return Err(Error::Protocol("expected item data".into())),
        }
    }
}

impl Client {
    fn open_items(&self, peer: &Peer) -> Result<Session> {
        if !self.pins().contains(&peer.fingerprint) {
            return Err(Error::Unpaired);
        }
        let session = self.open(&peer.host, peer.port, peer.fingerprint)?;
        if session.version < ITEMS_VERSION {
            return Err(Error::Refused(
                "this computer's Fades is too old to send this".into(),
            ));
        }
        Ok(session)
    }

    /// Lists the items of a category on `peer`. A cut connection is retried.
    pub fn list_items(&self, peer: &Peer, cat: &str, retries: u32) -> Result<Vec<ItemInfo>> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let result = self.open_items(peer).and_then(|mut session| {
                write_message(
                    &mut session.io,
                    &Message::Items {
                        cat: cat.to_owned(),
                    },
                )?;
                match read_incoming(&mut session.io, &session.ctl)? {
                    Incoming::Message(Message::ItemList { items, .. }) => Ok(items),
                    Incoming::Message(Message::Error { code, message }) => {
                        Err(refusal(&code, message))
                    }
                    _ => Err(Error::Protocol("expected item_list".into())),
                }
            });
            match result {
                Err(e) if e.is_retryable() && attempt <= retries => {
                    self.wait(std::time::Duration::from_millis(300))?;
                }
                other => return other,
            }
        }
    }

    /// Fetches the items `wanted` (as listed) of a category, each verified.
    /// A cut connection reconnects and goes on with the item it was at;
    /// one that cannot be had is reported and the others still come.
    pub fn fetch_items(
        &self,
        peer: &Peer,
        cat: &str,
        wanted: &[ItemInfo],
        retries: u32,
    ) -> Result<ItemsReport> {
        let mut report = ItemsReport::default();
        let mut session: Option<Session> = None;
        let (mut index, mut stalls) = (0, 0);
        while index < wanted.len() {
            if self.stop_flag().is_stopped() {
                return Err(Error::Stopped);
            }
            let want = &wanted[index];
            if !valid_name(&want.name) {
                report.failed.push((want.name.clone(), "not a name".into()));
                index += 1;
                continue;
            }
            if session.is_none() {
                session = Some(self.open_items(peer)?);
                report.attempts += 1;
            }
            let Some(live) = session.as_mut() else {
                continue;
            };
            match fetch_one(live, cat, want) {
                Ok(One::Got(bytes)) => {
                    stalls = 0;
                    report.received.push(Received {
                        info: ItemInfo {
                            size: bytes.len() as u64,
                            ..want.clone()
                        },
                        bytes,
                    });
                    index += 1;
                }
                Ok(One::Failed(reason)) => {
                    report.failed.push((want.name.clone(), reason.to_owned()));
                    index += 1;
                }
                Err(e) if e.is_retryable() && stalls < retries => {
                    stalls += 1;
                    session = None;
                    self.wait(std::time::Duration::from_millis(300))?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(report)
    }
}
