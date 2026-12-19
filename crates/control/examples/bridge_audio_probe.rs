//! Starts an isochronous stream of the device behind the bridge box and lets
//! the box log what arrives: `cargo run -p fades-control --example
//! bridge_audio_probe -- <interface> <alt> <endpoint hex> [clock id hex] [rate] [seconds]`.

use std::time::Duration;

use fades_control::tunnel::{self, message::setup};

fn arg<T: std::str::FromStr>(n: usize) -> Option<T> {
    std::env::args().nth(n).and_then(|s| s.parse().ok())
}

fn hex(n: usize) -> Option<u8> {
    std::env::args()
        .nth(n)
        .and_then(|s| u8::from_str_radix(&s, 16).ok())
}

fn main() {
    env_logger::Builder::new()
        .filter_level(log::LevelFilter::Info)
        .init();
    let (Some(interface), Some(alt), Some(endpoint)) = (arg::<u8>(1), arg::<u8>(2), hex(3)) else {
        eprintln!(
            "usage: bridge_audio_probe <interface> <alt> <endpoint hex> [clock hex] [rate] [seconds]"
        );
        std::process::exit(2);
    };
    let clock = hex(4);
    let rate: u32 = arg(5).unwrap_or(48_000);
    let seconds: u64 = arg(6).unwrap_or(5);
    let Some(hub) = tunnel::shared() else { return };
    std::thread::sleep(Duration::from_secs(3));
    let Some((_, first)) = hub.devices().into_iter().next() else {
        eprintln!("no device behind the box");
        return;
    };
    let Some(device) = tunnel::claim(first.vendor_id, first.product_id) else {
        eprintln!("cannot claim it");
        return;
    };
    if let Some(clock) = clock {
        let set_rate = setup(0x21, 0x01, 0x0100, u16::from(clock) << 8, 4);
        println!(
            "rate: {:?}",
            device.control(set_rate, rate.to_le_bytes().to_vec())
        );
        let get_rate = setup(0xA1, 0x01, 0x0100, u16::from(clock) << 8, 4);
        println!("rate now: {:?}", device.control(get_rate, Vec::new()));
    }
    let set_alt = setup(0x01, 0x0B, u16::from(alt), u16::from(interface), 0);
    println!("alt: {:?}", device.control(set_alt, Vec::new()));
    println!("open: {}", device.open_stream(interface, endpoint, false));
    std::thread::sleep(Duration::from_secs(seconds));
    println!("close: {}", device.open_stream(interface, endpoint, true));
    let set_alt0 = setup(0x01, 0x0B, 0, u16::from(interface), 0);
    println!("alt 0: {:?}", device.control(set_alt0, Vec::new()));
    std::thread::sleep(Duration::from_millis(500));
}
