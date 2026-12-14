//! The readouts of a deck's header (tempo, times, the next cue)
//! and which of them show: the rules, without drawing.

use serde::{Deserialize, Serialize};

/// A readout of the deck's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readout {
    /// The tempo the deck plays at, in BPM.
    Tempo,
    /// The tempo fader's change, in %.
    Pitch,
    /// The track's own tempo.
    TrackBpm,
    TimeLeft,
    TimeElapsed,
    /// Bars (and time) to the next cue, or to the track's end.
    NextCue,
}

impl Readout {
    pub const ALL: [Self; 6] = [
        Self::Tempo,
        Self::Pitch,
        Self::TrackBpm,
        Self::TimeLeft,
        Self::TimeElapsed,
        Self::NextCue,
    ];
    /// The two columns of the header, in the order they stack.
    pub const TEMPO_COLUMN: [Self; 3] = [Self::Tempo, Self::Pitch, Self::TrackBpm];
    pub const TIME_COLUMN: [Self; 3] = [Self::TimeLeft, Self::TimeElapsed, Self::NextCue];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tempo => "Tempo (BPM)",
            Self::Pitch => "Pitch %",
            Self::TrackBpm => "Track BPM",
            Self::TimeLeft => "Time left",
            Self::TimeElapsed => "Time elapsed",
            Self::NextCue => "Next hotcue",
        }
    }
}

/// When the header's readouts warn in red, as the preferences set it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Warnings {
    /// The seconds left from which the time left flashes red; 0 never.
    pub end_s: f64,
    /// The bars to the next cue (or the track's end) from which their
    /// readout shows red; 0 never.
    pub section_bars: u32,
}

impl Default for Warnings {
    fn default() -> Self {
        Self {
            end_s: crate::track_end::DEFAULT_WARNING_S,
            section_bars: crate::next_cue::DEFAULT_WARNING_BARS,
        }
    }
}

/// Which readouts the header shows. A missing field keeps its default;
/// the switches of removed readouts (`beats_to_end`, `key`) in earlier
/// files are left unread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools, reason = "one switch per readout")]
pub struct Readouts {
    pub tempo: bool,
    pub pitch: bool,
    pub track_bpm: bool,
    pub time_left: bool,
    pub time_elapsed: bool,
    pub next_cue: bool,
}

impl Default for Readouts {
    /// What the header showed before it had a choice.
    fn default() -> Self {
        Self {
            tempo: true,
            pitch: true,
            track_bpm: true,
            time_left: true,
            time_elapsed: false,
            next_cue: true,
        }
    }
}

impl Readouts {
    pub fn shows(self, readout: Readout) -> bool {
        match readout {
            Readout::Tempo => self.tempo,
            Readout::Pitch => self.pitch,
            Readout::TrackBpm => self.track_bpm,
            Readout::TimeLeft => self.time_left,
            Readout::TimeElapsed => self.time_elapsed,
            Readout::NextCue => self.next_cue,
        }
    }

    #[must_use]
    pub fn with(self, readout: Readout, on: bool) -> Self {
        let mut r = self;
        let field = match readout {
            Readout::Tempo => &mut r.tempo,
            Readout::Pitch => &mut r.pitch,
            Readout::TrackBpm => &mut r.track_bpm,
            Readout::TimeLeft => &mut r.time_left,
            Readout::TimeElapsed => &mut r.time_elapsed,
            Readout::NextCue => &mut r.next_cue,
        };
        *field = on;
        r
    }

    /// The readouts of `column` that show, at most `lines` of them (the
    /// header has room for that many), in the column's order.
    pub fn column(self, column: &[Readout], lines: usize) -> Vec<Readout> {
        column
            .iter()
            .copied()
            .filter(|&r| self.shows(r))
            .take(lines)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_readout_is_in_one_column_and_switches_alone() {
        for readout in Readout::ALL {
            let columns = Readout::TEMPO_COLUMN
                .iter()
                .chain(&Readout::TIME_COLUMN)
                .filter(|&&r| r == readout)
                .count();
            assert_eq!(columns, 1, "{readout:?}");
            let all = Readouts::default();
            let flipped = all.with(readout, !all.shows(readout));
            for other in Readout::ALL {
                assert_eq!(
                    flipped.shows(other) != all.shows(other),
                    other == readout,
                    "{readout:?} {other:?}"
                );
            }
        }
    }

    #[test]
    fn a_column_shows_its_switched_on_readouts_in_order_up_to_its_room() {
        let r = Readouts::default();
        assert_eq!(
            r.column(&Readout::TIME_COLUMN, 3),
            [Readout::TimeLeft, Readout::NextCue],
            "as before there was a choice"
        );
        assert_eq!(r.column(&Readout::TIME_COLUMN, 1), [Readout::TimeLeft]);
        let r = r
            .with(Readout::TimeLeft, false)
            .with(Readout::TimeElapsed, true);
        assert_eq!(
            r.column(&Readout::TIME_COLUMN, 3),
            [Readout::TimeElapsed, Readout::NextCue]
        );
        assert_eq!(r.column(&Readout::TIME_COLUMN, 1), [Readout::TimeElapsed]);
        let none = Readout::ALL
            .into_iter()
            .fold(r, |r, readout| r.with(readout, false));
        assert_eq!(none.column(&Readout::TEMPO_COLUMN, 3), []);
    }

    #[test]
    fn readouts_saved_without_a_field_keep_its_default() {
        let r: Readouts = serde_json::from_str(r#"{"pitch": false}"#).unwrap();
        assert_eq!(r, Readouts::default().with(Readout::Pitch, false));
    }

    #[test]
    fn readouts_saved_with_removed_switches_still_load() {
        let saved = r#"{"tempo": false, "time_elapsed": true, "beats_to_end": true, "key": false}"#;
        let r: Readouts = serde_json::from_str(saved).unwrap();
        let kept = Readouts::default()
            .with(Readout::Tempo, false)
            .with(Readout::TimeElapsed, true);
        assert_eq!(r, kept);
    }
}
