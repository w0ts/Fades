//! The renderer's side: each timecode deck reads its input pair, decodes
//! and moves its deck, before sync runs (allocation-free).

use fades_deck::{Command as DeckCommand, Deck};
use fades_sync::Command as SyncCommand;

use std::sync::atomic::Ordering;

use super::log::DeckBlock;
use super::policy::{Correction, DeckView, Drive, Motion};
use super::{Hand, TimecodeDeck};
use crate::outside::DriveMove;
use crate::{Command, DECKS, Garbage, Renderer};

/// Under this speed a platter counts as stopped when its deck is let go.
const STOPPED: f64 = 0.1;
/// What the DVS log hears a held deck's drive as: a jog has it.
const FREE: Drive = Drive {
    motion: Motion::Free,
    correction: Correction::None,
};

impl Renderer {
    /// What a deck plays from its input: a live input pair or a timecode
    /// record, one or the other.
    pub(crate) fn deck_input_command(&mut self, command: Command) {
        match command {
            Command::LiveInput(ch, routing) => {
                if let Some(live) = self.live.get_mut(ch) {
                    *live = routing;
                }
                if routing.is_some() {
                    self.set_timecode(ch, None);
                }
            }
            Command::Timecode(ch, deck) => {
                if deck.is_some()
                    && let Some(live) = self.live.get_mut(ch)
                {
                    *live = None;
                }
                self.set_timecode(ch, deck);
            }
            Command::TimecodeSettings(ch, settings) => {
                if let Some(Some(deck)) = self.timecode.get_mut(ch) {
                    deck.set_settings(settings);
                }
            }
            _ => {}
        }
    }

    /// A deck command from the app moved deck `ch`: an adaptive deck keeps
    /// the User's jump, an exact one goes back to the needle. Sync's moves
    /// and the record's own seeks do not come this way.
    pub(crate) fn user_jumped(&mut self, ch: usize) {
        if let Some(Some(tc)) = self.timecode.get_mut(ch) {
            tc.set_user_jumped();
        }
    }

    /// Installs or removes deck `ch`'s timecode control; the old one goes
    /// to be freed, its scratch let go and its sync bend undone.
    pub(crate) fn set_timecode(&mut self, ch: usize, deck: Option<Box<TimecodeDeck>>) {
        if ch >= DECKS {
            return;
        }
        let was = self.timecode[ch].is_some();
        let now = deck.is_some();
        let old = std::mem::replace(&mut self.timecode[ch], deck);
        if let Some(on) = sync_on_change(was, now) {
            self.sync.handle(SyncCommand::SetSync(ch, on));
        }
        if let Some(old) = old {
            let_go_record(
                old.hand,
                old.speed(),
                &mut self.decks[ch],
                &mut self.sync,
                ch,
            );
            drop(self.garbage.push(Garbage::Timecode(old)));
        }
    }

