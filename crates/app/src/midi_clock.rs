use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fades_control::midi::{ClockHandler, Output};
use fades_engine::{
    ClockInput, Command, MidiClockCommand, MidiClockFeed, MidiClockSink, midi_clock_input,
    midi_clock_tap,
};

pub type ClockHandlers = Arc<dyn Fn() -> ClockHandler + Send + Sync>;

fn stamp_time(anchor: &mut Option<(u64, Instant)>, stamp: u64, now: Instant) -> Instant {
    if stamp == 0 {
        return now;
    }
    if let Some((s0, t0)) = *anchor
        && stamp >= s0
    {
        let at = t0 + Duration::from_micros(stamp - s0);
        if at <= now {
            return at;
        }
    }
    *anchor = Some((stamp, now));
    now
}

const POLL: Duration = Duration::from_micros(500);

fn send_due(feed: &mut MidiClockFeed, now: Instant, mut send: impl FnMut(u8)) -> Option<Instant> {
    while let Some(m) = feed.peek() {
        if m.at > now {
            return Some(m.at);
        }
        feed.pop();
        send(m.byte);
    }
    None
}

const PORT_CHECK: Duration = Duration::from_secs(2);

/// The wanted outputs that are plugged in, in the wanted order.
/// The outputs the clock goes to: every MIDI output present with `all`,
/// else the chosen ones.
fn wanted(all: bool, chosen: &[String], present: &[String]) -> Vec<String> {
    if all {
        present.to_vec()
    } else {
        chosen.to_vec()
    }
}

fn reachable(wanted: &[String], present: &[String]) -> Vec<String> {
    wanted
        .iter()
        .filter(|w| present.contains(w))
        .cloned()
        .collect()
}

