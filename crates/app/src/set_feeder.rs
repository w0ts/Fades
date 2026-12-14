//! The thread that feeds a set's playback lane: it keeps the lane a couple
//! of seconds ahead of what plays, makes each move into its command (the
//! effects and keylock engines built here, never on the audio thread), and
//! decodes the set's tracks (or their stems) ahead of their loads. A track
//! is held only until its last load went into the lane.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use fades_engine::journal::{SetEvent, StemEvent, replay};
use fades_engine::{Command, DECKS, DeckCommand, LaneEntry, LaneWriter, StemCommand, Stems, Track};

use crate::set_play::{Need, Step, Timed, tracks_needed};

/// How far ahead of what plays the lane is kept, in seconds.
const LANE_AHEAD_S: u64 = 2;
/// How far ahead the tracks are decoded, in seconds.
const PREPARE_AHEAD_S: u64 = 30;
const PASS: Duration = Duration::from_millis(10);

/// Where a set's track is on this machine, found by its identity.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    /// The track's file; `None`: not in the library.
    pub track: Option<PathBuf>,
    /// Its stems' file; `None`: it has none here.
    pub stems: Option<PathBuf>,
}

/// What the feeder found on its way.
#[derive(Debug, Default, Clone)]
pub struct Fed {
    /// The set's tracks it could not play (not in the library or not
    /// readable), by their number in the set.
    pub missing: Vec<usize>,
    /// The set's tracks it played whole for want of readable stems.
    pub stems_missing: Vec<usize>,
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
    /// Starts feeding `steps` into `writer`; `sources` holds where each of
    /// the set's tracks is.
    pub fn start(
        steps: Vec<Timed>,
        sources: Vec<Sources>,
        rate: u32,
        writer: LaneWriter,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let work = Work {
            steps,
            sources,
            rate,
            writer,
            shared: Arc::clone(&shared),
            next: 0,
            prepared: HashMap::new(),
            on_decks: std::array::from_fn(|_| None),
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

/// A set's track decoded: whole, or its stems.
#[derive(Debug, Clone)]
enum Audio {
    Track(Arc<Track>),
    Stems(Arc<Stems>),
}

/// What a deck plays in the lane: the set's track `index`, and the very
/// track when it plays whole (stems grow under that one only).
#[derive(Debug, Clone)]
struct OnDeck {
    index: usize,
    mix: Option<Arc<Track>>,
}

struct Work {
    steps: Vec<Timed>,
    sources: Vec<Sources>,
    rate: u32,
    writer: LaneWriter,
    shared: Arc<Shared>,
    next: usize,
    prepared: HashMap<Need, Option<Audio>>,
    on_decks: [Option<OnDeck>; DECKS],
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
            let before = self.on_decks.clone();
            if let Some(command) = self.command(self.next) {
                let entry = LaneEntry {
                    frame,
                    command,
                    hold: true,
                };
                if self.writer.push(entry).is_err() {
                    // Full: the step waits, made again on the next pass
                    // (its built parts dropped here, off the audio thread).
                    self.on_decks = before;
                    break;
                }
            }
            let prepares = self.steps[self.next].step.needs().is_some();
            self.next += 1;
            if prepares {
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
            Step::Event(ref event) => self.event(&event.clone()),
            Step::Unload(deck) => {
                self.set_on_deck(deck, None);
                Some(Command::Deck(deck, DeckCommand::Unload))
            }
            Step::Load { deck, index, stems } => {
                Some(Command::Deck(deck, self.load(deck, index, stems)))
            }
            Step::Grow { deck, index } => self.grow(deck, index),
            Step::Ungrow(deck) => Some(Command::Deck(deck, DeckCommand::Ungrow)),
        }
    }

    fn set_on_deck(&mut self, deck: usize, on: Option<OnDeck>) {
        if let Some(slot) = self.on_decks.get_mut(deck) {
            *slot = on;
        }
    }

    /// The load of the set's track `index` on `deck`: its stems when it
    /// was loaded as stems and they are here, the whole track otherwise.
    fn load(&mut self, deck: usize, index: usize, stems: bool) -> DeckCommand {
        if stems {
            if let Some(Audio::Stems(s)) = self.audio(Need { index, stems }) {
                self.set_on_deck(deck, Some(OnDeck { index, mix: None }));
                return DeckCommand::LoadStems(s);
            }
            if !self.fed.stems_missing.contains(&index) {
                log::warn!("set playback: track {index} plays whole: its stems are not here");
                self.fed.stems_missing.push(index);
            }
        }
        let whole = Need {
            index,
            stems: false,
        };
        if let Some(Audio::Track(track)) = self.audio(whole) {
            let mix = Some(Arc::clone(&track));
            self.set_on_deck(deck, Some(OnDeck { index, mix }));
            DeckCommand::Load(track)
        } else {
            self.set_on_deck(deck, None);
            DeckCommand::Unload
        }
    }

    /// The stems separated while the set was recorded, whole under the
    /// track `deck` plays; nothing when that track or its stems are not
    /// here (the deck plays on whole).
    fn grow(&mut self, deck: usize, index: usize) -> Option<Command> {
        let mix = self
            .on_decks
            .get(deck)?
            .as_ref()
            .filter(|on| on.index == index)?
            .mix
            .clone()?;
        let grown = match self.audio(Need { index, stems: true }) {
            Some(Audio::Stems(stems)) => crate::set_stems::grown(&mix, &stems),
            _ => None,
        };
        if grown.is_none() && !self.fed.stems_missing.contains(&index) {
            log::warn!("set playback: track {index} plays whole: its stems are not here");
            self.fed.stems_missing.push(index);
        }
        Some(Command::Deck(deck, DeckCommand::Grow(grown?)))
    }

    /// A recorded move as its command. The stems' mastering is made again
    /// from the stems' file the deck plays.
    fn event(&mut self, event: &SetEvent) -> Option<Command> {
        match *event {
            SetEvent::Stem(deck, StemEvent::Mastering(on)) => {
                let file = on
                    .then(|| self.on_decks.get(deck)?.as_ref())
                    .flatten()
                    .filter(|d| d.mix.is_none())
                    .and_then(|d| self.sources.get(d.index)?.stems.clone());
                let master = file.and_then(|f| {
                    crate::stems::head(&f, self.rate)
                        .map_err(|e| log::warn!("set playback: {}: {e}", f.display()))
                        .ok()
                });
                Some(Command::Stem(
                    deck,
                    StemCommand::Mastering(master.map(|h| h.master)),
                ))
            }
            _ => replay::command(event, self.rate),
        }
    }

    /// What `need` asks for, decoded now if it was not ahead.
    fn audio(&mut self, need: Need) -> Option<Audio> {
        if !self.prepared.contains_key(&need) {
            let decoded = self.decode(need);
            self.prepared.insert(need, decoded);
        }
        self.prepared.get(&need).cloned().flatten()
    }

    fn decode(&mut self, need: Need) -> Option<Audio> {
        let sources = self.sources.get(need.index).cloned().unwrap_or_default();
        let path = if need.stems {
            sources.stems
        } else {
            sources.track
        };
        let decoded = path.ok_or_else(|| "not here".to_owned()).and_then(|path| {
            let decoded = if need.stems {
                crate::stems::decode(&path, &fades_decode::Silent).map(Audio::Stems)
            } else {
                fades_decode::decode_file(&path)
                    .map(|t| Audio::Track(Arc::new(t)))
                    .map_err(|e| e.to_string())
            };
            decoded.map_err(|e| format!("{}: {e}", path.display()))
        });
        match decoded {
            Ok(audio) => Some(audio),
            Err(why) if need.stems => {
                log::warn!(
                    "set playback: the stems of track {} cannot play: {why}",
                    need.index
                );
                None
            }
            Err(why) => {
                log::warn!("set playback: track {} cannot play: {why}", need.index);
                if !self.fed.missing.contains(&need.index) {
                    self.fed.missing.push(need.index);
                }
                None
            }
        }
    }

    /// Decodes what is needed by `until` ahead of its loads.
    fn prepare(&mut self, until: u64) {
        let ahead: Vec<Need> = tracks_needed(&self.steps[self.next..], until).collect();
        for need in ahead {
            if self.shared.stop.load(Ordering::Acquire) {
                return;
            }
            let loads = need.stems && self.loads_stems(need.index);
            if self.audio(need).is_none() && loads {
                // Its load falls back to the whole track.
                self.audio(Need {
                    index: need.index,
                    stems: false,
                });
            }
        }
    }

    /// Whether a step still to come loads the set's track `index` as stems
    /// (not only grows them under it).
    fn loads_stems(&self, index: usize) -> bool {
        self.steps[self.next..]
            .iter()
            .any(|t| matches!(t.step, Step::Load { index: i, stems: true, .. } if i == index))
    }

    /// Lets go of what no later step needs: the decks hold it now.
    fn forget_used(&mut self) {
        let rest = &self.steps[self.next..];
        self.prepared.retain(|need, _| {
            rest.iter()
                .any(|t| t.step.needs().is_some_and(|n| n.index == need.index))
        });
    }
}
