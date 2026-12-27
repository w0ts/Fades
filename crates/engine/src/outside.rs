//! What moves the sound from outside the commands: a timecode record's
//! drive of its deck, and an outside clock (MIDI clock in, Link). A set
//! recording keeps them block by block, in their own ring of the journal
//! ([`Outside`]); a set's playback carries them back through its lane
//! ([`ReplayMove`]), each in the place of the block it was read in, and the
//! live record and the live clock are read but left aside meanwhile.
//! Plain values only: nothing here allocates.

use fades_sync::Command as SyncCommand;

use crate::takeover::Key;
use crate::timecode::Hand;
use crate::timecode::drive::{apply, let_go_record, sync_on_change};
use crate::timecode::policy::{Correction, Drive};
use crate::{DECKS, Renderer};

/// A record's drive of its deck in one block.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DriveMove {
    /// What it did to the deck; `None`: a jog held the deck, the record
    /// left it alone.
    pub drive: Option<Drive>,
    /// What the record held of the deck before the block.
    pub hand: Hand,
    /// The record's last trusted speed.
    pub speed: f64,
}

/// What an outside clock gave the sync in one block.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClockMove {
    /// The MIDI clock's tempo and beat.
    pub tempo: Option<f64>,
    pub beat: Option<f64>,
    /// The Link session's phase, while a Link timeline is in.
    pub link: Option<f64>,
}

/// One block's move from outside, for a recording.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutsideMove {
    Drive(usize, DriveMove),
    Clock(ClockMove),
}

/// An outside move at the block starting at `frame` (the renderer's).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outside {
    pub frame: u64,
    pub what: OutsideMove,
}

/// What a set's playback plays in the place of the outside sources.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReplayMove {
    /// A record took deck `0` (`true`) or let it go.
    Timecode(usize, bool),
    Drive(usize, DriveMove),
    Clock(ClockMove),
}

/// How close a record's speed must be to the set's deck to count as in
/// step with it (a share of the deck's speed).
pub const IN_STEP: f64 = 0.02;

/// Whether a record turning at `record` is in step with a set's deck
/// moving at `deck` (both 1 at normal speed): both roll forward, within
/// `IN_STEP` of each other.
pub fn in_step(record: f64, deck: f64) -> bool {
    deck > 0.5 && (record - deck).abs() <= IN_STEP * deck
}

/// Whether `now` need not be written after `last`: the same drive again,
/// with no correction (a playback does the last one again until a new one
/// comes).
pub fn repeats(last: Option<&DriveMove>, now: &DriveMove) -> bool {
    let corrects = now
        .drive
        .is_some_and(|d| !matches!(d.correction, Correction::None));
    last == Some(now) && !corrects
}

/// A deck the playback drives as its record did.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Replayed {
    hand: Hand,
    speed: f64,
    /// The drive that came for this block.
    fresh: Option<DriveMove>,
    /// The one before, done again while none comes.
    last: Option<DriveMove>,
}

impl Replayed {
    /// The drive of this block.
    fn next(&mut self) -> Option<DriveMove> {
        let m = self.fresh.take().or(self.last)?;
        self.last = Some(m);
        Some(m)
    }
}

/// The renderer's side: what the recording wrote last, and what the
/// playback replays.
#[derive(Debug, Default)]
pub(crate) struct OutsideState {
    replayed: [Option<Replayed>; DECKS],
    /// The clock the playback gives the sync.
    clock: ClockMove,
    written_drive: [Option<DriveMove>; DECKS],
    written_clock: ClockMove,
    /// How long each deck's record has been in step with the set's deck.
    in_step: [usize; DECKS],
    /// Whether the set drove each deck in the last block.
    was_replayed: [bool; DECKS],
}

impl OutsideState {
    /// A recording starts: the first moves are written whole.
    pub(crate) fn start_writing(&mut self) {
        self.written_drive = [None; DECKS];
        self.written_clock = ClockMove::default();
    }

    /// A playback starts or ends: nothing is replayed yet.
    pub(crate) fn start_replay(&mut self) {
        self.replayed = [None; DECKS];
        self.clock = ClockMove::default();
        self.in_step = [0; DECKS];
        self.was_replayed = [false; DECKS];
    }
}

impl Renderer {
    /// Whether the set's playback drives deck `ch` (its record is left
    /// aside).
    pub(crate) fn replays_deck(&self, ch: usize) -> bool {
        ch < DECKS && self.lane.as_ref().is_some_and(|l| !l.taken(Key::Deck(ch)))
    }

    /// Whether a timecode record moves deck `ch`: its own, or the one of
    /// the set that plays.
    pub(crate) fn driven_by_record(&self, ch: usize) -> bool {
        if self.replays_deck(ch) {
            self.outside.replayed[ch].is_some()
        } else {
            self.timecode[ch].is_some()
        }
    }

    /// Whether the set's playback gives the sync its outside clock.
    pub(crate) fn replays_clock(&self) -> bool {
        self.lane.as_ref().is_some_and(|l| !l.taken(Key::Clock))
    }

    /// The User took `key` over (`Command::Take`).
    pub(crate) fn take_over(&mut self, key: Key) {
        if let Some(lane) = &self.lane {
            lane.mask.take(key);
        }
    }

    /// Deck `ch` took a new track (or none): the drive written or replayed
    /// last is not done again on it.
    pub(crate) fn new_track(&mut self, ch: usize) {
        if ch < DECKS {
            self.outside.written_drive[ch] = None;
            if let Some(r) = &mut self.outside.replayed[ch] {
                r.last = None;
                r.fresh = None;
            }
        }
    }