    /// Runs every timecode deck on the block the input feed delivered.
    /// While a set plays, a deck's record is read but the set's drive
    /// moves the deck (`outside`), unless the deck was taken over.
    pub(crate) fn drive_timecode(&mut self, frames: usize) {
        let dt = frames as f64 / f64::from(self.sample_rate);
        let sync = self.sync.state();
        for ch in 0..DECKS {
            let replayed = self.replays_deck(ch);
            let mut recorded = None;
            let mut step = None;
            self.sync.set_by_record(ch, self.driven_by_record(ch));
            if let Some(tc) = self.timecode[ch].as_deref_mut() {
                tc.read_input(self.input.as_deref(), frames);
                let deck = &mut self.decks[ch];
                let state = deck.state();
                let view = DeckView {
                    position_s: deck.position_s(),
                    end_s: state.loaded.then_some(state.duration_s),
                    track: state.generation,
                    user_jumped: false,
                    synced: sync.synced[ch] && sync.master != Some(ch),
                    leads: sync.synced[ch] && sync.master == Some(ch),
                    tempo: state.tempo,
                };
                // A jog that holds the deck (a scratch this deck did not
                // start) has it until it lets go.
                let jog = state.scratching && !tc.hand.scratching;
                let user_jump = tc.user_jump_pending();
                let drive = tc.step(frames, &view, dt);
                let rate = if state.playing { state.tempo } else { 0.0 };
                step = Some(crate::outside::in_step(tc.speed(), rate));
                if !replayed {
                    let (hand, speed) = (tc.hand, tc.speed());
                    if !jog {
                        apply(
                            &mut tc.hand,
                            speed,
                            deck,
                            &mut self.sync,
                            ch,
                            drive,
                            state.scratching,
                        );
                    }
                    recorded = Some(DriveMove {
                        drive: (!jog).then_some(drive),
                        hand,
                        speed,
                    });
                }
                if let Some(dvs) = self.dvs.as_deref_mut()
                    && !replayed
                {
                    let block = DeckBlock {
                        view,
                        looping: state.loop_active,
                        user_jump,
                        deck_rate: rate,
                        drive: if jog { FREE } else { drive },
                        frame: self.block_frame,
                        frames,
                        sample_rate: self.sample_rate,
                        xruns: self.stats.xruns.load(Ordering::Relaxed),
                        overruns: self.stats.overruns.load(Ordering::Relaxed),
                    };
                    dvs.observe(ch, tc, self.input.as_deref(), &block);
                }
                self.live_taps.process(ch, tc.stereo_mut(frames));
            }
            if let Some(m) = recorded {
                self.journal_drive(ch, m);
            }
            if let Some(in_step) = step {
                self.watch_take(ch, in_step, frames);
            }
            if replayed {
                self.replay_drive(ch);
            }
        }
    }
}

/// A record let go of its deck (taken off, or its replay ended): its
/// scratch ends (a platter standing still pauses the deck) and its bend of
/// sync is undone.
pub(crate) fn let_go_record(
    hand: Hand,
    speed: f64,
    deck: &mut Deck,
    sync: &mut fades_sync::Sync,
    ch: usize,
) {
    if hand.scratching {
        drop(deck.handle(DeckCommand::ScratchEnd));
        if speed.abs() < STOPPED {
            drop(deck.handle(DeckCommand::Pause));
        }
    }
    if hand.bent {
        sync.handle(SyncCommand::Bend(ch, 1.0));
    }
}

