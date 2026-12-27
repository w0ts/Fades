use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fades_control::midi::{ClockHandler, Output};
use fades_engine::{
    ClockInput, ClockMessage, Command, MidiClockCommand, MidiClockFeed, MidiClockSink,
    midi_clock_input, midi_clock_tap,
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
/// The last of the wait for a tick is spent awake: a sleeping thread, even
/// at real-time priority, wakes some tens of microseconds late. Windows
/// wakes it up to about a millisecond late.
const AWAKE: Duration = Duration::from_micros(if cfg!(windows) { 1_000 } else { 50 });

/// How long to sleep with the next message due in `wait` (`None`: nothing
/// queued); no sleep at all just before it.
pub(crate) fn sleep_for(wait: Option<Duration>) -> Option<Duration> {
    match wait {
        None => Some(POLL),
        Some(wait) => wait
            .checked_sub(AWAKE)
            .filter(|left| !left.is_zero())
            .map(|left| left.min(POLL)),
    }
}

fn send_due(
    feed: &mut MidiClockFeed,
    now: Instant,
    mut send: impl FnMut(ClockMessage),
) -> Option<Instant> {
    while let Some(m) = feed.peek() {
        if m.at > now {
            return Some(m.at);
        }
        feed.pop();
        send(m);
    }
    None
}

/// The MIDI clock offsets: each output's own (by its name), else the one
/// offset of earlier versions. Positive sends earlier.
#[derive(Debug, Clone, Copy)]
pub struct Offsets<'a> {
    pub own: &'a BTreeMap<String, i32>,
    pub default: i32,
}

impl<'a> Offsets<'a> {
    pub fn of(settings: &'a crate::prefs::Settings) -> Self {
        Self {
            own: &settings.midi_clock_offsets,
            default: settings.midi_clock_offset_ms,
        }
    }

    /// The offset of the output `port`.
    pub fn of_port(&self, port: &str) -> i32 {
        self.own.get(port).copied().unwrap_or(self.default)
    }
}

/// How early the engine sends the clock (the earliest output's offset),
/// and how long each output then waits before it sends: outputs with
/// `offsets` each go out their own offset early.
pub fn lead_and_waits(offsets: &[i32]) -> (i32, Vec<i32>) {
    let lead = offsets.iter().copied().max().unwrap_or(0);
    (lead, offsets.iter().map(|o| lead - o).collect())
}

/// One output's messages still to send.
struct Queue {
    messages: VecDeque<(Instant, u8)>,
    /// The last message's time by the engine, and the wait it got.
    last: Option<(Instant, Duration)>,
}

/// What each output has still to send, each message at the engine's time
/// plus the output's wait.
struct Waiting {
    queues: Vec<Queue>,
}

/// The wait `passed` after one of `from`, on its way to `to`: it moves no
/// faster than the engine slides its ticks onto a new offset, so the two
/// changes of one new offset cancel out and the ticks stay even.
fn slid_wait(from: Duration, to: Duration, passed: Duration) -> Duration {
    let most = passed.mul_f64(fades_engine::MIDI_CLOCK_MAX_SLIDE);
    to.clamp(from.saturating_sub(most), from + most)
}

impl Waiting {
    fn new(outputs: usize) -> Self {
        Self {
            queues: (0..outputs)
                .map(|_| Queue {
                    messages: VecDeque::with_capacity(64),
                    last: None,
                })
                .collect(),
        }
    }

    /// Queues `m` for every output, `waits` (ms) after its time.
    fn push(&mut self, m: ClockMessage, waits: &[AtomicI32]) {
        for (queue, wait) in self.queues.iter_mut().zip(waits) {
            let ms = u64::try_from(wait.load(Ordering::Relaxed)).unwrap_or(0);
            let wanted = Duration::from_millis(ms);
            let wait = queue.last.map_or(wanted, |(at, wait)| {
                slid_wait(wait, wanted, m.at.saturating_duration_since(at))
            });
            queue.last = Some((m.at, wait));
            queue.messages.push_back((m.at + wait, m.byte));
        }
    }

    /// Sends what is due by `now` to its output; the time the next one is
    /// due.
    fn send_due(&mut self, now: Instant, mut send: impl FnMut(usize, u8)) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        for (output, queue) in self.queues.iter_mut().enumerate() {
            while let Some(&(at, byte)) = queue.messages.front() {
                if at > now {
                    next = Some(next.map_or(at, |n| n.min(at)));
                    break;
                }
                queue.messages.pop_front();
                send(output, byte);
            }
        }
        next
    }
}

