//! An FM-1's MIDI port while a deck plays it: a thread sends the master
//! clock (`fm1_ticks`) and the set-up's messages (`fm1_setup`) through one
//! connection, so neither waits for the other; the box's answers come back
//! to the deck's session.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fades_dn2::follow::{Report, Segment, SyncSink};
use fades_engine::box_input::Arrivals;
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

use super::fm1_files::{End, Transfer};
use super::fm1_matrix::Matrix;
use super::fm1_setup::Setup;
use super::fm1_ticks::Ticker;
use crate::midi_clock::sleep_for;

const CLIENT: &str = "Fades FM-1";
/// From a tick sent to the sound of its step in what the box sends back.
/// Measured on a real one, with four channels and with eight: 2.6 to 3.2 ms
/// over five starts each.
const ROUND_TRIP: Duration = Duration::from_millis(3);
/// Without a word from its deck for this long the box stops.
const UNTOLD: Duration = Duration::from_millis(500);
const SEGMENTS: usize = 256;
/// What the box needs to take in one message before the next.
const MESSAGE_GAP: Duration = Duration::from_millis(60);

/// What the thread and the deck tell each other.
#[derive(Debug, Default)]
struct Shared {
    running: AtomicBool,
    late_starts: AtomicU32,
    /// A late start joins in its place instead of waiting for a bar.
    tight: AtomicBool,
    /// The box stands while its project is replaced; it starts again at the
    /// next bar line.
    stands: AtomicBool,
}

/// The deck's follower: its segments go to the thread. The deck is its one
/// writer.
pub struct Follower {
    segments: RefCell<rtrb::Producer<Segment>>,
    shared: Arc<Shared>,
}

impl SyncSink for Follower {
    fn push(&self, s: &Segment) {
        // A full ring drops the segment: every block brings a newer one.
        if let Ok(mut segments) = self.segments.try_borrow_mut() {
            let _ = segments.push(*s);
        }
    }

    fn report(&self) -> Report {
        self.shared.report()
    }

    fn set_reach(&self, frames: u32) {
        self.shared.tight.store(frames > 0, Relaxed);
    }
}

impl Shared {
    fn report(&self) -> Report {
        Report {
            allowed: true,
            round_trip: 0,
            measured: false,
            playing: self.running.load(Relaxed),
            late_starts: self.late_starts.load(Relaxed),
        }
    }
}

/// The session's reader of what the thread reports, for the log.
pub struct Reports(Arc<Shared>);

impl SyncSink for Reports {
    fn push(&self, _: &Segment) {}

    fn report(&self) -> Report {
        self.0.report()
    }
}