/// Sends the engine's clock to every open output, on its own thread.
struct Sender {
    ports: Vec<String>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Sender {
    /// Opens what it can of `ports`; the ports that fail come back with
    /// their errors. Nothing opened: `None`.
    fn open(ports: &[String]) -> (Option<(Self, Command)>, Vec<String>) {
        let mut errors = Vec::new();
        let mut outputs = Vec::new();
        for port in ports {
            match Output::open(port) {
                Ok(output) => outputs.push(output),
                Err(e) => errors.push(e),
            }
        }
        if outputs.is_empty() {
            return (None, errors);
        }
        let opened = outputs.iter().map(|o| o.name.clone()).collect();
        let (tap, mut feed) = midi_clock_tap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let spawned = std::thread::Builder::new()
            .name("midi-clock".into())
            .spawn(move || {
                while !stopping.load(Ordering::Relaxed) {
                    let now = Instant::now();
                    let next = send_due(&mut feed, now, |byte| {
                        for output in &mut outputs {
                            if let Err(e) = output.send(&[byte]) {
                                log::warn!("MIDI clock to {}: {e}", output.name);
                            }
                        }
                    });
                    let wait = next.map_or(POLL, |t| t.saturating_duration_since(now));
                    std::thread::sleep(wait.min(POLL));
                }
            });
        match spawned {
            Ok(thread) => {
                let sender = Self {
                    ports: opened,
                    stop,
                    thread: Some(thread),
                };
                let tap = Command::MidiClock(MidiClockCommand::Tap(Some(tap)));
                (Some((sender, tap)), errors)
            }
            Err(e) => {
                errors.push(e.to_string());
                (None, errors)
            }
        }
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

pub struct MidiClock {
    sender: Option<Sender>,
    pub send: bool,
    pub error: Option<String>,
    input: Arc<Mutex<Option<MidiClockSink>>>,
    handlers: ClockHandlers,
    checked: Instant,
}

impl Default for MidiClock {
    fn default() -> Self {
        let input: Arc<Mutex<Option<MidiClockSink>>> = Arc::default();
        let slot = Arc::clone(&input);
        let handlers: ClockHandlers = Arc::new(move || {
            let slot = Arc::clone(&slot);
            let mut anchor = None;
            Box::new(move |status, spp, stamp| {
                let at = stamp_time(&mut anchor, stamp, Instant::now());
                if let Ok(sink) = slot.lock()
                    && let Some(sink) = &*sink
                {
                    sink.push(ClockInput { at, status, spp });
                }
            })
        });
        Self {
            sender: None,
            send: false,
            error: None,
            input,
            handlers,
            checked: Instant::now(),
        }
    }
}

impl MidiClock {
    pub fn handlers(&self) -> ClockHandlers {
        Arc::clone(&self.handlers)
    }

    fn connect_input(&self, out: &mut Vec<Command>) {
        let (sink, feed) = midi_clock_input();
        if let Ok(mut slot) = self.input.lock() {
            *slot = Some(sink);
        }
        out.push(Command::MidiClock(MidiClockCommand::Input(Some(feed))));
    }

    /// Sends the clock to `ports` while `enabled`. `fresh`: the engine
    /// was just made, so everything is connected again.
    pub fn configure(
        &mut self,
        (enabled, all): (bool, bool),
        ports: &[String],
        offset_ms: i32,
        fresh: bool,
        out: &mut Vec<Command>,
    ) {
        if fresh {
            self.connect_input(out);
        }
        if !enabled {
            self.set_send(false, out);
        }
        let present = if all {
            fades_control::midi::output_ports()
        } else {
            Vec::new()
        };
        let chosen = wanted(all, ports, &present);
        let ports: &[String] = if enabled { &chosen } else { &[] };
        if self.open_ports() == ports && !fresh {
            return;
        }
        Self::set_offset_ms(offset_ms, out);
        let errors = self.reopen(ports, out);
        for e in &errors {
            crate::toast::error(format!("Cannot open the MIDI clock output: {e}"));
        }
        self.error = (!errors.is_empty()).then(|| errors.join("; "));
        if fresh && self.send {
            out.push(Command::MidiClock(MidiClockCommand::Send(true)));
        }
    }

    fn open_ports(&self) -> &[String] {
        self.sender.as_ref().map_or(&[], |s| s.ports.as_slice())
    }

    /// Closes the outputs and opens `ports`; gives the errors.
    fn reopen(&mut self, ports: &[String], out: &mut Vec<Command>) -> Vec<String> {
        self.sender = None;
        out.push(Command::MidiClock(MidiClockCommand::Tap(None)));
        if ports.is_empty() {
            return Vec::new();
        }
        let (sender, errors) = Sender::open(ports);
        if let Some((sender, tap)) = sender {
            self.sender = Some(sender);
            out.push(tap);
        }
        errors
    }

    /// Every few seconds: opens the outputs plugged back in, and lets go of
    /// the ones unplugged.
    pub fn watch(
        &mut self,
        (enabled, all): (bool, bool),
        ports: &[String],
        out: &mut Vec<Command>,
    ) {
        if !enabled || (!all && ports.is_empty()) || self.checked.elapsed() < PORT_CHECK {
            return;
        }
        self.checked = Instant::now();
        let present = fades_control::midi::output_ports();
        let ports = wanted(all, ports, &present);
        let reach = reachable(&ports, &present);
        if reach.as_slice() == self.open_ports() {
            return;
        }
        log::info!("MIDI clock outputs now: {reach:?}");
        let mut errors = self.reopen(&reach, out);
        errors.extend(
            ports
                .iter()
                .filter(|p| !present.contains(p))
                .map(|p| format!("{p} unplugged, waiting for it")),
        );
        self.error = (!errors.is_empty()).then(|| errors.join("; "));
    }

    pub fn set_send(&mut self, on: bool, out: &mut Vec<Command>) {
        if self.send != on {
            self.send = on;
            out.push(Command::MidiClock(MidiClockCommand::Send(on)));
        }
    }

    pub fn set_offset_ms(ms: i32, out: &mut Vec<Command>) {
        out.push(Command::MidiClock(MidiClockCommand::OffsetMs(f64::from(
            ms,
        ))));
    }

    pub fn resync(out: &mut Vec<Command>) {
        out.push(Command::MidiClock(MidiClockCommand::Resync));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_ports_means_every_output_present() {
        let present = ["Jank".to_owned(), "Synth".to_owned()];
        let chosen = ["Synth".to_owned()];
        assert_eq!(wanted(true, &chosen, &present), present);
        assert_eq!(wanted(false, &chosen, &present), chosen);
        assert_eq!(wanted(true, &chosen, &[]), Vec::<String>::new());
    }
    use fades_engine::ClockMessage;

    #[test]
    fn only_due_messages_go_and_the_next_time_comes_back() {
        let (mut tap, mut feed) = midi_clock_tap();
        let now = Instant::now();
        let later = now + Duration::from_millis(5);
        for (at, byte) in [(now, 0xFA), (now, 0xF8), (later, 0xF8)] {
            assert!(tap.push(ClockMessage { at, byte }));
        }
        let mut sent = Vec::new();
        assert_eq!(send_due(&mut feed, now, |b| sent.push(b)), Some(later));
        assert_eq!(sent, [0xFA, 0xF8]);
        assert_eq!(send_due(&mut feed, later, |b| sent.push(b)), None);
        assert_eq!(sent, [0xFA, 0xF8, 0xF8]);
    }

    #[test]
    fn only_the_plugged_in_outputs_are_reached() {
        let wanted = ["Jank", "Jank #2", "Gone"].map(String::from);
        let present = ["Jank #2", "Other", "Jank"].map(String::from);
        assert_eq!(reachable(&wanted, &present), ["Jank", "Jank #2"]);
        assert_eq!(reachable(&wanted, &[]), Vec::<String>::new());
    }

    #[test]
    fn disabling_turns_start_off_and_drops_the_tap() {
        let mut clock = MidiClock::default();
        let mut out = Vec::new();
        clock.set_send(true, &mut out);
        out.clear();
        clock.configure((false, false), &["any".to_owned()], 0, false, &mut out);
        assert!(!clock.send);
        let names: Vec<String> = out.iter().map(|c| format!("{c:?}")).collect();
        assert_eq!(names, ["MidiClock(Send(false))"]);
    }

    #[test]
    fn stamps_keep_their_spacing_from_the_first() {
        let mut anchor = None;
        let t0 = Instant::now();
        assert_eq!(stamp_time(&mut anchor, 1_000, t0), t0);
        let late = t0 + Duration::from_millis(3);
        assert_eq!(
            stamp_time(&mut anchor, 2_000, late),
            t0 + Duration::from_millis(1)
        );
        assert_eq!(stamp_time(&mut anchor, 0, late), late);
        assert_eq!(stamp_time(&mut anchor, 500, late), late);
        assert_eq!(anchor, Some((500, late)));
    }

    #[test]
    fn the_inputs_reach_the_engines_end() {
        let clock = MidiClock::default();
        let mut out = Vec::new();
        clock.connect_input(&mut out);
        let Some(Command::MidiClock(MidiClockCommand::Input(Some(mut feed)))) = out.pop() else {
            panic!("no feed");
        };
        let mut handler = clock.handlers()();
        handler(0xFA, 0, 0);
        assert_eq!(feed.pop().map(|m| m.status), Some(0xFA));
    }

    #[test]
    fn a_missing_port_is_reported() {
        let mut clock = MidiClock::default();
        let mut out = Vec::new();
        clock.configure(
            (true, false),
            &["no such port".to_owned()],
            0,
            false,
            &mut out,
        );
        assert!(clock.error.is_some());
        assert!(clock.sender.is_none());
    }
}