/// How long a closing sender waits for the engine to take its end back.
const SETTLE: Duration = Duration::from_millis(100);
/// The longest a closing sender goes on.
const FINISH_MAX: Duration = Duration::from_secs(3);

/// Whether a sender closing for `closing` is done: the engine has had time
/// to stop queueing and what it queued (for when its audio is heard, so
/// ahead of now) has gone, or it has taken too long.
fn finished(closing: Duration, empty: bool) -> bool {
    closing >= FINISH_MAX || (empty && closing >= SETTLE)
}

const PORT_CHECK: Duration = Duration::from_secs(2);

/// Whether the clock goes to some output, plugged in or not.
fn wants_outputs(enabled: bool, all: bool, chosen: &[String]) -> bool {
    enabled && (all || !chosen.is_empty())
}

/// The outputs the clock goes to: every MIDI output present with `all`,
/// else the chosen ones.
pub fn wanted(all: bool, chosen: &[String], present: &[String]) -> Vec<String> {
    if all {
        present.to_vec()
    } else {
        chosen.to_vec()
    }
}

/// `ports` without those of the boxes named in `driven`: their decks send
/// them a clock of their own.
fn not_driven(ports: &[String], driven: &[String]) -> Vec<String> {
    ports
        .iter()
        .filter(|p| !driven.iter().any(|d| p.contains(d.as_str())))
        .cloned()
        .collect()
}

