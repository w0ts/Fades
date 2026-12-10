use crate::pairing::PairError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("network error: {0}")]
    Io(std::io::Error),
    #[error("TLS error: {0}")]
    Tls(String),
    #[error("the other side closed the connection")]
    Closed,
    #[error("the other side stopped answering")]
    Timeout,
    #[error("stopped")]
    Stopped,
    #[error("frame of {0} bytes is over the limit")]
    FrameTooLarge(usize),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("the other side refused: {0}")]
    Refused(String),
    /// The desktop will not sync now (a deck is playing).
    #[error("the computer is busy: {0}")]
    Busy(String),
    /// The desktop does not know this device: it was forgotten there, or
    /// never paired.
    #[error("this device is not paired with the computer")]
    Unpaired,
    #[error("pairing failed: {0}")]
    Pairing(#[from] PairError),
    #[error("invalid identity: {0}")]
    Identity(String),
    #[error("library error: {0}")]
    Library(#[from] fades_library::Error),
    #[error("cannot find an address for {0}")]
    NoAddress(String),
    /// The device that receives audio has no room left. Not worth a retry.
    #[error("this device is out of storage space")]
    StorageFull,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// A cut or stalled connection: worth trying again from the cursors.
    /// Everything else (a refused pin, a bad frame, a stop) is final.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Io(_) | Self::Closed | Self::Timeout)
    }
}

impl From<std::io::Error> for Error {
    /// A TLS failure that comes through a socket read or write (a refused
    /// certificate, an alert) is a `Tls` error, which is final; the rest is
    /// plain network trouble.
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::StorageFull {
            return Self::StorageFull;
        }
        if let Some(tls) = e.get_ref().and_then(|i| i.downcast_ref::<rustls::Error>()) {
            return Self::Tls(tls.to_string());
        }
        Self::Io(e)
    }
}
