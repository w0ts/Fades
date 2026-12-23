//! A Launchpad drives the Wishes box on an Overbridge deck, by itself: no
//! setting, nothing on screen. It runs while a box that runs Wishes plays
//! on an Overbridge deck (the first such deck) and a Launchpad is plugged
//! in that no DJ controller of the person's uses; it stops when either
//! goes. Its pads play and edit the box over the box's own MIDI port; its
//! start and stop do what the deck's play button does.

#[cfg(any(target_os = "macos", windows))]
mod midi;
#[cfg(any(target_os = "macos", windows, test))]
pub mod ports;
pub mod worker;

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use fades_engine::{Command, DeckCommand};
use fades_launchpad::host::{Facts, Session};
use fades_launchpad::prefs::Prefs;

use crate::dn2::line::Dn2Line;
use worker::{Event, Opener, Worker};

/// Makes the opener a new Launchpad thread looks with.
pub type MakeOpener = Arc<dyn Fn() -> Option<Box<dyn Opener>> + Send + Sync>;

/// The Launchpad thread, while one runs.
struct Thread {
    deck: usize,
    line: Arc<dyn Dn2Line>,
    events: Sender<Event>,
    sessions: Receiver<Session>,
    facts: Option<Facts>,
    taken: Vec<String>,
    handle: std::thread::JoinHandle<()>,
}

/// The Launchpad side of the app.
pub struct Launchpads {
    thread: Option<Thread>,
    /// The Launchpad's pages' settings, kept while the app runs.
    prefs: Arc<Mutex<Prefs>>,
    opener: MakeOpener,
}

impl std::fmt::Debug for Launchpads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Launchpads")
            .field("deck", &self.thread.as_ref().map(|t| t.deck))
            .finish_non_exhaustive()
    }
}

impl Default for Launchpads {
    /// Launchpads on the system's MIDI ports (none where Overbridge decks
    /// are not offered).
    fn default() -> Self {
        #[cfg(any(target_os = "macos", windows))]
        let opener: MakeOpener = Arc::new(|| Some(Box::new(midi::System) as Box<dyn Opener>));
        #[cfg(not(any(target_os = "macos", windows)))]
        let opener: MakeOpener = Arc::new(|| None);
        Self::with_opener(opener)
    }
}

impl Launchpads {
    /// Launchpads found by `opener` (the tests' stand-ins).
    pub fn with_opener(opener: MakeOpener) -> Self {
        Self {
            thread: None,
            prefs: Arc::default(),
            opener,
        }
    }

    /// The Launchpad pages' settings as saved (`Prefs::to_bytes`).
    pub fn prefs_bytes(&self) -> Vec<u8> {
        self.prefs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .to_bytes()
    }

    /// Takes the settings saved in `bytes` (anything unreadable: the
    /// defaults, field by field).
    pub fn load_prefs(&mut self, bytes: &[u8]) {
        *self.prefs.lock().unwrap_or_else(PoisonError::into_inner) = Prefs::from_bytes(bytes);
    }

    /// Never looks at a MIDI port.
    #[cfg(test)]
    pub fn detached() -> Self {
        Self::with_opener(Arc::new(|| None))
    }

    /// The deck a Launchpad thread runs for.
    #[cfg(test)]
    pub fn runs_for(&self) -> Option<usize> {
        self.thread.as_ref().map(|t| t.deck)
    }

    /// Once a frame: the Wishes deck and its box's port (`None`: none),
    /// the deck's play, clock and Link (`facts`) and the ports a DJ
    /// controller uses (`taken`). Gives the deck's play commands the
    /// Launchpad asked for.
    pub fn tick(
        &mut self,
        wishes: Option<(usize, Arc<dyn Dn2Line>)>,
        facts: Facts,
        taken: &[String],
    ) -> Vec<Command> {
        let same = match (&self.thread, &wishes) {
            (Some(t), Some((d, line))) => t.deck == *d && Arc::ptr_eq(&t.line, line),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.stop();
            if let Some((deck, line)) = wishes {
                self.start(deck, line, taken);
            }
        }
        let Some(thread) = &mut self.thread else {
            return Vec::new();
        };
        if thread.facts != Some(facts) {
            thread.facts = Some(facts);
            drop(thread.events.send(Event::Facts(facts)));
        }
        if thread.taken != taken {
            thread.taken = taken.to_vec();
            drop(thread.events.send(Event::Taken(taken.to_vec())));
        }
        let deck = thread.deck;
        thread
            .sessions
            .try_iter()
            .map(|s| Command::Deck(deck, play_command(s)))
            .collect()
    }