/// The open port. Dropping it stops the box, gives it its own settings back
/// and closes the port.
pub struct Fm1Line {
    _input: MidiInputConnection<()>,
    messages: Sender<Vec<u8>>,
    answers: Receiver<Vec<u8>>,
    setup: Setup,
    /// A snapshot or a recall under way.
    transfer: Option<Transfer>,
    told_ready: bool,
    follower: Option<Follower>,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn open_out(label: &str) -> Result<MidiOutputConnection, String> {
    let out = MidiOutput::new(CLIENT).map_err(|e| e.to_string())?;
    let port = out
        .ports()
        .into_iter()
        .find(|p| out.port_name(p).is_ok_and(|n| n.contains(label)))
        .ok_or_else(|| format!("no MIDI output of {label}"))?;
    out.connect(&port, "fm1-out").map_err(|e| e.to_string())
}

fn open_in(label: &str, answers: Sender<Vec<u8>>) -> Result<MidiInputConnection<()>, String> {
    let mut input = MidiInput::new(CLIENT).map_err(|e| e.to_string())?;
    input.ignore(Ignore::TimeAndActiveSense);
    let port = input
        .ports()
        .into_iter()
        .find(|p| input.port_name(p).is_ok_and(|n| n.contains(label)))
        .ok_or_else(|| format!("no MIDI input of {label}"))?;
    let heard = move |_: u64, message: &[u8], (): &mut ()| {
        if message.first() == Some(&0xF0) && answers.send(message.to_vec()).is_err() {
            log::debug!("FM-1 answer after its deck ended");
        }
    };
    input
        .connect(&port, "fm1-in", heard, ())
        .map_err(|e| e.to_string())
}

impl Fm1Line {
    /// Opens the port of the box named `label`, whose sound arrives as
    /// `arrivals` says.
    pub fn open(label: &str, arrivals: Arc<Arrivals>, routes: Matrix) -> Result<Self, String> {
        let mut out = open_out(label)?;
        let (answer, answers) = channel();
        let input = open_in(label, answer)?;
        let (messages, to_send) = channel();
        let (segments, told) = rtrb::RingBuffer::new(SEGMENTS);
        let shared = Arc::new(Shared::default());
        let stop = Arc::new(AtomicBool::new(false));
        let mut work = Work {
            told,
            to_send,
            arrivals,
            shared: Arc::clone(&shared),
            ticker: Ticker::default(),
            last_told: None,
        };
        let stopping = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("fm1-clock".into())
            .spawn(move || {
                if let Err(e) = fades_engine::promote_clock_thread() {
                    log::warn!("FM-1 clock without real-time priority: {e}");
                }
                let mut send = |m: &[u8]| {
                    if let Err(e) = out.send(m) {
                        log::warn!("FM-1 port: {e}");
                    }
                };
                while !stopping.load(Relaxed) {
                    match sleep_for(work.step(Instant::now(), &mut send)) {
                        Some(time) => std::thread::sleep(time),
                        None => std::hint::spin_loop(),
                    }
                }
                work.finish(&mut send);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            _input: input,
            messages,
            answers,
            setup: Setup::new(routes),
            transfer: None,
            told_ready: false,
            follower: Some(Follower {
                segments: RefCell::new(segments),
                shared: Arc::clone(&shared),
            }),
            shared,
            stop,
            thread: Some(thread),
        })
    }

    /// The deck's follower, once.
    pub fn take_follower(&mut self) -> Option<Follower> {
        self.follower.take()
    }

    pub fn reports(&self) -> Reports {
        Reports(Arc::clone(&self.shared))
    }

    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    pub fn set_routes(&mut self, routes: Matrix) {
        self.setup.set_routes(routes);
    }

    /// Starts a snapshot or a recall; the box stands during a recall.
    pub fn start(&mut self, transfer: Transfer) {
        self.shared.stands.store(transfer.is_recall(), Relaxed);
        self.transfer = Some(transfer);
    }

    pub fn transfer(&self) -> Option<&Transfer> {
        self.transfer.as_ref()
    }

    /// The project a recall is about to replace, once: the recall goes on
    /// at the next `step` after it, unless it is cancelled.
    pub fn take_open(&mut self) -> Option<Vec<u8>> {
        let transfer = self.transfer.as_mut()?;
        let open = transfer.take_open()?;
        transfer.kept();
        Some(open)
    }

    /// Ends a recall before anything was written.
    pub fn cancel(&mut self) {
        self.transfer = None;
        self.shared.stands.store(false, Relaxed);
    }

    /// How the snapshot or the recall ended, once.
    pub fn take_end(&mut self) -> Option<End> {
        let end = self.transfer.as_mut()?.take_end()?;
        self.transfer = None;
        self.shared.stands.store(false, Relaxed);
        Some(end)
    }

    /// The questions and answers of the set-up and of a snapshot, one at a
    /// time; call it often.
    pub fn step(&mut self) {
        let now = Instant::now();
        for message in self.answers.try_iter() {
            self.setup.on_message(&message, now);
            if let Some(transfer) = &mut self.transfer {
                transfer.on_message(&message, now);
            }
        }
        if let Some(message) = next_message(&mut self.setup, self.transfer.as_mut(), now) {
            self.send(message);
        }
        if self.setup.is_ready() && !std::mem::replace(&mut self.told_ready, true) {
            log::info!(
                "FM-1: set up, clock from USB {}, routes from the deck {}",
                self.setup.follows_usb(),
                self.setup.holds_routes()
            );
        }
    }

