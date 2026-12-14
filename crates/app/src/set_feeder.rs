//! The thread that feeds a set's playback lane: it keeps the lane a couple
//! of seconds ahead of what plays, makes each move into its command (the
//! effects and keylock engines built here, never on the audio thread), and
//! decodes the set's tracks ahead of their loads. A track is held only
//! until its last load went into the lane.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use fades_engine::journal::replay;
use fades_engine::{Command, DeckCommand, LaneEntry, LaneWriter, Track};

use crate::set_play::{Step, Timed, tracks_needed};

/// How far ahead of what plays the lane is kept, in seconds.
const LANE_AHEAD_S: u64 = 2;
/// How far ahead the tracks are decoded, in seconds.
const PREPARE_AHEAD_S: u64 = 30;
const PASS: Duration = Duration::from_millis(10);

/// What the feeder found on its way.
#[derive(Debug, Default, Clone)]
pub struct Fed {
    /// The set's tracks it could not play (not in the library or not
    /// readable), by their number in the set.
    pub missing: Vec<usize>,
}

#[derive(Debug, Default)]
struct Shared {
    stop: AtomicBool,
    /// Every step up to this frame is in the lane (`u64::MAX`: all).
    through: AtomicU64,
    /// The first seconds are in the lane: the lane may go in.
    primed: AtomicBool,
}

#[derive(Debug)]
pub struct Feeder {
    shared: Arc<Shared>,
    handle: Option<JoinHandle<Fed>>,
}

impl Feeder {
    /// Starts feeding `steps` into `writer`; `paths` holds each of the
    /// set's tracks' file, `None` for one not found.
    pub fn start(
        steps: Vec<Timed>,
        paths: Vec<Option<PathBuf>>,
        rate: u32,
        writer: LaneWriter,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let work = Work {
            steps,
            paths,
            rate,
            writer,
            shared: Arc::clone(&shared),
            next: 0,
            tracks: HashMap::new(),
            fed: Fed::default(),
        };
        let handle = std::thread::Builder::new()
            .name("set playback".into())
            .spawn(move || work.run())?;
        Ok(Self {
            shared,
            handle: Some(handle),
        })
    }

    pub fn primed(&self) -> bool {
        self.shared.primed.load(Ordering::Acquire)
    }

    /// Whether every step up to `frame` is in the lane (tests).
    #[cfg(test)]
    pub fn ready_through(&self, frame: u64) -> bool {
        self.shared.through.load(Ordering::Acquire) >= frame
    }

    /// Stops the thread and returns what it found.
    pub fn finish(mut self) -> Fed {
        self.shared.stop.store(true, Ordering::Release);
        self.handle
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
    }
}

impl Drop for Feeder {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
    }
}

fn timed_step(steps: &[Timed], at: usize) -> Option<&Step> {
    steps.get(at).map(|t| &t.step)
}

struct Work {
    steps: Vec<Timed>,
    paths: Vec<Option<PathBuf>>,
    rate: u32,
    writer: LaneWriter,
    shared: Arc<Shared>,
    next: usize,
    tracks: HashMap<usize, Option<Arc<Track>>>,
    fed: Fed,
}

impl Work {
    fn run(mut self) -> Fed {
        let rate = u64::from(self.rate);
        while !self.shared.stop.load(Ordering::Acquire) {
            let played = self.writer.played();
            self.feed(played + LANE_AHEAD_S * rate);
            self.shared.primed.store(true, Ordering::Release);
            if self.next == self.steps.len() {
                break;
            }
            self.prepare(played + PREPARE_AHEAD_S * rate);
            std::thread::sleep(PASS);
        }
        self.fed
    }

    /// Puts every step due by `until` into the lane, as far as it has room.
    fn feed(&mut self, until: u64) {
        while let Some(timed) = self.steps.get(self.next) {
            if timed.frame > until {
                break;
            }
            let frame = timed.frame;
            if let Some(command) = self.command(self.next) {
                let entry = LaneEntry {
                    frame,
                    command,
                    hold: true,
                };
                if self.writer.push(entry).is_err() {
                    // Full: the step waits, made again on the next pass
                    // (its built parts dropped here, off the audio thread).
                    break;
                }
            }
            let loaded = matches!(timed_step(&self.steps, self.next), Some(Step::Load { .. }));
            self.next += 1;
            if loaded {
                self.forget_used();
            }
        }
        let through = self
            .steps
            .get(self.next)
            .map_or(u64::MAX, |t| t.frame.saturating_sub(1));
        self.shared.through.store(through, Ordering::Release);
    }

    fn command(&mut self, at: usize) -> Option<Command> {
        match self.steps[at].step {
            Step::Event(ref event) => replay::command(event, self.rate),
            Step::Unload(deck) => Some(Command::Deck(deck, DeckCommand::Unload)),
            Step::Load { deck, index } => Some(Command::Deck(
                deck,
                match self.track(index) {
                    Some(track) => DeckCommand::Load(track),
                    None => DeckCommand::Unload,
                },
            )),
        }
    }

    /// The set's track `index`, decoded now if it was not ahead.
    fn track(&mut self, index: usize) -> Option<Arc<Track>> {
        if !self.tracks.contains_key(&index) {
            let decoded = self.decode(index);
            self.tracks.insert(index, decoded);
        }
        self.tracks.get(&index).cloned().flatten()
    }

    fn decode(&mut self, index: usize) -> Option<Arc<Track>> {
        let decoded = self
            .paths
            .get(index)
            .cloned()
            .flatten()
            .ok_or_else(|| "not in the library".to_owned())
            .and_then(|path| {
                fades_decode::decode_file(&path)
                    .map(Arc::new)
                    .map_err(|e| format!("{}: {e}", path.display()))
            });
        match decoded {
            Ok(track) => Some(track),
            Err(why) => {
                log::warn!("set playback: track {index} cannot play: {why}");
                if !self.fed.missing.contains(&index) {
                    self.fed.missing.push(index);
                }
                None
            }
        }
    }

    /// Decodes the tracks needed by `until` ahead of their loads.
    fn prepare(&mut self, until: u64) {
        let ahead: Vec<usize> = tracks_needed(&self.steps[self.next..], until).collect();
        for index in ahead {
            if self.shared.stop.load(Ordering::Acquire) {
                return;
            }
            self.track(index);
        }
    }

    /// Lets go of the tracks no later step loads: the decks hold them now.
    fn forget_used(&mut self) {
        let rest = &self.steps[self.next..];
        self.tracks.retain(|index, _| {
            rest.iter()
                .any(|t| matches!(t.step, Step::Load { index: i, .. } if i == *index))
        });
    }
}
