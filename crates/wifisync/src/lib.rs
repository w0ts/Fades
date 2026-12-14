//! Wi-Fi sync between two Fades devices on the same network (stage 1a):
//! the desktop's library flows to the tablet, read only.
//!
//! No UI and no app wiring live here. The pieces:
//!
//! - [`identity`]: a device's self-signed key and certificate, its fingerprint.
//! - [`pins`]: the fingerprints of the devices this one trusts.
//! - [`pairing`]: the QR text, its matrix, the single-use secret and the proof.
//! - [`wire`]: framed TCP messages (JSON control, gzip, raw blobs).
//! - [`tls`]: mutual TLS where a certificate is accepted by its fingerprint.
//! - [`server`] and [`client`]: blocking sockets on worker threads, with a stop flag.
//! - [`discovery`]: Bonjour `_fades-sync._tcp`.
//! - [`audio`]: stage 2, the audio files of chosen playlists (resumable, hash checked).
//!
//! The library side (export batches, the read-only `remote_*` tables) is
//! `fades_library::remote`. LAN only: nothing here talks to the internet.

pub mod audio;
pub mod client;
pub mod discovery;
mod error;
mod hex;
pub mod identity;
pub mod items;
pub mod offers;
pub mod pairing;
pub mod pins;
pub mod server;
mod stop;
mod tls;
pub mod wire;

pub use audio::{
    AudioOptions, AudioProgress, AudioProgressFn, AudioReport, AudioSink, Failed, Wanted,
};
pub use client::{Client, PairedDevice, Peer, Progress, ProgressFn, PullOptions, PullReport};
pub use error::{Error, Result};
pub use identity::{Fingerprint, Identity};
pub use items::{ItemInfo, ItemSource, Items, ItemsReport, Received};
pub use offers::{
    Inbox, Incoming, Kind, OFFER_LIFETIME, OutState, OutView, Outgoing, RawOffer, Scope,
};
pub use pairing::{PairError, PairingPayload, QrMatrix};
pub use pins::Pins;
pub use server::{Gate, Pacer, PlaceRoots, Server, ServerOptions, ServerStats};
pub use stop::StopFlag;

#[cfg(test)]
mod tests;