    fn send(&self, message: Vec<u8>) {
        if self.messages.send(message).is_err() {
            log::warn!("FM-1: its clock thread ended");
        }
    }
}

impl Drop for Fm1Line {
    fn drop(&mut self) {
        for message in self.setup.farewell() {
            self.send(message);
        }
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::warn!("FM-1 clock ended in a panic");
        }
    }
}

/// The next message of the two that share the port, which has one question
/// out at a time. The set-up goes first: its lease runs out.
fn next_message(
    setup: &mut Setup,
    transfer: Option<&mut Transfer>,
    now: Instant,
) -> Option<Vec<u8>> {
    let Some(transfer) = transfer else {
        return setup.tick(now);
    };
    let first = if transfer.is_waiting() {
        None
    } else {
        setup.tick(now)
    };
    if first.is_some() || setup.is_waiting() {
        return first;
    }
    transfer.tick(now)
}

/// The thread's work.
struct Work {
    told: rtrb::Consumer<Segment>,
    to_send: Receiver<Vec<u8>>,
    arrivals: Arc<Arrivals>,
    shared: Arc<Shared>,
    ticker: Ticker,
    last_told: Option<Instant>,
}

impl Work {
    /// Sends what is due at `now`; how long until the next is.
    fn step(&mut self, now: Instant, send: &mut impl FnMut(&[u8])) -> Option<Duration> {
        let stands = self.shared.stands.load(Relaxed);
        while let Ok(segment) = self.told.pop() {
            self.last_told = Some(now);
            if !stands {
                self.ticker.told(segment, send);
            }
        }
        if stands {
            self.ticker.stop(send);
        }
        if self.last_told.is_some_and(|t| now - t > UNTOLD) {
            self.last_told = None;
            self.ticker.stop(send);
        }
        let tight = self.shared.tight.load(Relaxed);
        let frame = self.arrivals.frame_at(now + ROUND_TRIP);
        let due = frame.and_then(|frame| {
            let next = self.ticker.poll(frame, tight, send)?;
            Some(Duration::from_secs_f64(
                ((next - frame) / self.arrivals.rate()).max(0.0),
            ))
        });
        self.shared.running.store(self.ticker.is_running(), Relaxed);
        self.shared
            .late_starts
            .store(self.ticker.late_starts(), Relaxed);
        for message in self.to_send.try_iter() {
            send(&message);
        }
        due
    }

