//! Flashes a firmware into the bridge box: `cargo run -p fades-control
//! --example bridge_flash -- <file.hex>`. Erases the board first.
//! `bridge_flash --loader` only restarts the box into its loader.

use fades_control::tunnel::flash::{self, Step};

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: bridge_flash <file.hex> | --loader");
        std::process::exit(2);
    };
    if path == "--loader" {
        let found = hidapi::HidApi::new().is_ok_and(|api| flash::request_restart(&api));
        println!(
            "{}",
            if found {
                "restart asked"
            } else {
                "no box found"
            }
        );
        return;
    }
    let hex = match std::fs::read_to_string(&path) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{path}: {e}");
            std::process::exit(1);
        }
    };
    let result = flash::flash(&hex, |step| match step {
        Step::Writing(i, n) if i != n && i % 25 != 0 => {}
        other => println!("{other:?}"),
    });
    if let Err(e) = result {
        eprintln!("flash failed: {e}");
        std::process::exit(1);
    }
}
