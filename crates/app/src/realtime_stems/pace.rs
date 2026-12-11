//! Pacing of the realtime separator: it rests while every deck is far
//! enough ahead and a deck plays (the worker's side is
//! `stem_jobs::live::pacing`).

/// How far ahead (seconds of playing time) every deck's stems must be for
/// the separator to rest while a deck plays ([`pace`]). Why 10 s:
/// - Pacing only ever waits when the separation keeps up; a deck that
///   crosses the mark gets the next window as soon as the worker looks again
///   ([`PACE_RECHECK`]) and the window already running ends (up to about
///   0.9 s on the slowest device), then the window itself: 2 s or so, 3 s
///   with a dropout hold (0.3 s) or an ease (0.5 s). The decks cross one at
///   a time, so this is not multiplied by the decks.
/// - The mark is in playing time (the lead over the speed), so at the
///   highest tempo (+100 %) it means 20 s of the track: the deck eats it at
///   the same pace in seconds.
/// - A jump or a newly loaded deck needs one or two windows of its own
///   first; the other decks spend up to that much of their 10 s meanwhile.
/// - It costs no memory: a deck holds (or streams) its whole track's stems
///   anyway, and 10 s of them are about 7 MB (four stereo stems in `i16` at
///   44.1 kHz, 0.7 MB a second).
/// - It is the Performance test's safe buffer too (`SAFE_S`), ten times its
///   least allowed (1 s).
pub const PACE_LEAD_S: f64 = 10.0;

/// How often the paced worker looks again on its own: a deck playing at the
/// highest tempo spends half a second of its track meanwhile. A new deck or
/// a jump wakes it sooner (`LiveShared::wake`).
pub const PACE_RECHECK: std::time::Duration = std::time::Duration::from_millis(250);

/// A move of the playhead larger than this between two looks is a jump (a
/// seek, a hot cue, a loop going back), not playing: at the highest tempo a
/// frame of the screen moves it a few hundredths of a second.
pub const JUMP_S: f64 = 1.0;

/// The ready stems' end and the track's end can differ by the rounding of
/// the model's rate.
const END_SLACK_S: f64 = 0.05;

/// What pacing knows of one deck on a realtime job.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckLead {
    /// Seconds of the track's stems ready, or on their way, from the
    /// playhead on.
    pub lead_s: f64,
    /// How fast the deck moves through the track (0 when it does not play).
    pub speed: f64,
    /// Seconds of the track left from the playhead.
    pub rest_s: f64,
}

impl DeckLead {
    /// Seconds of playing time the ready stems last; a deck that does not
    /// play counts as playing at 1 (it may start any moment); stems to the
    /// end of the track last for ever.
    pub fn ahead_s(self) -> f64 {
        if self.lead_s + END_SLACK_S >= self.rest_s {
            f64::INFINITY
        } else if self.speed > 1e-3 {
            self.lead_s / self.speed
        } else {
            self.lead_s
        }
    }
}

/// What the realtime separator does next, by how far ahead the decks are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// Every deck has [`PACE_LEAD_S`] or more while a deck plays: rest.
    Wait,
    /// A deck is under the mark, but by less than half: the window tops it
    /// up (the rest goes on, as one stretch, for the log).
    TopUp,
    /// Separate: a deck is well under the mark (a new deck, a jump, a
    /// separation that does not keep up), or no deck plays (the audio has
    /// nothing to give way to: a loaded deck gets its lead, and more).
    Run,
}

/// The least of the decks' [`DeckLead::ahead_s`]; `None` without decks.
pub fn least_ahead(leads: &[DeckLead]) -> Option<f64> {
    leads.iter().map(|l| l.ahead_s()).min_by(f64::total_cmp)
}

/// From this many decks with realtime stems (playing or not) it is tight:
/// the separator's load is worth cutting. With fewer it runs back to back,
/// so the tracks finish and are saved soon after they are loaded.
pub const TIGHT_DECKS: usize = 3;

/// The audio counts as strained for this long after it was near its limit
/// (a dropout, or a recent load at the governor's ease level,
/// `governor::NEAR_PERMILLE`): the one-core episodes come in stretches, so
/// one sign keeps the pacing on for a while.
pub const STRAIN_FOR: std::time::Duration = std::time::Duration::from_secs(30);