/// Applies a drive to the deck (and to sync, for a synced deck); `speed`
/// is the record's last trusted speed.
pub(crate) fn apply(
    hand: &mut Hand,
    speed: f64,
    deck: &mut Deck,
    sync: &mut fades_sync::Sync,
    ch: usize,
    drive: Drive,
    deck_scratching: bool,
) {
    let mut scratching = hand.scratching && deck_scratching;
    match drive.correction {
        Correction::Seek(seconds) => {
            if scratching {
                drop(deck.handle(DeckCommand::ScratchEnd));
            }
            drop(deck.handle(DeckCommand::Seek { seconds }));
            if scratching {
                drop(deck.handle(DeckCommand::ScratchStart));
            }
            // Decision 6: a needle drop on a synced deck lands on the
            // clock's phase, whatever a hand's move had released before:
            // on the nearest beat in phase, as close to the needle as the
            // phase allows (not on the master's beat one).
            if sync.state().synced[ch] {
                sync.handle(SyncCommand::SetSync(ch, true));
                sync.handle(SyncCommand::AlignBeat(ch));
            }
            // The needle put down on a turning record is not a hand's
            // nudge: the let-go that follows keeps the clock's phase.
            hand.nudging = false;
        }
        Correction::Nudge(seconds) => drop(deck.handle(DeckCommand::Nudge(seconds))),
        Correction::None => {}
    }
    if matches!(drive.motion, Motion::Handle { .. }) && stood_still(speed) {
        // The platter stopped under the hand: what follows is a start.
        hand.nudging = false;
    }
    let nudging = hand.nudging;
    let let_go = |deck: &mut Deck, sync: &mut fades_sync::Sync, scratching: &mut bool| {
        if std::mem::take(scratching) {
            drop(deck.handle(DeckCommand::ScratchEnd));
            if let Some(command) = let_go_sync(ch, nudging, sync.state().synced[ch]) {
                sync.handle(command);
            }
        }
    };
    match drive.motion {
        Motion::Roll { speed } => {
            let_go(deck, sync, &mut scratching);
            deck.set_tempo(speed);
            start(deck);
            if hand.bent {
                sync.handle(SyncCommand::Bend(ch, 1.0));
                hand.bent = false;
            }
        }
        Motion::Synced { bend } => {
            let_go(deck, sync, &mut scratching);
            start(deck);
            let bent = (bend - 1.0).abs() > f64::EPSILON;
            if bent || hand.bent {
                sync.handle(SyncCommand::Bend(ch, bend));
            }
            if bent && !hand.bent {
                sync.handle(SyncCommand::ReleasePhase(ch));
            }
            hand.bent = bent;
        }
        Motion::Handle { delta_s } => {
            if !scratching {
                hand.nudging = deck.is_playing();
                drop(deck.handle(DeckCommand::ScratchStart));
                scratching = true;
            }
            drop(deck.handle(DeckCommand::ScratchMove(delta_s)));
            // No signal: the deck is stopped, as one without a record is,
            // not a playing deck held still (it would keep the lead and a
            // phase against it). `start` plays it once the record rolls.
            if stood_still(speed) && deck.is_playing() {
                drop(deck.handle(DeckCommand::Pause));
            }
        }
        Motion::Free => let_go(deck, sync, &mut scratching),
    }
    hand.scratching = scratching;
}

/// The rolling record plays the deck. Not at the track's end: play there
/// starts the track again from its cue, a jump nobody asked for; the deck
/// waits at its end until the record or the User moves it.
fn start(deck: &mut Deck) {
    if !deck.is_playing() && !deck.at_end() {
        drop(deck.handle(DeckCommand::Play));
    }
}

/// A record sets its deck's speed, so a deck takes SYNC off when a record
/// takes it over (the User may switch it on again to sync a record), and
/// goes back to the default, on, when the record is taken off. Replacing
/// one record by another leaves SYNC as the User has it.
pub(crate) fn sync_on_change(was: bool, now: bool) -> Option<bool> {
    (was != now).then_some(!now)
}

/// The policy holds the speed at zero once the platter has stood still
/// past the grace time.
fn stood_still(speed: f64) -> bool {
    speed.abs() < f64::EPSILON
}

/// What sync hears when the hand lets the record go. Decision 5: the
/// hand's move on a playing record is kept, like a jog nudge. A start from
/// standstill is not one: a synced deck starts on the clock's phase, even when it was held still while playing.
fn let_go_sync(ch: usize, nudging: bool, synced: bool) -> Option<SyncCommand> {
    if nudging {
        Some(SyncCommand::ReleasePhase(ch))
    } else if synced {
        Some(SyncCommand::SetSync(ch, true))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nudge_keeps_its_phase_and_a_start_takes_the_clock() {
        assert_eq!(
            let_go_sync(2, true, true),
            Some(SyncCommand::ReleasePhase(2))
        );
        assert_eq!(
            let_go_sync(2, false, true),
            Some(SyncCommand::SetSync(2, true))
        );
        assert_eq!(let_go_sync(2, false, false), None, "sync off stays off");
        assert_eq!(sync_on_change(false, true), Some(false));
        assert_eq!(sync_on_change(true, false), Some(true));
        assert_eq!(sync_on_change(true, true), None, "a new record keeps SYNC");
        assert_eq!(sync_on_change(false, false), None);
        assert!(stood_still(0.0) && !stood_still(0.02));
    }
}
