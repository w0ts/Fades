//! What the decks do that is heard as their pitch, for the log: each change
//! of a deck's tempo larger than `TEMPO_STEP`, of its key shift, keylock,
//! sync, master or scratching, as the screen sees it, with what the app
//! last sent that deck (the likely cause). Read on the UI thread from the
//! engine's state; nothing here touches the audio thread.

use std::time::{Duration, Instant};

use fades_engine::{Command, DECKS, DeckCommand, DeckState, EngineState, SyncCommand};

use crate::watchdog::RateLimit;

/// A tempo change smaller than this (a ratio, 0.5 %) is not logged: the
/// sync's phase pull and slow drifts stay out of the log.
const TEMPO_STEP: f64 = 0.005;
/// One line per deck at most this often; what is held back shows in the
/// next line (old value → new, and how many were held).
const LINE_GAP: Duration = Duration::from_millis(250);
/// A command sent longer ago than this is not named as the cause.
const CAUSE_AGE: Duration = Duration::from_secs(2);

/// What the app sent a deck, as far as its pitch goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sent {
    Tempo,
    Scratch,
    Seek,
    Nudge,
    Key,
    Play,
    Reverse,
    Sync,
}

impl Sent {
    fn name(self) -> &'static str {
        match self {
            Self::Tempo => "tempo",
            Self::Scratch => "scratch",
            Self::Seek => "seek or jump",
            Self::Nudge => "nudge",
            Self::Key => "key or keylock",
            Self::Play => "play or pause",
            Self::Reverse => "reverse",
            Self::Sync => "sync",
        }
    }
}

/// The deck a command is for and what it is, when it matters to its pitch.
pub(crate) fn sent_of(command: &Command) -> Option<(usize, Sent)> {
    match command {
        Command::Deck(d, c) => deck_sent(c).map(|s| (*d, s)),
        Command::Sync(
            SyncCommand::SetSync(d, _)
            | SyncCommand::Bend(d, _)
            | SyncCommand::ReleasePhase(d)
            | SyncCommand::TempoSync(d)
            | SyncCommand::PhaseSync(d)
            | SyncCommand::SetMaster(Some(d)),
        ) => Some((*d, Sent::Sync)),
        _ => None,
    }
}

fn deck_sent(command: &DeckCommand) -> Option<Sent> {
    Some(match command {
        DeckCommand::SetTempo(_) => Sent::Tempo,
        DeckCommand::ScratchStart
        | DeckCommand::JogStart
        | DeckCommand::ScratchMove(_)
        | DeckCommand::ScratchEnd => Sent::Scratch,
        DeckCommand::Seek { .. } | DeckCommand::BeatJump { .. } | DeckCommand::JumpToCue(_) => {
            Sent::Seek
        }
        DeckCommand::Nudge(_) => Sent::Nudge,
        DeckCommand::SetKeyAdjust(_)
        | DeckCommand::SetKeylock(_)
        | DeckCommand::SetKeylockRange(_) => Sent::Key,
        DeckCommand::Play | DeckCommand::Pause | DeckCommand::TogglePlay => Sent::Play,
        DeckCommand::Reverse(_) => Sent::Reverse,
        _ => return None,
    })
}

/// A deck's on / off states the log follows, in `Seen::flags`.
const FLAGS: [&str; 4] = ["keylock", "scratching", "synced", "master"];
const KEYLOCK: usize = 0;
const SCRATCHING: usize = 1;
const SYNCED: usize = 2;
const MASTER: usize = 3;

/// A deck as last logged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Seen {
    pub tempo: f64,
    pub key_adjust: f32,
    /// On or off, as `FLAGS` names them.
    pub flags: [bool; FLAGS.len()],
}

impl Seen {
    pub(crate) fn of(state: &EngineState, d: usize) -> Self {
        let deck: &DeckState = &state.decks[d];
        let mut flags = [false; FLAGS.len()];
        flags[KEYLOCK] = deck.keylock;
        flags[SCRATCHING] = deck.scratching;
        flags[SYNCED] = state.sync.synced.get(d).copied().unwrap_or(false);
        flags[MASTER] = state.sync.master == Some(d);
        Self {
            tempo: deck.tempo,
            key_adjust: deck.key_adjust,
            flags,
        }
    }
}

