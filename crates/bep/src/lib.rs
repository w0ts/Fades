//! Block Exchange Protocol for Fades: back up a directory to a compatible
//! sync device and restore it (`run_backup`, `run_restore`: dial out only),
//! and sync between the user's own devices (`Node`: listens, dials a table of
//! peers, optional global discovery and relays). Discovery and relays are
//! opt-in switches in `NodeConfig` and are off by default; with them off
//! nothing but the typed peer addresses is ever contacted.
//!
//! The functions block the calling thread and report progress through a
//! callback; run them on a worker thread and stop them with a
//! [`CancelToken`]. There is no async runtime: one thread per run, with the
//! socket read in short slices.
//!
//! ```no_run
//! use fades_bep::{CancelToken, Config, DeviceId, Identity, Mode};
//! # fn main() -> fades_bep::Result<()> {
//! let identity = Identity::load_or_create("bep-identity".as_ref())?;
//! println!("Tell the NAS this device ID: {}", identity.device_id());
//! let nas: DeviceId = "MFZWI3D-BONSGYC-YLTMRWG-C43ENR5-QXGZDMM-FZWI3DP-BONSGYY-LTMRWAD"
//!     .parse()
//!     .expect("a device ID");
//! let config = Config::new(identity, "nas.local", nas, "fades-backup", "/path/to/snapshot", Mode::Backup);
//! let report = fades_bep::run_backup(&config, &CancelToken::new(), &mut |e| println!("{}", e.message()))?;
//! println!("complete: {}", report.complete);
//! # Ok(())
//! # }
//! ```

pub(crate) mod backup;
pub(crate) mod blocks;
pub mod config;
pub mod device_id;
pub mod discovery;
pub mod discovery_http;
pub mod engine;
pub mod error;
pub mod folder;
pub mod folder_scan;
pub mod frame;
pub mod handshake;
pub mod identity;
pub mod ignore;
pub(crate) mod link;
pub mod local_discovery;
pub mod mdns;
pub mod names;
pub mod nat;
pub mod nat_pmp;
pub mod nat_upnp;
pub(crate) mod needs;
pub mod node;
pub(crate) mod node_conn;
pub(crate) mod node_local;
pub(crate) mod node_net;
pub mod pace;
pub mod pathsafe;
pub mod peers;
pub mod proto;
pub(crate) mod puller;
pub mod relay;
pub mod relay_pool;
pub(crate) mod restore;
mod runner;
pub mod scan;
pub(crate) mod session;
pub mod standing;
pub mod state;
pub(crate) mod sync_session;
pub mod tls;
pub mod traffic;
pub mod vector;

#[cfg(test)]
mod tests;

pub use config::{CancelToken, Config, DEFAULT_PORT, Event, Mode, Report, Tuning};
pub use device_id::{DeviceId, ParseDeviceIdError};
pub use discovery::{DiscoveryConfig, DiscoveryServer, DiscoveryTransport, HttpReply};
pub use discovery_http::HttpsTransport;
pub use error::{Error, Result};
pub use identity::Identity;
pub use local_discovery::{LocalDiscoveryConfig, LocalTransport};
pub use mdns::{MdnsConfig, MdnsTransport};
pub use nat::{Gateway, GatewayFinder, Mapping, NatConfig};
pub use node::{
    ConnectionHandler, IdleHandler, Node, NodeConfig, NodeEvent, PeerConnection, Route,
    SharedFolder, run_sync_node,
};
pub use node_conn::NOT_ACCEPTED;
pub use node_net::NO_ADDRESS;
pub use peers::Peer;
pub use relay::{RelayConfig, RelayServer, RelayStream, RelayTransport, TlsRelayTransport};
pub use relay_pool::{PoolTransport, RelayPool, RelayProber};
pub use runner::{run, run_backup, run_restore};