    fn finish(&mut self, send: &mut impl FnMut(&[u8])) {
        self.ticker.stop(send);
        for message in self.to_send.try_iter() {
            // The box holds one message at a time, and one may be on its way.
            std::thread::sleep(MESSAGE_GAP);
            send(&message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The deck's segments become ticks on the clock of the box's sound; a
    /// deck that falls silent stops the box; what is asked still goes out.
    #[test]
    fn the_deck_s_words_drive_the_box_and_its_silence_stops_it() {
        let start = Instant::now();
        let arrivals = Arc::new(Arrivals::new(44_100.0));
        arrivals.note(0, start, 1);
        let (mut deck, told) = rtrb::RingBuffer::new(SEGMENTS);
        let (messages, to_send) = channel();
        let shared = Arc::new(Shared::default());
        let mut work = Work {
            told,
            to_send,
            arrivals,
            shared: Arc::clone(&shared),
            ticker: Ticker::default(),
            last_told: None,
        };
        let mut sent = Vec::new();
        // 120 BPM: the bar line is 100 ms in
        for ms in 0..1_200u64 {
            if ms < 400 && ms % 10 == 0 {
                let segment = Segment {
                    frame: ms as f64 * 44.1,
                    beats: 3.8 + ms as f64 / 500.0,
                    beats_per_frame: 1.0 / 22_050.0,
                    tempo120: 14_400,
                    run: 1,
                    start_beat: 4.0,
                    bar_beats: 4.0,
                };
                deck.push(segment).unwrap();
            }
            if ms == 300 {
                messages.send(vec![0xF0, 1, 0xF7]).unwrap();
                assert!(shared.report().playing);
            }
            let now = start + Duration::from_millis(ms);
            work.step(now, &mut |m| sent.push((ms, m.to_vec())));
        }
        let at = |status: u8| sent.iter().find(|(_, m)| m[0] == status).map(|(ms, _)| *ms);
        // one tick before the line, and early by the way there and back
        let armed = 80 - ROUND_TRIP.as_millis() as u64;
        assert!(at(0xFA).unwrap().abs_diff(armed) <= 2, "{:?}", at(0xFA));
        assert_eq!(at(0xF0), Some(300));
        assert!((889..=893).contains(&at(0xFC).unwrap()), "{:?}", at(0xFC));
        assert!(!shared.report().playing);
    }

    /// While the box's project is replaced it stands, whatever its deck
    /// tells; then it comes in again from the top of a bar.
    #[test]
    fn a_recall_stops_the_box_and_it_starts_again_on_a_bar_line() {
        let start = Instant::now();
        let arrivals = Arc::new(Arrivals::new(44_100.0));
        arrivals.note(0, start, 1);
        let (mut deck, told) = rtrb::RingBuffer::new(SEGMENTS);
        let (_messages, to_send) = channel();
        let shared = Arc::new(Shared::default());
        let mut work = Work {
            told,
            to_send,
            arrivals,
            shared: Arc::clone(&shared),
            ticker: Ticker::default(),
            last_told: None,
        };
        let mut sent = Vec::new();
        // 120 BPM: a bar line at 100 ms and every 2 s
        for ms in 0..5_000u64 {
            shared.stands.store((1_000..2_500).contains(&ms), Relaxed);
            if ms % 10 == 0 {
                let segment = Segment {
                    frame: ms as f64 * 44.1,
                    beats: 3.8 + ms as f64 / 500.0,
                    beats_per_frame: 1.0 / 22_050.0,
                    tempo120: 14_400,
                    run: 1,
                    start_beat: 4.0,
                    bar_beats: 4.0,
                };
                deck.push(segment).unwrap();
            }
            let now = start + Duration::from_millis(ms);
            work.step(now, &mut |m| sent.push((ms, m[0])));
        }
        let at = |status: u8| -> Vec<u64> {
            let of = sent.iter().filter(|(_, m)| *m == status);
            of.map(|(ms, _)| *ms).collect()
        };
        assert_eq!(at(0xFC), [1_000]);
        assert!(!at(0xF8).iter().any(|ms| (1_000..2_500).contains(ms)));
        let again = at(0xFA).last().copied().unwrap();
        assert!(
            (4_070..4_080).contains(&again),
            "a tick before 4.1 s: {again}"
        );
        assert!(shared.report().playing);
    }

    /// The box gets one question at a time, and the set-up's lease is
    /// renewed while a snapshot runs.
    #[test]
    fn the_set_up_and_a_snapshot_never_ask_at_once() {
        let mut setup = Setup::new(Matrix::default());
        let mut transfer = Transfer::snapshot();
        let now = Instant::now();
        assert!(next_message(&mut setup, Some(&mut transfer), now).is_some());
        assert!(setup.is_waiting() && !transfer.is_waiting(), "set up first");
        assert_eq!(next_message(&mut setup, Some(&mut transfer), now), None);
        // an INFO that cannot be read ends the set-up
        setup.on_message(&[0xF0, 0x7D, 0x46, 0x4C, 1, 0xF7], now);
        assert!(next_message(&mut setup, Some(&mut transfer), now).is_some());
        assert!(transfer.is_waiting() && !setup.is_waiting());
        assert_eq!(next_message(&mut setup, Some(&mut transfer), now), None);
    }

    /// A real FM-1, named by `FADES_FM1` ("FM1-XXXX"), its clock input on
    /// USB and a project with sound open: started five times on a bar line,
    /// how long after the line each stem's first sound arrives (what
    /// `ROUND_TRIP` is off by); in the last run all goes to the first stem.
    #[test]
    #[ignore = "needs an FM-1 on USB with a project that sounds: FADES_FM1=FM1-XXXX"]
    fn a_real_fm1_is_set_up_and_starts_on_the_bar_line() {
        use super::super::fm1_matrix::SOURCES;
        use fades_dn2::audio::{GROUP_TRACKS, TRACK_LEFT};
        use fades_dn2::ring::{CHANNELS, FrameSource};
        use fades_engine::box_input::BoxInput;
        const BLOCK: usize = 4096;
        let label = std::env::var("FADES_FM1").expect("FADES_FM1 names the box");
        let mut input = BoxInput::open("", &label).expect("its input opens");
        let mut frames = input.take_frames().expect("once");
        let arrivals = input.arrivals();
        let mut line =
            Fm1Line::open(&label, Arc::clone(&arrivals), Matrix::default()).expect("its port");
        let follower = line.take_follower().expect("once");
        let begun = Instant::now();
        while !line.setup().is_ready() || begun.elapsed() < Duration::from_secs(1) {
            assert!(begun.elapsed() < Duration::from_secs(10), "not set up");
            line.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        input.set_gain(line.setup().gain());
        println!(
            "{} channels, gain {}",
            input.channels(),
            line.setup().gain()
        );
        let (since, arrived) = (Instant::now(), input.arrived());
        let rate = f64::from(input.rate());
        let per_frame = 2.0 / rate;
        let mut out = vec![0.0; BLOCK * CHANNELS];
        for run in 1..=5u64 {
            if run == 5 {
                let one = (0..SOURCES).fold(Matrix::default(), |m, s| m.with(s, Some(0)));
                line.set_routes(one);
            }
            frames.skip(u64::MAX);
            let base = frames.position() as f64;
            let first = arrivals.frame_at(Instant::now()).expect("arrives");
            // the bar line: one beat (500 ms) on
            let top = first + 0.5 * rate;
            let mut heard: [Vec<f32>; 4] = Default::default();
            // Each stem's loudest left, right and difference of the two.
            let mut sides = [[0.0f32; 3]; 4];
            for step in 0..350 {
                let frame = arrivals.frame_at(Instant::now()).expect("arrives");
                follower.push(&Segment {
                    frame,
                    beats: 3.0 + (frame - first) * per_frame,
                    beats_per_frame: per_frame,
                    tempo120: 14_400,
                    run: if step < 250 { run } else { 0 },
                    start_beat: 4.0,
                    bar_beats: 4.0,
                });
                line.step();
                let n = frames.read_all(&mut out, BLOCK);
                for f in out[..n * CHANNELS].as_chunks::<CHANNELS>().0 {
                    for (g, (stem, sides)) in heard.iter_mut().zip(&mut sides).enumerate() {
                        let left = TRACK_LEFT + 2 * GROUP_TRACKS * g;
                        let (l, r) = (f[left], f[left + 1]);
                        stem.push(l.abs().max(r.abs()));
                        for (loudest, x) in sides.iter_mut().zip([l, r, l - r]) {
                            *loudest = loudest.max(x.abs());
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            for (g, stem) in heard.iter().enumerate() {
                let line_at = (top - base) as usize;
                let peak = |part: &[f32]| part.iter().fold(0.0f32, |a, x| a.max(*x));
                let onset = stem[line_at - (0.1 * rate) as usize..]
                    .iter()
                    .position(|x| *x > 0.003)
                    .map(|n| (n as f64 / rate - 0.1) * 1000.0);
                println!(
                    "run {run} stem {}: left, right, difference {:.3?}, before {:.4}, after {:.4}, first sound {onset:.1?} ms",
                    g + 1,
                    sides[g],
                    peak(&stem[..line_at]),
                    peak(&stem[line_at..]),
                );
            }
        }
        let rate = (input.arrived() - arrived) as f64 / since.elapsed().as_secs_f64();
        println!("its own rate: {rate:.0} Hz");
        println!("late starts {}", line.reports().report().late_starts);
    }

    /// The first sound after `from` (s), against the next of the bar lines at
    /// 0.5 s and every 2 s (ms).
    fn onset(heard: &[f32], at: &impl Fn(usize) -> f64, from: f64) -> Option<f64> {
        let line = 0.5 + 2.0 * ((from - 0.5) / 2.0).ceil();
        let mut later = heard.iter().enumerate().filter(|(n, _)| at(*n) > from);
        let first = later.find(|(_, x)| **x > 0.02);
        first.map(|(n, _)| (at(n) - line) * 1000.0)
    }

    /// A real FM-1 (`FADES_FM1`) that plays: its open project read, then
    /// written back as a recall, which must stop it and start it again on a
    /// bar line. The project read is kept in `FADES_FM1_KEEP`.
    #[test]
    #[ignore = "replaces the open project of an FM-1 by itself: FADES_FM1=FM1-XXXX"]
    fn a_real_fm1_gives_its_project_and_takes_it_back_while_it_plays() {
        use fades_dn2::audio::{GROUP_TRACKS, TRACK_LEFT};
        use fades_dn2::ring::{CHANNELS, FrameSource};
        use fades_engine::box_input::BoxInput;
        const BLOCK: usize = 4096;
        let label = std::env::var("FADES_FM1").expect("FADES_FM1 names the box");
        let keep = std::env::var("FADES_FM1_KEEP").expect("a file for its project");
        let mut input = BoxInput::open("", &label).expect("its input opens");
        let mut frames = input.take_frames().expect("once");
        let arrivals = input.arrivals();
        let mut line =
            Fm1Line::open(&label, Arc::clone(&arrivals), Matrix::default()).expect("its port");
        let follower = line.take_follower().expect("once");
        let begun = Instant::now();
        while !line.setup().is_ready() || begun.elapsed() < Duration::from_secs(1) {
            assert!(begun.elapsed() < Duration::from_secs(10), "not set up");
            line.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(line.setup().has_snapshots(), "its firmware has none");
        let rate = f64::from(input.rate());
        let first = arrivals.frame_at(Instant::now()).expect("arrives");
        frames.skip(u64::MAX);
        let base = frames.position() as f64;
        let mut out = vec![0.0; BLOCK * CHANNELS];
        let mut heard: Vec<f32> = Vec::new();
        let clock = Instant::now();
        let seconds = || clock.elapsed().as_secs_f64();
        let mut asked = 0.0;
        let mut project = Vec::new();
        let mut recalled = None;
        while seconds() < 14.0 {
            let frame = arrivals.frame_at(Instant::now()).expect("arrives");
            // 120 BPM, a bar line at 0.5 s and every 2 s
            follower.push(&Segment {
                frame,
                beats: 3.0 + (frame - first) * 2.0 / rate,
                beats_per_frame: 2.0 / rate,
                tempo120: 14_400,
                run: u64::from(seconds() < 13.0),
                start_beat: 4.0,
                bar_beats: 4.0,
            });
            if line.transfer().is_none() {
                if project.is_empty() && seconds() > 3.0 {
                    asked = seconds();
                    line.start(Transfer::snapshot());
                } else if !project.is_empty() && recalled.is_none() && seconds() > 7.0 {
                    asked = seconds();
                    recalled = Some(0.0);
                    line.start(Transfer::recall(project.clone()));
                }
            }
            line.step();
            if let Some(open) = line.take_open() {
                println!("same project before the recall: {}", open == project);
            }
            match line.take_end() {
                Some(End::Read(read)) => {
                    println!(
                        "snapshot: {} bytes in {:.3} s",
                        read.len(),
                        seconds() - asked
                    );
                    std::fs::write(&keep, &read).expect("it is kept");
                    project = read;
                }
                Some(end) => {
                    println!("recall: {end:?} from {asked:.3} to {:.3} s", seconds());
                    recalled = Some(seconds());
                }
                None => {}
            }
            let n = frames.read_all(&mut out, BLOCK);
            for f in out[..n * CHANNELS].as_chunks::<CHANNELS>().0 {
                let stems = (0..4).map(|g| f[TRACK_LEFT + 2 * GROUP_TRACKS * g].abs());
                heard.push(stems.fold(0.0, f32::max));
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        let at = |n: usize| (n as f64 + base - first) / rate;
        let done = recalled.expect("a recall ran");
        println!("first start: {:?} ms", onset(&heard, &at, 0.2));
        println!("after the recall: {:?} ms", onset(&heard, &at, done + 0.05));
    }
}
