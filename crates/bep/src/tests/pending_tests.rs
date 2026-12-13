//! A device outside the peer table asks to connect: it is greeted, named,
//! refused and reported, and gets nothing until it is added. A discoverable
//! node announces itself with no peers. All on loopback and fakes.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::net_tests::{
    FakeDiscovery, Recorder, config, discovery_config, local, start, wait_connected, wait_event,
};
use crate::{Identity, NOT_ACCEPTED, NodeEvent, Peer};

#[test]
fn an_unknown_device_is_asked_about_and_gets_nothing_until_added() {
    let (ida, idb) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_id, b_id) = (ida.device_id(), idb.device_id());
    let (ha, hb) = (Recorder::arc(), Recorder::arc());
    // A lists nobody; B lists A by address.
    let a = start(config(ida, Vec::new()), &ha);
    let port = a.listen_port().unwrap();
    let mut cb = config(
        idb,
        vec![
            Peer::new(a_id, "a")
                .with_addresses(vec![local(port)])
                .with_role("someone"),
        ],
    );
    cb.device_name = "Studio\u{7} Mac".into();
    cb.listen_port = None;
    let b = start(cb, &hb);
    let mut log_a = Vec::new();
    wait_event(&a, &mut log_a, |e| {
        matches!(e, NodeEvent::PendingDevice { device, name, address }
            if *device == b_id && name == "Studio Mac" && address.starts_with("127.0.0.1:"))
    });
    // How B lists A came with its greeting, before the request.
    let greeted = log_a.iter().position(
        |e| matches!(e, NodeEvent::Greeted { peer, role } if *peer == b_id && role == "someone"),
    );
    let asked = log_a
        .iter()
        .position(|e| matches!(e, NodeEvent::PendingDevice { .. }));
    assert!(greeted.is_some() && greeted < asked, "{log_a:?}");
    let mut log_b = Vec::new();
    wait_event(
        &b,
        &mut log_b,
        |e| matches!(e, NodeEvent::DialFailed { reason, .. } if reason.contains(NOT_ACCEPTED)),
    );
    // Nothing crossed: no handler ran on either side, nobody is connected.
    assert_eq!((ha.count(), hb.count()), (0, 0));
    assert!(a.connected_peers().is_empty() && b.connected_peers().is_empty());
    assert!(
        log_a.iter().any(|e| e.message()
            == format!("Device Studio Mac ({}) wants to connect", b_id.short_text()))
    );
    // Accepted: B's next attempt gets in, and both see each other.
    a.add_peer(Peer::new(b_id, "b")).unwrap();
    wait_connected(&a, &b, &mut log_a);
    super::wait_until(|| ha.count() == 1 && hb.count() == 1);
}

#[test]
fn a_discoverable_node_with_no_peers_announces_itself() {
    let fake = Arc::new(FakeDiscovery::default());
    let mut c = config(Identity::generate().unwrap(), Vec::new());
    c.discovery = Some(discovery_config(&fake));
    c.discoverable = true;
    let n = start(c, &Recorder::arc());
    super::wait_until(|| fake.announces.load(Ordering::SeqCst) >= 1);
    n.stop();
    // The same node, not discoverable: silent.
    let quiet = Arc::new(FakeDiscovery::default());
    let mut c = config(Identity::generate().unwrap(), Vec::new());
    c.discovery = Some(discovery_config(&quiet));
    let n = start(c, &Recorder::arc());
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(quiet.announces.load(Ordering::SeqCst), 0);
    n.stop();
}

#[test]
fn a_lookup_reports_what_each_server_said() {
    let fake = Arc::new(FakeDiscovery::default());
    let other = Identity::generate().unwrap().device_id();
    let mut c = config(Identity::generate().unwrap(), vec![Peer::new(other, "x")]);
    c.listen_port = None;
    c.discovery = Some(discovery_config(&fake));
    let n = start(c, &Recorder::arc());
    let mut log = Vec::new();
    wait_event(
        &n,
        &mut log,
        |e| matches!(e, NodeEvent::LookedUp { peer, addresses, .. } if *peer == other && addresses.is_empty()),
    );
    wait_event(&n, &mut log, |e| {
        matches!(e, NodeEvent::DialFailed { reason, .. }
            if reason.starts_with(crate::NO_ADDRESS) && reason.contains("discovery servers do not know it"))
    });
}