/// What changed from `old` to `new` worth a line, in words; `None` when
/// nothing did.
pub(crate) fn changes(old: &Seen, new: &Seen) -> Option<String> {
    let mut parts = Vec::new();
    if old.tempo > 0.0 && (new.tempo / old.tempo - 1.0).abs() > TEMPO_STEP {
        parts.push(format!(
            "tempo {:.4} -> {:.4} ({:+.1} %)",
            old.tempo,
            new.tempo,
            (new.tempo / old.tempo - 1.0) * 100.0
        ));
    }
    if (new.key_adjust - old.key_adjust).abs() > 0.01 {
        parts.push(format!(
            "key shift {:+.2} -> {:+.2}",
            old.key_adjust, new.key_adjust
        ));
    }
    for ((name, was), is) in FLAGS.iter().zip(old.flags).zip(new.flags) {
        if was != is {
            parts.push(format!("{name} {}", if is { "on" } else { "off" }));
        }
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

pub(crate) fn letter(d: usize) -> char {
    char::from(b'A' + u8::try_from(d % 26).unwrap_or(0))
}

/// A mouse gesture on one of deck `d`'s views, for the log: `view` (the
/// strip, the overview, the phase meter), `what` (starts / ends), and where
/// the playhead is.
pub(crate) fn gesture(d: usize, view: &str, what: &str, position_s: f64) {
    log::info!(
        "deck {}: mouse drag on the {view} {what} at {position_s:.2} s",
        letter(d)
    );
}

/// Watches the decks from the screen's side; `observe` gives the lines to log.
#[derive(Debug)]
pub(crate) struct DeckWatch {
    /// What was last logged of each deck, and its track's generation.
    seen: [Option<(Seen, u64)>; DECKS],
    /// What the app last sent each deck, and when.
    sent: [Option<(Sent, Instant)>; DECKS],
    limits: [RateLimit; DECKS],
}

impl Default for DeckWatch {
    fn default() -> Self {
        Self {
            seen: [None; DECKS],
            sent: [None; DECKS],
            limits: std::array::from_fn(|_| RateLimit::new(LINE_GAP)),
        }
    }
}

impl DeckWatch {
    /// Takes note of the commands about to go to the engine.
    pub(crate) fn note(&mut self, commands: &[Command], now: Instant) {
        for (d, sent) in commands.iter().filter_map(sent_of) {
            if let Some(slot) = self.sent.get_mut(d) {
                *slot = Some((sent, now));
            }
        }
    }

    /// The lines worth logging since the last look: a new track starts the
    /// deck afresh without a line.
    pub(crate) fn observe(&mut self, state: &EngineState, now: Instant) -> Vec<String> {
        let mut lines = Vec::new();
        for d in 0..DECKS {
            let deck = &state.decks[d];
            if !deck.loaded {
                self.seen[d] = None;
                continue;
            }
            let new = Seen::of(state, d);
            let Some((old, generation)) = self.seen[d].filter(|s| s.1 == deck.generation) else {
                self.seen[d] = Some((new, deck.generation));
                continue;
            };
            let Some(what) = changes(&old, &new) else {
                continue;
            };
            // Held back, the deck keeps its last logged values: the next
            // line goes from them.
            let Some(held) = self.limits[d].allow(now) else {
                continue;
            };
            self.seen[d] = Some((new, generation));
            lines.push(self.line(d, &what, &new, (held, now), deck.playing));
        }
        lines
    }

    fn line(
        &self,
        d: usize,
        what: &str,
        new: &Seen,
        (held, now): (u32, Instant),
        playing: bool,
    ) -> String {
        let role = match (new.flags[SYNCED], new.flags[MASTER]) {
            (_, true) => "master",
            (true, false) => "synced follower",
            (false, false) => "not synced",
        };
        let cause = self.sent[d]
            .map(|(sent, at)| (sent, now.saturating_duration_since(at)))
            .filter(|(_, age)| *age <= CAUSE_AGE)
            .map_or_else(
                || "nothing sent to it lately".to_owned(),
                |(sent, age)| {
                    format!(
                        "last sent to it: {} {:.2} s ago",
                        sent.name(),
                        age.as_secs_f64()
                    )
                },
            );
        let state = if playing { "playing" } else { "stopped" };
        let held = if held > 0 {
            format!(" ({held} changes held back)")
        } else {
            String::new()
        };
        format!(
            "deck {}: {what}; {role}, {state}, keylock {}; {cause}{held}",
            letter(d),
            if new.flags[KEYLOCK] { "on" } else { "off" }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(tempo: f64) -> Seen {
        Seen {
            tempo,
            key_adjust: 0.0,
            flags: [false, false, true, false],
        }
    }

    fn state(tempo: f64) -> EngineState {
        let mut state = EngineState::default();
        state.decks[0].loaded = true;
        state.decks[0].playing = true;
        state.decks[0].tempo = tempo;
        state.sync.synced[0] = true;
        state
    }

    #[test]
    fn a_tempo_drift_under_half_a_percent_is_not_a_change() {
        assert_eq!(changes(&seen(1.0), &seen(1.004)), None);
        let line = changes(&seen(0.73), &seen(1.369)).unwrap();
        assert!(line.contains("tempo 0.7300 -> 1.3690 (+87.5 %)"), "{line}");
    }

    #[test]
    fn flags_and_the_key_shift_are_changes() {
        let mut new = seen(1.0);
        new.flags[SCRATCHING] = true;
        new.key_adjust = 1.0;
        let line = changes(&seen(1.0), &new).unwrap();
        assert!(line.contains("key shift +0.00 -> +1.00"), "{line}");
        assert!(line.contains("scratching on"), "{line}");
    }

    #[test]
    fn a_jump_in_tempo_is_logged_with_what_was_sent_last() {
        let mut watch = DeckWatch::default();
        let now = Instant::now();
        assert_eq!(watch.observe(&state(1.04), now), Vec::<String>::new());
        watch.note(&[Command::Deck(0, DeckCommand::Seek { seconds: 1.0 })], now);
        let later = now + Duration::from_millis(100);
        let lines = watch.observe(&state(1.369), later);
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("deck A: tempo 1.0400 -> 1.3690"),
            "{}",
            lines[0]
        );
        assert!(
            lines[0].contains("synced follower, playing"),
            "{}",
            lines[0]
        );
        assert!(
            lines[0].contains("last sent to it: seek or jump 0.10 s ago"),
            "{}",
            lines[0]
        );
    }

    #[test]
    fn changes_held_back_go_out_together_from_the_last_logged_value() {
        let mut watch = DeckWatch::default();
        let now = Instant::now();
        watch.observe(&state(1.0), now);
        assert_eq!(watch.observe(&state(1.1), now).len(), 1);
        let soon = now + Duration::from_millis(50);
        assert_eq!(watch.observe(&state(1.2), soon), Vec::<String>::new());
        let later = now + LINE_GAP;
        let lines = watch.observe(&state(1.3), later);
        assert!(lines[0].contains("tempo 1.1000 -> 1.3000"), "{}", lines[0]);
        assert!(lines[0].contains("(1 changes held back)"), "{}", lines[0]);
        assert!(
            lines[0].contains("nothing sent to it lately"),
            "{}",
            lines[0]
        );
    }

    #[test]
    fn a_new_track_starts_the_deck_afresh() {
        let mut watch = DeckWatch::default();
        let now = Instant::now();
        watch.observe(&state(1.0), now);
        let mut other = state(1.5);
        other.decks[0].generation += 1;
        assert_eq!(watch.observe(&other, now), Vec::<String>::new());
    }

    #[test]
    fn sync_commands_name_their_deck() {
        let command = Command::Sync(SyncCommand::Bend(2, 1.01));
        assert_eq!(sent_of(&command), Some((2, Sent::Sync)));
        let command = Command::Deck(1, DeckCommand::ScratchMove(0.1));
        assert_eq!(sent_of(&command), Some((1, Sent::Scratch)));
    }
}
