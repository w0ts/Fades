//! An Overbridge deck as the tempo master. The box cannot be steered from
//! itself while Fades plays it: the deck holds the tempo. While another
//! deck leads, or none does, the deck follows the clock: its tempo is the
//! clock's and the channel's tempo fader rests at 0. Made master (by hand,
//! or by the auto master when the box keeps playing and no other deck can
//! lead), its tempo is the clock's tempo it took over, moved by the
//! channel's tempo fader, and the clock follows it. Its bars start on the
//! clock's beat 0, where the box starts its patterns.
//!
//! Whether the box runs: while its deck plays, unless another deck is the
//! master and has stopped (the clock then stands) and the box does not keep
//! playing. Real-time safe.

use fades_sync::{DEFAULT_CLOCK_BPM, Lead, LeadKind, MAX_CLOCK_BPM, MIN_CLOCK_BPM, SyncState};

/// Quarter notes in a bar of the master clock.
pub const BAR_BEATS: f64 = 4.0;
/// Two beats this near are the same place.
const SAME: f64 = 1e-6;

/// The first bar line at or after `beat`.
pub fn next_bar(beat: f64) -> f64 {
    ((beat - SAME) / BAR_BEATS).ceil() * BAR_BEATS
}

/// Where a leading box is at the start of the next block: `seconds` on at
/// `bpm` while it plays; stopped, on the next bar line, so that its start
/// begins a bar at once instead of waiting for one.
pub fn lead_beat(beat: f64, bpm: f64, playing: bool, seconds: f64) -> f64 {
    if playing {
        beat + seconds * bpm / 60.0
    } else {
        next_bar(beat)
    }
}

/// What the box does when the other decks stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OthersStop {
    /// It stops while the master deck is stopped, and starts with it.
    #[default]
    Stop,
    /// It runs on, and its deck becomes the master when no other deck can
    /// lead.
    KeepPlaying,
}

impl OthersStop {
    pub fn of(keep_playing: bool) -> Self {
        if keep_playing {
            Self::KeepPlaying
        } else {
            Self::Stop
        }
    }
}

/// Whether the box runs: its deck plays, and the clock moves or the box
/// keeps playing when the others stop (`master_stopped`: another deck is
/// the master and has stopped, so the clock stands).
pub fn box_runs(playing: bool, others_stop: OthersStop, master_stopped: bool) -> bool {
    playing && (others_stop == OthersStop::KeepPlaying || !master_stopped)
}

/// How the sync engine may make the box master: by itself only when it
/// keeps playing (and then when no other deck can lead), else by hand.
pub fn lead_kind(others_stop: OthersStop) -> LeadKind {
    LeadKind::Box {
        auto: others_stop == OthersStop::KeepPlaying,
    }
}

/// The deck's own clock: where it is, and the tempo its fader moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leading {
    /// The clock's beat after the last step (the start of this block).
    beat: f64,
    /// The tempo at the fader's rest: the clock's while it follows.
    base_bpm: f64,
}

impl Default for Leading {
    fn default() -> Self {
        Self {
            beat: 0.0,
            base_bpm: DEFAULT_CLOCK_BPM,
        }
    }
}

impl Leading {
    /// What the deck offers the sync engine before a block of `seconds`:
    /// `tempo` is the channel's tempo fader (1 at rest).
    pub fn lead(&self, tempo: f64, playing: bool, others_stop: OthersStop, seconds: f64) -> Lead {
        let tempo = if tempo.is_finite() && tempo > 0.0 {
            tempo
        } else {
            1.0
        };
        let bpm = (self.base_bpm * tempo).clamp(MIN_CLOCK_BPM, MAX_CLOCK_BPM);
        Lead {
            loaded: true,
            playing,
            bpm,
            beat: lead_beat(self.beat, bpm, playing, seconds),
            kind: lead_kind(others_stop),
        }
    }

    /// After the sync step, on channel `ch`: the deck is where the clock
    /// is. Following, its tempo at rest is the clock's and the channel's
    /// fader goes back to rest (the tempo returned); leading, it keeps both.
    pub fn settle(&mut self, clock: &SyncState, ch: usize) -> Option<f64> {
        self.beat = clock.clock_beat;
        if clock.master == Some(ch) {
            return None;
        }
        self.base_bpm = clock.clock_bpm;
        Some(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_line_is_its_own_next_bar() {
        assert_eq!(next_bar(8.0), 8.0);
        assert_eq!(next_bar(8.0 - 1e-9), 8.0);
        assert_eq!(next_bar(8.1), 12.0);
        assert_eq!(next_bar(-0.5), 0.0);
    }

    #[test]
    fn a_playing_lead_moves_on_and_a_stopped_one_waits_on_a_bar_line() {
        assert!((lead_beat(9.0, 120.0, true, 0.5) - 10.0).abs() < 1e-12);
        assert_eq!(lead_beat(9.0, 120.0, false, 0.5), 12.0);
        assert_eq!(lead_beat(12.0, 120.0, false, 0.5), 12.0);
    }

    #[test]
    fn the_box_stops_with_a_stopped_master_unless_it_keeps_playing() {
        let (stop, keep) = (OthersStop::Stop, OthersStop::KeepPlaying);
        assert!(box_runs(true, stop, false), "the clock moves");
        assert!(!box_runs(true, stop, true), "stops with the others");
        assert!(box_runs(true, keep, true), "keeps playing");
        assert!(!box_runs(false, keep, false), "its deck is stopped");
        assert_eq!(OthersStop::of(true), keep);
        assert_eq!(OthersStop::of(false), stop);
        assert_eq!(OthersStop::default(), stop, "as before");
    }

    #[test]
    fn only_a_box_that_keeps_playing_leads_by_itself() {
        assert_eq!(
            lead_kind(OthersStop::KeepPlaying),
            LeadKind::Box { auto: true }
        );
        assert_eq!(lead_kind(OthersStop::Stop), LeadKind::Box { auto: false });
    }

    const KEEP: OthersStop = OthersStop::KeepPlaying;

    fn clock(master: Option<usize>, bpm: f64, beat: f64) -> SyncState {
        SyncState {
            master,
            clock_bpm: bpm,
            clock_beat: beat,
            ..SyncState::default()
        }
    }

    #[test]
    fn following_it_takes_the_clock_s_tempo_and_leading_its_fader_moves_it() {
        let mut l = Leading::default();
        assert_eq!(l.settle(&clock(Some(0), 128.0, 16.0), 2), Some(1.0));
        let lead = l.lead(1.0, true, KEEP, 0.0);
        assert!((lead.bpm - 128.0).abs() < 1e-12, "seamless: the clock's");
        assert!((lead.beat - 16.0).abs() < 1e-12);
        assert_eq!(l.settle(&clock(Some(2), 128.0, 16.0), 2), None, "it leads");
        let lead = l.lead(1.05, true, KEEP, 0.5);
        assert!((lead.bpm - 134.4).abs() < 1e-9, "+5 %");
        assert!((lead.beat - (16.0 + 0.5 * 134.4 / 60.0)).abs() < 1e-9);
        assert!((l.lead(f64::NAN, true, KEEP, 0.0).bpm - 128.0).abs() < 1e-9);
        assert_eq!(l.lead(9.0, true, KEEP, 0.0).bpm, MAX_CLOCK_BPM);
    }
}