/// Why pacing may engage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tight {
    /// This many decks have realtime stems.
    Decks(usize),
    /// The audio was near its limit this long ago.
    Audio(std::time::Duration),
}

impl Tight {
    /// In words, for the log.
    pub fn text(self) -> String {
        match self {
            Self::Decks(n) => format!("{n} decks with live stems"),
            Self::Audio(ago) => format!("audio near its limit {:.0} s ago", ago.as_secs_f64()),
        }
    }
}

/// Whether it is tight: `decks` with realtime stems, the audio last near
/// its limit `strained_ago` (`None`: not since the worker began).
pub fn tight(decks: usize, strained_ago: Option<std::time::Duration>) -> Option<Tight> {
    if decks >= TIGHT_DECKS {
        Some(Tight::Decks(decks))
    } else {
        strained_ago
            .filter(|ago| *ago < STRAIN_FOR)
            .map(Tight::Audio)
    }
}

/// The pacing rule: `playing`, a deck plays (any deck of the mix, with
/// realtime stems or not); `leads`, every deck on a realtime job; `tight`,
/// whether pacing may engage at all ([`tight`]): when it is not, the
/// separator runs back to back as it always did.
pub fn pace(playing: bool, leads: &[DeckLead], tight: Option<Tight>) -> Pace {
    match least_ahead(leads) {
        _ if tight.is_none() || !playing => Pace::Run,
        Some(least) if least >= PACE_LEAD_S => Pace::Wait,
        Some(least) if least >= PACE_LEAD_S / 2.0 => Pace::TopUp,
        _ => Pace::Run,
    }
}

/// Whether a deck's playhead jumped from `before_s` to `after_s` (seconds)
/// between two looks ([`JUMP_S`]).
pub fn jumped(before_s: f64, after_s: f64) -> bool {
    (after_s - before_s).abs() > JUMP_S
}

