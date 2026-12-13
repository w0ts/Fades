//! One connection of a node, from the greeting to the end: Hello, one
//! `ClusterConfig` each way, duplicate resolution, then the handler.

use std::sync::Arc;
use std::time::Instant;

use crate::config::CancelToken;
use crate::frame::Message;
use crate::identity::Identity;
use crate::link::Link;
use crate::node::{NodeEvent, PeerConnection, Route, Shared};
use crate::peers::Peer;
use crate::proto::{self, Compression, Device, Folder};
use crate::session::SLICE;
use crate::tls::Io;
use crate::{Error, Result};

fn hello(shared: &Shared, role: &str) -> proto::Hello {
    proto::Hello {
        device_name: shared.device_name.clone(),
        client_name: "Fades".into(),
        client_version: env!("CARGO_PKG_VERSION").into(),
        num_connections: 1,
        timestamp: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as i64),
        role: role.to_owned(),
    }
}

/// Our `ClusterConfig` for one peer: the handler's own folders when it has
/// them, else the node's folder list (each folder only for the peers it is
/// offered to), with both devices listed.
pub(crate) fn cluster_config(shared: &Shared, peer: &Peer) -> proto::ClusterConfig {
    if let Some(folders) = shared.handler.folders_for(peer.device_id) {
        return proto::ClusterConfig {
            folders,
            secondary: false,
        };
    }
    let me = shared.identity.device_id();
    let folders = shared
        .folder_list()
        .iter()
        .filter(|f| f.offered_to(peer.device_id))
        .map(|f| Folder {
            id: f.id.clone(),
            label: if f.label.is_empty() {
                f.id.clone()
            } else {
                f.label.clone()
            },
            r#type: f.kind as i32,
            stop_reason: 0,
            devices: vec![
                Device {
                    id: me.as_bytes().to_vec(),
                    name: shared.device_name.clone(),
                    compression: Compression::Metadata as i32,
                    index_id: f.index_id,
                    max_sequence: f.max_sequence,
                    ..Device::default()
                },
                Device {
                    id: peer.device_id.as_bytes().to_vec(),
                    name: peer.name.clone(),
                    compression: Compression::Metadata as i32,
                    ..Device::default()
                },
            ],
        })
        .collect();
    proto::ClusterConfig {
        folders,
        secondary: false,
    }
}

/// The compression the peer wants for what we send it: the setting in the
/// entry that names our device, `Metadata` when it says nothing.
pub(crate) fn compression_wanted(remote: &proto::ClusterConfig, me: &Identity) -> Compression {
    let id = me.device_id();
    remote
        .folders
        .iter()
        .flat_map(|f| f.devices.iter())
        .find(|d| d.id == id.as_bytes())
        .and_then(|d| Compression::try_from(d.compression).ok())
        .unwrap_or(Compression::Metadata)
}

/// The peer's `ClusterConfig` must be the first real message.
fn await_cluster_config(link: &mut Link, shared: &Shared) -> Result<proto::ClusterConfig> {
    let started = Instant::now();
    loop {
        match link.recv(SLICE)? {
            Some(Message::ClusterConfig(cc)) => return Ok(cc),
            Some(Message::Close(c)) => {
                return Err(Error::Closed(crate::session::close_reason(&c)));
            }
            Some(Message::Ping) | None => {}
            Some(_) => {
                return Err(Error::Protocol(
                    "the first message was not the cluster configuration".into(),
                ));
            }
        }
        if started.elapsed() >= shared.tuning.handshake_timeout {
            return Err(Error::Timeout(
                "the other side sent no cluster configuration".into(),
            ));
        }
    }
}

/// A connection that passed the greeting and the cluster configuration
/// exchange and is registered as the live one for its peer.
pub(crate) struct Established {
    link: Link,
    peer: Peer,
    route: Route,
    remote_name: String,
    remote: proto::ClusterConfig,
    cancel: CancelToken,
    number: u64,
    generation: u64,
}

