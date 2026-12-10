//! Which interface sends to which known peer, without any socket: a pure
//! function so the choice is tested on its own.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use crate::net::Addr;

/// An address inside a VPN overlay (the shared `100.64.0.0/10` range and the
/// unique-local `fd7a:115c:a1e0::/48` range of the common mesh VPN): Link
/// never sends to or from one.
pub(crate) fn is_vpn(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 0x40,
        IpAddr::V6(a) => a.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

fn v4_in(gateway: Ipv4Addr, prefix: u8, peer: Ipv4Addr) -> bool {
    let bits = u32::from(prefix.min(32));
    let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
    u32::from(gateway) & mask == u32::from(peer) & mask
}

/// Whether `peer` is reachable on the link `gateway` sits on. For IPv6 only
/// link-local peers count; one that names a scope must name this one.
fn on_link(gateway: Addr, peer: SocketAddr) -> bool {
    match (gateway.ip, peer) {
        (IpAddr::V4(g), SocketAddr::V4(p)) => v4_in(g, gateway.prefix, *p.ip()),
        (IpAddr::V6(_), SocketAddr::V6(p)) => {
            p.ip().is_unicast_link_local() && (p.scope_id() == 0 || p.scope_id() == gateway.scope)
        }
        _ => false,
    }
}

/// The sends of one round: each known peer once, from the interface whose
/// subnet holds it (the longest prefix when several do). Never the default
/// route: a peer on no subnet is left out. Peers in a VPN range and VPN
/// interfaces are skipped. IPv6 link-local
/// peers without a scope go out on every IPv6 interface.
pub(crate) fn plan_sends(gateways: &[Addr], peers: &[SocketAddr]) -> Vec<(Addr, SocketAddr)> {
    let mut out: Vec<(Addr, SocketAddr)> = Vec::new();
    for &peer in peers {
        if is_vpn(peer.ip()) {
            continue;
        }
        let usable = gateways
            .iter()
            .filter(|g| !is_vpn(g.ip) && on_link(**g, peer));
        let best = match peer {
            SocketAddr::V4(_) => usable.max_by_key(|g| g.prefix).into_iter().collect(),
            SocketAddr::V6(_) => usable.collect::<Vec<_>>(),
        };
        for g in best {
            if !out.contains(&(*g, peer)) {
                out.push((*g, peer));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gw(ip: &str, prefix: u8, scope: u32) -> Addr {
        Addr {
            ip: ip.parse().unwrap(),
            scope,
            prefix,
        }
    }

    fn peer(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn a_peer_is_sent_to_from_the_interface_whose_subnet_holds_it() {
        let wifi = gw("192.168.1.5", 24, 0);
        let wired = gw("10.0.0.5", 24, 0);
        let plan = plan_sends(
            &[wifi, wired],
            &[peer("10.0.0.9:20809"), peer("192.168.1.7:20809")],
        );
        assert_eq!(
            plan,
            [
                (wired, peer("10.0.0.9:20809")),
                (wifi, peer("192.168.1.7:20809"))
            ]
        );
    }

    #[test]
    fn a_peer_on_no_subnet_is_left_out_not_sent_by_the_default_route() {
        let wifi = gw("192.168.1.5", 24, 0);
        assert_eq!(plan_sends(&[wifi], &[peer("192.168.2.7:20809")]), []);
        assert_eq!(plan_sends(&[wifi], &[peer("8.8.8.8:20809")]), []);
    }

    #[test]
    fn vpn_addresses_and_vpn_interfaces_are_skipped() {
        let wifi = gw("192.168.1.5", 24, 0);
        let tailnet = gw("100.101.102.103", 10, 0);
        let plan = plan_sends(
            &[wifi, tailnet],
            &[
                peer("100.101.102.9:20809"),
                peer("[fd7a:115c:a1e0::5]:20809"),
                peer("192.168.1.7:20809"),
            ],
        );
        assert_eq!(plan, [(wifi, peer("192.168.1.7:20809"))]);
        assert_eq!(plan_sends(&[tailnet], &[peer("100.64.1.1:20809")]), []);
        assert!(!is_vpn("100.63.0.1".parse().unwrap()));
        assert!(!is_vpn("100.128.0.1".parse().unwrap()));
    }

    #[test]
    fn a_peer_is_planned_once() {
        let wifi = gw("192.168.1.5", 24, 0);
        let wide = gw("192.168.1.6", 16, 0);
        let plan = plan_sends(
            &[wifi, wide],
            &[peer("192.168.1.7:20809"), peer("192.168.1.7:20809")],
        );
        assert_eq!(plan, [(wifi, peer("192.168.1.7:20809"))], "longest prefix");
    }

    #[test]
    fn an_ipv6_peer_goes_out_on_the_interface_of_its_scope() {
        let en0 = gw("fe80::1", 64, 4);
        let en1 = gw("fe80::2", 64, 9);
        let scoped = SocketAddr::V6(std::net::SocketAddrV6::new(
            "fe80::7".parse().unwrap(),
            20809,
            0,
            9,
        ));
        assert_eq!(plan_sends(&[en0, en1], &[scoped]), [(en1, scoped)]);
        let unscoped = peer("[fe80::7]:20809");
        assert_eq!(
            plan_sends(&[en0, en1], &[unscoped]),
            [(en0, unscoped), (en1, unscoped)]
        );
        assert_eq!(plan_sends(&[en0], &[peer("[2001:db8::7]:20809")]), []);
        assert_eq!(plan_sends(&[en0], &[peer("192.168.1.7:20809")]), []);
    }
}
