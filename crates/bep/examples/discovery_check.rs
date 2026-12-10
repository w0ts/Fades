//! A by-hand check against the public global discovery servers. Never run
//! by the tests; it contacts the internet, so run it only on purpose.
//!
//! `cargo run -p fades-bep --example discovery_check -- lookup <identity file>`
//!   reads an existing identity (never creates one, never prints key
//!   material), prints its device ID and asks the lookup server(s) once
//!   where that device is.
//!
//! `cargo run -p fades-bep --example discovery_check -- selftest`
//!   makes a throwaway identity in memory, announces it to the announce
//!   servers, waits 20 seconds, then looks itself up once.

use std::time::Duration;

use fades_bep::{
    DeviceId, DiscoveryConfig, DiscoveryTransport, HttpsTransport, Identity, discovery,
};

fn lookup_all(identity: &Identity, device: DeviceId) {
    let transport = HttpsTransport::default();
    for server in DiscoveryConfig::public()
        .servers
        .iter()
        .filter(|s| s.lookup)
    {
        match transport.lookup(server, identity, device) {
            Ok(reply) => println!(
                "lookup {server}: status {}, retry-after {:?}, body {}",
                reply.status,
                reply.retry_after,
                String::from_utf8_lossy(&reply.body)
            ),
            Err(e) => println!("lookup {server}: error: {e}"),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("lookup") => {
            let Some(path) = args.get(1) else {
                eprintln!("usage: lookup <identity file>");
                std::process::exit(2);
            };
            let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
                eprintln!("cannot read the identity: {e}");
                std::process::exit(1);
            });
            let identity = Identity::from_text(&text).unwrap_or_else(|e| {
                eprintln!("unusable identity: {e}");
                std::process::exit(1);
            });
            println!("device {}", identity.device_id());
            // The lookup is made with a throwaway certificate: the asked
            // device's own key is not used on the network.
            let asker = Identity::generate().expect("identity");
            lookup_all(&asker, identity.device_id());
        }
        Some("selftest") => {
            let me = Identity::generate().expect("identity");
            println!("throwaway device {}", me.device_id());
            let transport = HttpsTransport::default();
            let addresses = vec!["tcp://:22000".to_owned()];
            for server in DiscoveryConfig::public()
                .servers
                .iter()
                .filter(|s| s.announce)
            {
                match discovery::announce_once(&transport, server, &me, &addresses) {
                    Ok(again) => println!("announce {server}: ok, again in {} s", again.as_secs()),
                    Err(e) => println!("announce {server}: error: {e}"),
                }
            }
            std::thread::sleep(Duration::from_secs(20));
            lookup_all(&me, me.device_id());
        }
        _ => {
            eprintln!("usage: discovery_check lookup <identity file> | selftest");
            std::process::exit(2);
        }
    }
}
