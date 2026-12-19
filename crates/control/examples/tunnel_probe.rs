//! Asks the bridge box what it sees and prints the reports of the first
//! device behind it for a few seconds: `cargo run -p fades-control
//! --example tunnel_probe [seconds]`.

use std::time::{Duration, Instant};

use fades_control::hid_port::HidPort;
use fades_control::tunnel;

fn main() {
    env_logger::Builder::new()
        .filter_level(log::LevelFilter::Info)
        .init();
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(15);
    let Some(hub) = tunnel::shared() else {
        eprintln!("the bridge box link did not start");
        return;
    };
    let start = Instant::now();
    while hub.hello().is_none() && start.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("hello: {:?}", hub.hello());
    std::thread::sleep(Duration::from_secs(2));
    let devices = hub.devices();
    println!("{} device(s)", devices.len());
    for (n, a) in &devices {
        println!(
            "#{n}: {:04x}:{:04x} {:?} {:?} speed {} streams {:?} hid {:?}",
            a.vendor_id,
            a.product_id,
            a.manufacturer,
            a.product,
            a.speed,
            a.streams,
            a.hid_reports
                .iter()
                .map(|(i, r)| (*i, r.len()))
                .collect::<Vec<_>>()
        );
    }
    if std::env::var_os("DUMP_CONFIG").is_some() {
        for (n, a) in &devices {
            let hex: Vec<String> = a.configuration.iter().map(|b| format!("{b:02x}")).collect();
            println!("#{n} config {}", hex.join(""));
        }
    }
    let Some((_, first)) = devices.first() else {
        return;
    };
    let Some(device) = tunnel::claim(first.vendor_id, first.product_id) else {
        println!("cannot claim it");
        return;
    };
    println!("reading {seconds} s: move a fader, turn a jog");
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut buf = [0u8; 1024];
    let (mut count, mut last) = (0u32, Vec::new());
    while Instant::now() < until {
        match device.read_timeout(&mut buf, 200) {
            Ok(0) => {}
            Ok(n) => {
                count += 1;
                if buf[..n] != last[..] {
                    let hex: Vec<String> = buf[..n].iter().map(|b| format!("{b:02x}")).collect();
                    println!(
                        "{:>6} ms [{n}] {}",
                        start.elapsed().as_millis(),
                        hex.join(" ")
                    );
                    last = buf[..n].to_vec();
                }
            }
            Err(e) => {
                println!("error: {e:?}");
                break;
            }
        }
    }
    println!("{count} reports");
}