    /// Deck `ch`'s record is in step with the set's deck (`in_step`) this
    /// block: held long enough, the deck is taken over. A deck that was
    /// just taken carries on from where the set had it: its record takes
    /// the set's hold of the deck and turns relative.
    pub(crate) fn watch_take(&mut self, ch: usize, in_step: bool, frames: usize) {
        let replayed = self.replays_deck(ch);
        let state = &mut self.outside;
        if replayed && in_step {
            state.in_step[ch] += frames;
            if state.in_step[ch] >= self.sample_rate as usize / 2 {
                self.take_over(Key::Deck(ch));
            }
        } else {
            state.in_step[ch] = 0;
        }
        let replayed = self.replays_deck(ch);
        let was = std::mem::replace(&mut self.outside.was_replayed[ch], replayed);
        if was && !replayed {
            let hand = self.outside.replayed[ch].map(|r| r.hand);
            if let Some(Some(tc)) = self.timecode.get_mut(ch) {
                if let Some(hand) = hand {
                    tc.hand = hand;
                }
                tc.set_user_jumped();
            }
        }
    }

    /// Writes a record's drive to the journal, unless it repeats the last.
    pub(crate) fn journal_drive(&mut self, ch: usize, m: DriveMove) {
        let Some(journal) = &mut self.journal else {
            return;
        };
        let last = &mut self.outside.written_drive[ch];
        if repeats(last.as_ref(), &m) {
            return;
        }
        *last = Some(m);
        journal.outside(Outside {
            frame: self.block_frame,
            what: OutsideMove::Drive(ch, m),
        });
    }

    /// Writes the outside clock's reading to the journal when it changed.
    fn journal_clock(&mut self, m: ClockMove) {
        let Some(journal) = &mut self.journal else {
            return;
        };
        if self.outside.written_clock == m {
            return;
        }
        self.outside.written_clock = m;
        journal.outside(Outside {
            frame: self.block_frame,
            what: OutsideMove::Clock(m),
        });
    }

    /// The clock the sync follows this block: `live` as read, written to
    /// a recording; the set's own while one plays.
    pub(crate) fn outside_clock(&mut self, live: ClockMove) -> ClockMove {
        self.journal_clock(live);
        if self.replays_clock() {
            self.outside.clock
        } else {
            live
        }
    }

    /// A move of a set's playback, due now: a drive waits for its block.
    pub(crate) fn replay(&mut self, m: ReplayMove) {
        match m {
            ReplayMove::Timecode(ch, on) if ch < DECKS => self.replay_timecode(ch, on),
            ReplayMove::Drive(ch, m) => {
                if let Some(Some(r)) = self.outside.replayed.get_mut(ch) {
                    r.fresh = Some(m);
                }
            }
            ReplayMove::Clock(m) => self.outside.clock = m,
            ReplayMove::Timecode(..) => {}
        }
    }

    /// A record took deck `ch` or let it go, as `set_timecode` does it.
    fn replay_timecode(&mut self, ch: usize, on: bool) {
        let old = std::mem::replace(&mut self.outside.replayed[ch], on.then(Replayed::default));
        if let Some(on) = sync_on_change(old.is_some(), on) {
            self.sync.handle(SyncCommand::SetSync(ch, on));
        }
        if let Some(old) = old {
            let_go_record(old.hand, old.speed, &mut self.decks[ch], &mut self.sync, ch);
        }
    }

    /// Moves deck `ch` as its record did in this block of the recording.
    pub(crate) fn replay_drive(&mut self, ch: usize) {
        let Some(r) = self.outside.replayed[ch].as_mut() else {
            return;
        };
        let Some(m) = r.next() else {
            return;
        };
        let Some(drive) = m.drive else {
            return;
        };
        r.hand = m.hand;
        r.speed = m.speed;
        let deck = &mut self.decks[ch];
        let scratching = deck.state().scratching;
        apply(
            &mut r.hand,
            m.speed,
            deck,
            &mut self.sync,
            ch,
            drive,
            scratching,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timecode::policy::Motion;

    fn roll(speed: f64, correction: Correction) -> DriveMove {
        DriveMove {
            drive: Some(Drive {
                motion: Motion::Roll { speed },
                correction,
            }),
            hand: Hand::default(),
            speed,
        }
    }

    #[test]
    fn a_drive_like_the_last_is_not_written_but_a_correction_always_is() {
        let a = roll(1.0, Correction::None);
        assert!(!repeats(None, &a));
        assert!(repeats(Some(&a), &a));
        assert!(!repeats(Some(&a), &roll(1.01, Correction::None)));
        let seek = roll(1.0, Correction::Seek(2.0));
        assert!(!repeats(Some(&seek), &seek));
        let idle = DriveMove::default();
        assert!(repeats(Some(&idle), &idle));
    }

    #[test]
    fn a_record_is_in_step_when_both_roll_at_nearly_one_speed() {
        assert!(in_step(1.01, 1.0));
        assert!(!in_step(1.03, 1.0));
        assert!(!in_step(0.0, 0.0), "standing still is not in step");
        assert!(!in_step(-1.0, 1.0), "turning back is not in step");
    }

    #[test]
    fn a_replayed_deck_does_the_last_drive_again_until_a_new_one_comes() {
        let mut r = Replayed::default();
        assert_eq!(r.next(), None);
        let a = roll(1.0, Correction::None);
        r.fresh = Some(a);
        assert_eq!(r.next(), Some(a));
        assert_eq!(r.next(), Some(a), "repeated");
        let b = roll(0.9, Correction::None);
        r.fresh = Some(b);
        assert_eq!(r.next(), Some(b));
    }
}