    fn start(&mut self, deck: usize, line: Arc<dyn Dn2Line>, taken: &[String]) {
        let Some(opener) = (self.opener)() else {
            return;
        };
        let (events, inbox) = channel();
        let (sessions_tx, sessions) = channel();
        let worker = Worker::new(
            Arc::clone(&line),
            opener,
            events.clone(),
            sessions_tx,
            Arc::clone(&self.prefs),
            taken.to_vec(),
        );
        let spawned = std::thread::Builder::new()
            .name("launchpad".into())
            .spawn(move || worker.run(&inbox));
        let handle = match spawned {
            Ok(handle) => handle,
            Err(e) => {
                log::warn!("Launchpad: {e}");
                return;
            }
        };
        self.thread = Some(Thread {
            handle,
            deck,
            line,
            events,
            sessions,
            facts: None,
            taken: taken.to_vec(),
        });
    }

    /// The thread leaves by itself: the Launchpad back to its own mode,
    /// live control given back.
    fn stop(&mut self) {
        if let Some(thread) = self.thread.take() {
            drop(thread.events.send(Event::Quit));
        }
    }
}

impl Launchpads {
    /// The app quits: the thread leaves (the Launchpad's pads dark, back to
    /// its own mode, live control given back), waited for a moment so the
    /// app does not end before it (the User, 2026-12-23).
    pub fn quit(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        drop(thread.events.send(Event::Quit));
        let start = std::time::Instant::now();
        while !thread.handle.is_finished() && start.elapsed() < QUIT_WAIT {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if !thread.handle.is_finished() {
            log::warn!("Launchpad: still leaving at quit");
        }
    }
}

/// How long the quit waits for the Launchpad to leave: it sends a few
/// messages, done in a few milliseconds.
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

impl Drop for Launchpads {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What the deck does for the Launchpad's start and stop: what its own
/// play button does.
pub fn play_command(session: Session) -> DeckCommand {
    match session {
        Session::Toggle => DeckCommand::TogglePlay,
        Session::Start => DeckCommand::Play,
        Session::Stop => DeckCommand::Pause,
    }
}

/// The master clock's place in sixteenths, while the deck plays.
pub fn tick16(playing: bool, clock_beat: f64) -> Option<u32> {
    if !playing || !clock_beat.is_finite() || clock_beat < 0.0 {
        return None;
    }
    let sixteenths = (clock_beat * 4.0).floor() % f64::from(u32::MAX);
    // In range: whole, not negative, below u32::MAX.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked above: whole, not negative, below u32::MAX"
    )]
    Some(sixteenths as u32)
}

#[cfg(test)]
mod tests {
    use super::{play_command, tick16};
    use fades_engine::DeckCommand;
    use fades_launchpad::host::Session;

    #[test]
    fn the_launchpads_start_and_stop_are_the_decks_play_button() {
        assert!(matches!(
            play_command(Session::Toggle),
            DeckCommand::TogglePlay
        ));
        assert!(matches!(play_command(Session::Start), DeckCommand::Play));
        assert!(matches!(play_command(Session::Stop), DeckCommand::Pause));
    }

    #[test]
    fn the_clock_counts_in_sixteenths_only_while_the_deck_plays() {
        assert_eq!(tick16(true, 2.6), Some(10));
        assert_eq!(tick16(false, 2.6), None);
        assert_eq!(tick16(true, -1.0), None);
        assert_eq!(tick16(true, f64::NAN), None);
    }
}
