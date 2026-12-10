//! Local network discovery threads of a node: the UDP broadcast compatible
//! with the other program (desktop only) and mDNS (every platform). What they
//! hear is offered to the dialers as nearest-first addresses, and only for
//! devices already in the peer table. Both wait while the peer table is
//! empty and the node is not discoverable.

use std::sync::Arc;
use std::time::{Duration, Instant};

use rand::Rng as _;

use crate::local_discovery::{self, Announce, LocalTransport, UdpLocal};
use crate::mdns::{Advert, MdnsTransport, SystemMdns};
use crate::node::{NodeEvent, Shared};
use crate::node_net::{hint_ttl, sleep_unless_stopped, wait_for_peers};

pub(crate) fn start(shared: &Arc<Shared>) {
    if shared.local_discovery.is_some() && local_discovery::available() {
        shared.spawn("local", udp_loop);
    }
    if shared.mdns.is_some() {
        shared.spawn("mdns", mdns_loop);
    }
}

fn listen_port(shared: &Shared) -> Option<u16> {
    shared.listen_port.lock().ok().and_then(|p| *p)
}

fn udp_loop(shared: &Arc<Shared>) {
    let Some(config) = shared.local_discovery.clone() else {
        return;
    };
    if !wait_for_peers(shared) {
        return;
    }
    let Some(port) = listen_port(shared) else {
        return;
    };
    let transport: Arc<dyn LocalTransport> = match config.transport {
        Some(t) => t,
        None => match UdpLocal::open() {
            Ok(t) => Arc::new(t),
            Err(e) => {
                shared.emit(NodeEvent::Error(format!("local discovery: {e}")));
                return;
            }
        },
    };
    let me = shared.identity.device_id();
    let instance: i64 = rand::thread_rng().r#gen::<i64>().abs();
    let packet = local_discovery::encode(&Announce {
        id: me.as_bytes().to_vec(),
        addresses: vec![format!("tcp://:{port}")],
        instance_id: instance,
    });
    let mut next = Instant::now();
    while !shared.stopping() {
        if Instant::now() >= next {
            if let Err(e) = transport.send(&packet) {
                shared.emit(NodeEvent::Error(format!("local discovery: {e}")));
            }
            next = Instant::now() + config.interval;
        }
        match transport.recv(Duration::from_millis(100)) {
            Ok(Some((bytes, source))) => {
                if let Ok(heard) = local_discovery::hear(&bytes, source)
                    && heard.device != me
                    && heard.instance_id != instance
                {
                    shared.add_hints(
                        heard.device,
                        &heard.addresses,
                        config.interval * 3,
                        "broadcast",
                    );
                }
            }
            Ok(None) => {}
            Err(_) => {
                sleep_unless_stopped(&shared.cancel, Duration::from_millis(200));
            }
        }
    }
}

fn mdns_loop(shared: &Arc<Shared>) {
    let Some(config) = shared.mdns.clone() else {
        return;
    };
    if !wait_for_peers(shared) {
        return;
    }
    let Some(port) = listen_port(shared) else {
        return;
    };
    let transport: Arc<dyn MdnsTransport> =
        config.transport.unwrap_or_else(|| Arc::new(SystemMdns));
    let me = shared.identity.device_id();
    let advert = Advert {
        device: me,
        port,
        host_name: shared.device_name.clone(),
    };
    let mut session = match transport.start(&advert) {
        Ok(s) => s,
        Err(e) => {
            shared.emit(NodeEvent::Error(format!("mDNS: {e}")));
            return;
        }
    };
    let mut denied = false;
    while !shared.stopping() {
        if let Some(found) = session.next(Duration::from_millis(100))
            && found.device != me
        {
            shared.add_hints(found.device, &found.as_addresses(), hint_ttl(), "mDNS");
        }
        if session.denied() != denied {
            denied = !denied;
            shared.emit(NodeEvent::LocalAccess {
                how: "mDNS".to_string(),
                denied,
            });
        }
    }
}
