//! The MIDI side of the tunnel: finds the bridge box's tunnel port, feeds
//! what it receives to the hub and gives the hub the port's output.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use midir::{MidiInput, MidiInputConnection, MidiOutput};

use super::Hub;

const SCAN: Duration = Duration::from_secs(2);

pub(super) fn shared() -> Option<Arc<Hub>> {
    static HUB: OnceLock<Option<Arc<Hub>>> = OnceLock::new();
    HUB.get_or_init(|| {
        let hub = Hub::new();
        let watched = Arc::clone(&hub);
        std::thread::Builder::new()
            .name("tunnel".into())
            .spawn(move || watch(&watched))
            .map_err(|e| log::warn!("bridge box: no thread: {e}"))
            .ok()?;
        Some(hub)
    })
    .clone()
}

fn port_names(midi: &MidiInput) -> Vec<String> {
    midi.ports()
        .iter()
        .filter_map(|p| midi.port_name(p).ok())
        .collect()
}

/// Keeps the tunnel port open while the box is there.
fn watch(hub: &Arc<Hub>) {
    let mut open: Option<(String, MidiInputConnection<()>)> = None;
    let mut seen: Vec<String> = Vec::new();
    loop {
        let names = MidiInput::new("Fades").map_or_else(|_| Vec::new(), |m| port_names(&m));
        if names != seen {
            log::info!("bridge box: looking among the MIDI inputs {names:?}");
            seen.clone_from(&names);
        }
        let gone = open.as_ref().is_some_and(|(name, _)| !names.contains(name));
        if gone {
            log::info!("bridge box: its port is gone");
            open = None;
            hub.set_sink(None);
            hub.reset();
        }
        if open.is_none()
            && let Some(name) = names.iter().find(|n| super::is_tunnel_port(n))
        {
            match connect(hub, name) {
                Ok(connection) => {
                    log::info!("bridge box: reading {name}");
                    open = Some((name.clone(), connection));
                    hub.request_hello();
                }
                Err(e) => log::warn!("bridge box: cannot open {name}: {e}"),
            }
        }
        std::thread::sleep(SCAN);
    }
}

fn connect(hub: &Arc<Hub>, name: &str) -> Result<MidiInputConnection<()>, String> {
    let midi_out = MidiOutput::new("Fades").map_err(|e| e.to_string())?;
    let out_port = midi_out
        .ports()
        .into_iter()
        .find(|p| midi_out.port_name(p).is_ok_and(|n| n == name))
        .ok_or("no output port of that name")?;
    let output = midi_out
        .connect(&out_port, "fades-tunnel-out")
        .map_err(|e| e.to_string())?;
    let output = Mutex::new(output);
    hub.set_sink(Some(Box::new(move |frame: &[u8]| {
        if let Ok(mut out) = output.lock()
            && let Err(e) = out.send(frame)
        {
            log::warn!("bridge box: send failed: {e}");
        }
    })));
    let midi_in = MidiInput::new("Fades").map_err(|e| e.to_string())?;
    let in_port = midi_in
        .ports()
        .into_iter()
        .find(|p| midi_in.port_name(p).is_ok_and(|n| n == name))
        .ok_or("no input port of that name")?;
    let receiving = Arc::clone(hub);
    midi_in
        .connect(
            &in_port,
            "fades-tunnel-in",
            move |_, bytes, ()| receiving.receive(bytes),
            (),
        )
        .map_err(|e| e.to_string())
}