/// Greets, exchanges cluster configurations and registers. `Ok(None)` when
/// another connection to the same device is kept instead (this one is
/// closed). `by_us` is true when this node dialled.
pub(crate) fn establish(
    shared: &Arc<Shared>,
    io: Box<dyn Io>,
    peer: &Peer,
    route: Route,
    by_us: bool,
) -> Result<Option<Established>> {
    let mut link = Link::new(io, shared.cancel.clone(), shared.tuning.clone());
    let theirs = link.hello(&hello(shared, &peer.role))?;
    shared.emit(NodeEvent::Greeted {
        peer: peer.device_id,
        role: theirs.role.clone(),
    });
    let remote_name = if theirs.device_name.is_empty() {
        theirs.client_name
    } else {
        theirs.device_name
    };
    let generation = shared.effective_generation();
    link.send(&Message::ClusterConfig(cluster_config(shared, peer)))?;
    let remote = await_cluster_config(&mut link, shared)?;
    link.set_compression(compression_wanted(&remote, &shared.identity));

    let cancel = CancelToken::new();
    let relayed = matches!(route, Route::Relay { .. });
    let Some(number) = shared.register(peer.device_id, by_us, relayed, &cancel) else {
        link.close("another connection to this device is kept");
        return Ok(None);
    };
    if shared.stopping() {
        cancel.cancel();
    }
    link.set_cancel(cancel.clone());
    shared.emit(NodeEvent::Connected {
        peer: peer.device_id,
        name: remote_name.clone(),
        route: route.clone(),
    });
    Ok(Some(Established {
        link,
        peer: peer.clone(),
        route,
        remote_name,
        remote,
        cancel,
        number,
        generation,
    }))
}

/// Runs an established connection through the handler to its end. Reports
/// `Disconnected`.
pub(crate) fn serve(shared: &Arc<Shared>, est: Established) -> Result<()> {
    let Established {
        link,
        peer,
        route,
        remote_name,
        remote,
        cancel,
        number,
        generation,
    } = est;
    let mut connection = PeerConnection {
        link,
        peer: peer.clone(),
        route,
        remote_name,
        remote,
        cancel,
        shared: Some(Arc::clone(shared)),
        seen_generation: generation,
    };
    let result = shared.handler.handle(&mut connection);
    let was_registered = shared.unregister(peer.device_id, number);
    let reason = match &result {
        Ok(()) => {
            connection.link.close("done");
            "finished".to_string()
        }
        Err(Error::Cancelled) => "stopped".to_string(),
        Err(e) => e.to_string(),
    };
    // A connection a newer one replaced (the relay link of an upgrade) ends
    // without a word: the peer is still connected, and a Disconnected would
    // show it offline with the error "stopped".
    if was_registered {
        shared.emit(NodeEvent::Disconnected {
            peer: peer.device_id,
            reason,
        });
    }
    result
}

/// The reason a device outside the peer table is given when it is closed.
pub const NOT_ACCEPTED: &str = "this device is not accepted on the other device yet";

/// The longest device name taken from an unknown device's greeting.
const MAX_NAME: usize = 64;

/// A device outside the peer table: greet it (both greetings go first in
/// the protocol, so that is how its name is learned), close with
/// [`NOT_ACCEPTED`] and report it. It never gets our device name, a cluster
/// configuration, an index or any data.
pub(crate) fn refuse_unknown(
    shared: &Arc<Shared>,
    io: Box<dyn Io>,
    device: crate::DeviceId,
    address: String,
) {
    let mut link = Link::new(io, shared.cancel.clone(), shared.tuning.clone());
    // Like the official program: an unknown device is not told our name.
    let anonymous = proto::Hello {
        device_name: String::new(),
        ..hello(shared, "")
    };
    let name = match link.hello(&anonymous) {
        Ok(theirs) => {
            link.close(NOT_ACCEPTED);
            if !shared.stopping() {
                shared.emit(NodeEvent::Greeted {
                    peer: device,
                    role: theirs.role.clone(),
                });
            }
            theirs
                .device_name
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_NAME)
                .collect::<String>()
                .trim()
                .to_owned()
        }
        Err(_) => String::new(),
    };
    if !shared.stopping() {
        shared.emit(NodeEvent::PendingDevice {
            device,
            name,
            address,
        });
    }
}

/// [`establish`] then [`serve`] on this thread.
pub(crate) fn run(
    shared: &Arc<Shared>,
    io: Box<dyn Io>,
    peer: &Peer,
    route: Route,
    by_us: bool,
) -> Result<()> {
    match establish(shared, io, peer, route, by_us)? {
        Some(est) => serve(shared, est),
        None => Ok(()),
    }
}
