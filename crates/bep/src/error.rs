//! The one error type of the crate. Every variant reads as a plain sentence
//! through `Display`, so an interface can show it as it is.

use crate::device_id::DeviceId;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("network problem: {0}")]
    Io(#[from] std::io::Error),
    #[error("the device identity file is unusable: {0}")]
    Identity(String),
    #[error("secure connection failed: {0}")]
    Tls(String),
    #[error(
        "the device at that address is {found}, not the expected {expected}: check the device ID and the address"
    )]
    WrongDevice { expected: DeviceId, found: DeviceId },
    #[error("the other side broke the protocol: {0}")]
    Protocol(String),
    #[error("the other side closed the connection: {0}")]
    Closed(String),
    #[error(
        "the other side does not share the folder \"{0}\" with this device: add this device's ID and the folder on it"
    )]
    FolderNotShared(String),
    #[error("the other side has nothing in the folder \"{0}\" to restore")]
    NothingOffered(String),
    #[error("timed out: {0}")]
    Timeout(String),
    #[error("stopped")]
    Cancelled,
    #[error("{0}")]
    Config(String),
    #[error("not enough room: {0}")]
    TooBig(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// A failure that a new connection attempt can cure (the network, not the
    /// settings): the runner retries these, with backoff.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Io(_) | Self::Closed(_) | Self::Timeout(_))
    }
}

impl From<prost::DecodeError> for Error {
    fn from(e: prost::DecodeError) -> Self {
        Self::Protocol(format!("unreadable message: {e}"))
    }
}