/// The wanted outputs that are plugged in, in the wanted order.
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
    /// How long each output waits after the engine's time, in ms.
    waits: Arc<[AtomicI32]>,
    stop: Arc<AtomicBool>,
    /// Send what is queued, then end.
    finish: Arc<AtomicBool>,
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
        let waits: Arc<[AtomicI32]> = outputs.iter().map(|_| AtomicI32::new(0)).collect();
        let (tap, mut feed) = midi_clock_tap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let finish = Arc::new(AtomicBool::new(false));
        let finishing = Arc::clone(&finish);
        let waiting_for = Arc::clone(&waits);
        let spawned = std::thread::Builder::new()
            .name("midi-clock".into())
            .spawn(move || {
                if let Err(e) = fades_engine::promote_clock_thread() {
                    log::warn!("MIDI clock without real-time priority: {e}");
                }
                let mut waiting = Waiting::new(outputs.len());
                let mut closing = None;
                while !stopping.load(Ordering::Relaxed) {
                    let now = Instant::now();
                    let feed_next = send_due(&mut feed, now, |m| waiting.push(m, &waiting_for));
                    let queued_next = waiting.send_due(now, |i, byte| {
                        let output = &mut outputs[i];
                        if let Err(e) = output.send(&[byte]) {
                            log::warn!("MIDI clock to {}: {e}", output.name);
                        }
                    });
                    let next = match (feed_next, queued_next) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    if finishing.load(Ordering::Relaxed)
                        && finished(
                            now.saturating_duration_since(*closing.get_or_insert(now)),
                            next.is_none(),
                        )
                    {
                        break;
                    }
                    let wait = next.map(|t| t.saturating_duration_since(Instant::now()));
                    match sleep_for(wait) {
                        Some(time) => std::thread::sleep(time),
                        None => std::hint::spin_loop(),
                    }
                }
            });
        match spawned {
            Ok(thread) => {
                let sender = Self {
                    ports: opened,
                    waits,
                    stop,
                    finish,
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

impl Sender {
    /// Closes once the queued messages (a stop among them) have gone. Not on
    /// Windows, where the port cannot be opened again until it is closed.
    fn finish(mut self) {
        if cfg!(windows) {
            return;
        }
        self.finish.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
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
    /// How early the engine sends the clock, in ms (see [`lead_and_waits`]).
    lead: i32,
    pub send: bool,
    gate: crate::midi_clock_gate::ClockGate,
    /// The engine's last start after silence seen.
    started: u32,
    pub error: Option<String>,
    input: Arc<Mutex<Option<MidiClockSink>>>,
    handlers: ClockHandlers,
    checked: Instant,
    /// Lists the output ports off the UI thread: that can wait on `CoreMIDI`.
    scan: crate::audio_watch::Worker<Vec<String>>,
    /// The settings changed: the next listing comes at once, and what
    /// cannot be opened is told.
    asked: bool,
    /// The fresh engine is told to send once its outputs are open.
    resend: bool,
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
            lead: 0,
            send: false,
            gate: crate::midi_clock_gate::ClockGate::default(),
            started: 0,
            error: None,
            input,
            handlers,
            checked: Instant::now(),
            scan: crate::audio_watch::Worker::new("midi-ports"),
            asked: false,
            resend: false,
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

    /// The settings changed: sends the clock to `ports` (every output with
    /// `all`) while `enabled`. The outputs are listed off the UI thread and
    /// opened once that is done (`watch`). `fresh`: the engine was just
    /// made, so everything is connected again.
    pub fn configure(
        &mut self,
        (enabled, all): (bool, bool),
        ports: &[String],
        offsets: Offsets<'_>,
        fresh: bool,
        out: &mut Vec<Command>,
    ) {
        if fresh {
            self.connect_input(out);
        }
        if !enabled {
            self.set_send(false, out);
        }
        let wants = wants_outputs(enabled, all, ports);
        if fresh || (!wants && self.sender.is_some()) {
            // A fresh engine does not feed the outputs open until now.
            self.close(out);
        }
        self.apply_offsets(offsets, fresh, out);
        self.error = None;
        self.asked = wants;
        self.resend = fresh && wants;
        if fresh && !wants && self.send {
            out.push(Command::MidiClock(MidiClockCommand::Send(true)));
        }
    }

    /// Gives each open output its own offset: the engine sends the clock
    /// as early as the earliest of them, and the others wait. The engine
    /// hears of it when that changes, or always when `fresh`.
    fn apply_offsets(&mut self, offsets: Offsets<'_>, fresh: bool, out: &mut Vec<Command>) {
        let own: Vec<i32> = self
            .open_ports()
            .iter()
            .map(|p| offsets.of_port(p))
            .collect();
        let (lead, waits) = lead_and_waits(&own);
        if let Some(sender) = &self.sender {
            for (slot, wait) in sender.waits.iter().zip(waits) {
                slot.store(wait, Ordering::Relaxed);
            }
        }
        if fresh || self.lead != lead {
            self.lead = lead;
            Self::set_offset_ms(lead, out);
        }
    }

    /// The clock goes out to an output that is not there (the tests open
    /// no port).
    #[cfg(test)]
    pub(crate) fn pretend_sending(&mut self) {
        self.send = true;
        self.sender = Some(Sender {
            ports: Vec::new(),
            waits: Arc::default(),
            stop: Arc::default(),
            finish: Arc::default(),
            thread: None,
        });
    }

    /// Whether the clock goes out to an output now.
    pub fn sending(&self) -> bool {
        self.send && self.sender.is_some()
    }

    fn open_ports(&self) -> &[String] {
        self.sender.as_ref().map_or(&[], |s| s.ports.as_slice())
    }

    /// Closes the outputs. Stopping the sender waits for its thread, which
    /// can wait on the port: it ends on a thread of its own.
    fn close(&mut self, out: &mut Vec<Command>) {
        if let Some(old) = self.sender.take() {
            crate::audio_watch::note("closing the MIDI clock output");
            let _ = std::thread::Builder::new()
                .name("midi-clock-close".into())
                .spawn(move || old.finish());
        }
        out.push(Command::MidiClock(MidiClockCommand::Tap(None)));
    }

    /// Closes the outputs and opens `ports`; gives the errors.
    fn reopen(&mut self, ports: &[String], out: &mut Vec<Command>) -> Vec<String> {
        self.close(out);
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

    /// At once after the settings changed, then every few seconds: opens
    /// the outputs chosen or plugged back in, and lets go of the others.
    pub fn watch(
        &mut self,
        (enabled, all): (bool, bool),
        ports: &[String],
        offsets: Offsets<'_>,
        driven: &[String],
        out: &mut Vec<Command>,
    ) {
        if !wants_outputs(enabled, all, ports) {
            return;
        }
        // Even with none left: the listing then lets go of an open one.
        let ports = &not_driven(ports, driven);
        if let Some(present) = self.scan.poll() {
            let present = not_driven(&present, driven);
            self.take_listing(all, ports, &present, offsets, out);
        } else if !self.scan.busy() && (self.asked || self.checked.elapsed() >= PORT_CHECK) {
            self.checked = Instant::now();
            self.scan.submit(
                "listing the MIDI outputs",
                fades_control::midi::output_ports,
            );
        }
    }

    /// The outputs `present` now: the clock goes to the wanted ones among
    /// them.
    fn take_listing(
        &mut self,
        all: bool,
        ports: &[String],
        present: &[String],
        offsets: Offsets<'_>,
        out: &mut Vec<Command>,
    ) {
        let ports = wanted(all, ports, present);
        let reach = reachable(&ports, present);
        let asked = std::mem::take(&mut self.asked);
        let changed = reach.as_slice() != self.open_ports();
        if !changed && !asked {
            return;
        }
        let mut errors = Vec::new();
        if changed {
            log::info!("MIDI clock outputs now: {reach:?}");
            errors = self.reopen(&reach, out);
            self.apply_offsets(offsets, false, out);
        }
        errors.extend(
            ports
                .iter()
                .filter(|p| !present.contains(p))
                .map(|p| format!("{p} unplugged, waiting for it")),
        );
        if asked {
            for e in &errors {
                crate::toast::error(format!("Cannot open the MIDI clock output: {e}"));
            }
        }
        self.error = (!errors.is_empty()).then(|| errors.join("; "));
        if std::mem::take(&mut self.resend) && self.send {
            out.push(Command::MidiClock(MidiClockCommand::Send(true)));
        }
    }

    /// The clock follows the decks: it starts with the first one playing
    /// and stops `stop_after` after the last one stopped. `starts` is the
    /// engine's count of starts after silence: the engine has switched the
    /// clock on for one, even if the deck stopped again before this look,
    /// so the wait to stop it runs from here.
    pub fn follow_decks(
        &mut self,
        (enabled, any_playing, starts): (bool, bool, u32),
        stop_after: Duration,
        out: &mut Vec<Command>,
    ) {
        use crate::midi_clock_gate::Step;
        if !enabled {
            return;
        }
        let started = starts != std::mem::replace(&mut self.started, starts) && starts != 0;
        if started {
            self.send = false;
            self.set_send(true, out);
        }
        match self
            .gate
            .step(any_playing || started, Instant::now(), stop_after)
        {
            Step::Start => self.set_send(true, out),
            Step::Stop => self.set_send(false, out),
            Step::Keep => {}
        }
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
        assert_eq!(send_due(&mut feed, now, |m| sent.push(m.byte)), Some(later));
        assert_eq!(sent, [0xFA, 0xF8]);
        assert_eq!(send_due(&mut feed, later, |m| sent.push(m.byte)), None);
        assert_eq!(sent, [0xFA, 0xF8, 0xF8]);
    }

    #[test]
    fn an_output_without_its_own_offset_takes_the_old_single_one() {
        let (old, rejected) = crate::prefs::Settings::from_json(r#"{"midi_clock_offset_ms": 7}"#);
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(Offsets::of(&old).of_port("Jank"), 7);
        let own = BTreeMap::from([("Synth".to_owned(), 3)]);
        let offsets = Offsets {
            own: &own,
            default: 7,
        };
        assert_eq!(offsets.of_port("Synth"), 3);
        assert_eq!(offsets.of_port("Jank"), 7);
    }

    #[test]
    fn each_outputs_offset_is_kept_by_its_name_while_it_is_away() {
        let own = [("Jank".to_owned(), 12), ("Synth".to_owned(), -5)];
        let s = crate::prefs::Settings {
            midi_clock_offsets: BTreeMap::from(own),
            ..crate::prefs::Settings::default()
        };
        let (back, rejected) = crate::prefs::Settings::from_json(&s.to_json().unwrap());
        assert!(rejected.is_empty(), "{rejected:?}");
        // Synth unplugged: only Jank is listed, Synth keeps its value.
        let present = ["Jank".to_owned()];
        assert_eq!(wanted(true, &[], &present), ["Jank"]);
        let (back, _) = crate::prefs::Settings::from_json(&back.to_json().unwrap());
        // Plugged back in: both have their own again.
        let present = ["Jank".to_owned(), "Synth".to_owned()];
        let offsets = Offsets::of(&back);
        let listed: Vec<_> = wanted(true, &[], &present)
            .iter()
            .map(|p| (p.clone(), offsets.of_port(p)))
            .collect();
        assert_eq!(listed, [("Jank".to_owned(), 12), ("Synth".to_owned(), -5)]);
    }

    #[test]
    fn a_closing_sender_sends_what_is_queued_but_not_for_ever() {
        let ms = Duration::from_millis;
        assert!(!finished(ms(0), true), "the stop may still be coming");
        assert!(finished(ms(100), true));
        assert!(!finished(ms(500), false), "still queued");
        assert!(finished(ms(3_000), false));
    }

    #[test]
    fn the_engine_leads_by_the_earliest_offset_and_the_others_wait() {
        assert_eq!(lead_and_waits(&[10, 0, -5]), (10, vec![0, 10, 15]));
        assert_eq!(lead_and_waits(&[-3]), (-3, vec![0]));
        assert_eq!(lead_and_waits(&[]), (0, vec![]));
    }

    #[test]
    fn two_outputs_with_different_offsets_send_at_different_times() {
        // Jank 10 ms early, Synth on time: the engine leads by 10 ms and
        // Synth waits 10 ms.
        let (_, waits) = lead_and_waits(&[10, 0]);
        let waits: Vec<AtomicI32> = waits.into_iter().map(AtomicI32::new).collect();
        let mut waiting = Waiting::new(2);
        let now = Instant::now();
        waiting.push(
            ClockMessage {
                at: now,
                byte: 0xF8,
            },
            &waits,
        );
        let mut sent = Vec::new();
        let next = waiting.send_due(now, |output, byte| sent.push((output, byte)));
        assert_eq!(sent, [(0, 0xF8)], "Jank at once");
        assert_eq!(next, Some(now + Duration::from_millis(10)));
        let later = now + Duration::from_millis(10);
        assert_eq!(waiting.send_due(later, |o, b| sent.push((o, b))), None);
        assert_eq!(sent, [(0, 0xF8), (1, 0xF8)], "Synth 10 ms later");
    }

    #[test]
    fn the_sender_stays_awake_just_before_a_tick() {
        let us = Duration::from_micros;
        assert_eq!(sleep_for(None), Some(POLL));
        assert_eq!(sleep_for(Some(AWAKE)), None);
        assert_eq!(sleep_for(Some(Duration::ZERO)), None);
        assert_eq!(sleep_for(Some(AWAKE + us(200))), Some(us(200)));
        assert_eq!(sleep_for(Some(Duration::from_millis(20))), Some(POLL));
    }

    #[test]
    fn a_new_wait_is_slid_onto_and_the_ticks_stay_even() {
        let waits = [AtomicI32::new(0)];
        let mut waiting = Waiting::new(1);
        let (begin, tick) = (Instant::now(), Duration::from_millis(20));
        let mut times = Vec::new();
        for k in 0..30u32 {
            if k == 5 {
                waits[0].store(10, Ordering::Relaxed);
            }
            let at = begin + tick * k;
            waiting.push(ClockMessage { at, byte: 0xF8 }, &waits);
            times.push(waiting.queues[0].messages[k as usize].0);
        }
        for pair in times.windows(2) {
            let gap = pair[1] - pair[0];
            assert!(gap.abs_diff(tick) <= Duration::from_millis(1), "{gap:?}");
        }
        assert_eq!(times[29], begin + tick * 29 + Duration::from_millis(10));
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
        let own = BTreeMap::new();
        let offsets = Offsets {
            own: &own,
            default: 0,
        };
        clock.configure(
            (false, false),
            &["any".to_owned()],
            offsets,
            false,
            &mut out,
        );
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

    /// The names of the commands sent since the last look.
    fn sent(out: &mut Vec<Command>) -> Vec<String> {
        out.drain(..).map(|c| format!("{c:?}")).collect()
    }

    #[test]
    fn changing_the_settings_asks_for_a_listing_and_waits_for_nothing() {
        let mut clock = MidiClock::default();
        let mut out = Vec::new();
        let own = BTreeMap::new();
        let offsets = || Offsets {
            own: &own,
            default: 0,
        };
        let ports = ["no such port".to_owned()];
        clock.configure((true, false), &ports, offsets(), false, &mut out);
        assert!(clock.asked && clock.error.is_none());
        assert_eq!(sent(&mut out), Vec::<String>::new());

        clock.take_listing(false, &ports, &["Other".to_owned()], offsets(), &mut out);
        assert!(!clock.asked && clock.sender.is_none());
        assert_eq!(
            clock.error.as_deref(),
            Some("no such port unplugged, waiting for it")
        );
        assert_eq!(sent(&mut out), Vec::<String>::new(), "nothing to open");

        clock.configure((true, false), &[], offsets(), false, &mut out);
        assert!(!clock.asked && clock.error.is_none(), "no output chosen");
    }

    #[test]
    fn a_fresh_engine_sends_again_once_the_outputs_were_listed() {
        let mut clock = MidiClock::default();
        let mut out = Vec::new();
        let own = BTreeMap::new();
        let offsets = || Offsets {
            own: &own,
            default: 0,
        };
        clock.pretend_sending();
        clock.configure((true, true), &[], offsets(), true, &mut out);
        assert!(
            clock.sender.is_none(),
            "the old engine's outputs are closed"
        );
        let send = "MidiClock(Send(true))".to_owned();
        assert!(!sent(&mut out).contains(&send), "not before they are open");
        clock.take_listing(true, &[], &[], offsets(), &mut out);
        assert_eq!(sent(&mut out), [send]);
        clock.take_listing(true, &[], &[], offsets(), &mut out);
        assert!(out.is_empty(), "once");
    }
}