/// Where a playhead is `age_s` after it was at `playhead_s` moving at
/// `speed`: a look that comes late (the screen slow, the app in the
/// background) does not make the deck seem further ahead than it is.
pub fn playhead_now(playhead_s: f64, speed: f64, age_s: f64) -> f64 {
    playhead_s + speed * age_s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(lead_s: f64, speed: f64) -> DeckLead {
        DeckLead {
            lead_s,
            speed,
            rest_s: 300.0,
        }
    }

    /// The rule when it is tight.
    fn paced(playing: bool, leads: &[DeckLead]) -> Pace {
        pace(playing, leads, Some(Tight::Decks(TIGHT_DECKS)))
    }

    use std::time::Duration;
    const SEC: Duration = Duration::from_secs(1);

    #[test]
    fn two_decks_on_a_calm_audio_run_back_to_back_however_far_ahead() {
        let far = [deck(60.0, 1.0), deck(40.0, 1.0)];
        let calm = tight(2, None);
        assert_eq!(calm, None);
        assert_eq!(pace(true, &far, calm), Pace::Run);
        assert_eq!(
            pace(true, &far, tight(2, Some(STRAIN_FOR))),
            Pace::Run,
            "the strain is over"
        );
    }

    #[test]
    fn three_decks_with_live_stems_are_tight_playing_or_not() {
        let far = [deck(60.0, 1.0), deck(40.0, 0.0), deck(12.0, 0.0)];
        assert_eq!(tight(3, None), Some(Tight::Decks(3)));
        assert_eq!(tight(4, Some(SEC)), Some(Tight::Decks(4)), "decks first");
        assert_eq!(pace(true, &far, tight(3, None)), Pace::Wait);
        assert_eq!(Tight::Decks(3).text(), "3 decks with live stems");
    }

    #[test]
    fn a_strained_audio_paces_two_decks_for_thirty_seconds() {
        let far = [deck(60.0, 1.0), deck(40.0, 1.0)];
        let just = tight(2, Some(12 * SEC));
        assert_eq!(just, Some(Tight::Audio(12 * SEC)));
        assert_eq!(pace(true, &far, just), Pace::Wait);
        let last = tight(2, Some(Duration::from_millis(29_999)));
        assert_eq!(pace(true, &far, last), Pace::Wait, "the last moment");
        assert_eq!(tight(2, Some(STRAIN_FOR)), None, "then it expires");
        assert_eq!(STRAIN_FOR, 30 * SEC);
        assert_eq!(
            Tight::Audio(12 * SEC).text(),
            "audio near its limit 12 s ago"
        );
    }

    #[test]
    fn the_separator_rests_while_every_deck_is_far_ahead() {
        assert_eq!(paced(true, &[deck(12.0, 1.0), deck(10.0, 1.0)]), Pace::Wait);
        assert_eq!(
            paced(true, &[deck(12.0, 1.0), deck(9.9, 1.0)]),
            Pace::TopUp,
            "one just under the mark gets a window"
        );
        assert_eq!(
            paced(true, &[deck(30.0, 1.0), deck(4.0, 1.0)]),
            Pace::Run,
            "one well under: no more resting"
        );
        assert_eq!(
            paced(true, &[deck(30.0, 1.0), deck(0.0, 1.0)]),
            Pace::Run,
            "a deck that jumped, or was just loaded, has nothing ahead"
        );
        assert_eq!(paced(true, &[]), Pace::Run, "nothing to judge");
    }

    #[test]
    fn the_mark_is_in_playing_time() {
        assert_eq!(
            paced(true, &[deck(18.0, 2.0)]),
            Pace::TopUp,
            "18 s at double speed last 9 s"
        );
        assert_eq!(paced(true, &[deck(20.0, 2.0)]), Pace::Wait);
        assert_eq!(paced(true, &[deck(6.0, 0.5)]), Pace::Wait, "6 s last 12 s");
        assert!((deck(18.0, 2.0).ahead_s() - 9.0).abs() < 1e-9);
    }

    #[test]
    fn a_deck_that_does_not_play_needs_its_lead_as_if_it_played() {
        assert_eq!(
            paced(true, &[deck(30.0, 1.0), deck(0.0, 0.0)]),
            Pace::Run,
            "a cued deck gets stems while another plays"
        );
        assert_eq!(paced(true, &[deck(30.0, 1.0), deck(10.0, 0.0)]), Pace::Wait);
    }

    #[test]
    fn without_a_deck_playing_the_separator_never_rests() {
        assert_eq!(
            paced(false, &[deck(0.0, 0.0)]),
            Pace::Run,
            "idle but alone: it gets a lead"
        );
        assert_eq!(
            paced(false, &[deck(60.0, 0.0)]),
            Pace::Run,
            "and the rest of the track"
        );
    }

    #[test]
    fn stems_to_the_end_of_the_track_are_far_enough() {
        let near_end = DeckLead {
            lead_s: 4.0,
            speed: 1.0,
            rest_s: 4.0,
        };
        assert_eq!(near_end.ahead_s(), f64::INFINITY);
        assert_eq!(paced(true, &[near_end, deck(11.0, 1.0)]), Pace::Wait);
        let short_of_it = DeckLead {
            rest_s: 5.0,
            ..near_end
        };
        assert_eq!(paced(true, &[short_of_it]), Pace::Run);
        assert_eq!(
            least_ahead(&[short_of_it, near_end]),
            Some(4.0),
            "the deck nearest its edge"
        );
        assert_eq!(least_ahead(&[]), None);
    }

    #[test]
    fn a_jump_is_a_move_no_playing_makes_between_two_looks() {
        assert!(!jumped(10.0, 10.05), "a frame at the highest tempo");
        assert!(!jumped(10.0, 10.0));
        assert!(jumped(10.0, 40.0), "a seek forward");
        assert!(jumped(40.0, 32.0), "a loop going back");
    }

    #[test]
    fn a_late_look_moves_the_playhead_on_at_its_speed() {
        assert!((playhead_now(10.0, 1.0, 0.5) - 10.5).abs() < 1e-9);
        assert!((playhead_now(10.0, 2.0, 0.5) - 11.0).abs() < 1e-9);
        assert!((playhead_now(10.0, 0.0, 9.0) - 10.0).abs() < 1e-9, "paused");
    }
}
