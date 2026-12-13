//! The readouts of a deck's header (tempo, times, the next cue, the key)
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
    /// Beats left to the end of the track (its time without a grid).
    BeatsToEnd,
    /// Bars (and time) to the next cue.
    NextCue,
    Key,
}

impl Readout {
    pub const ALL: [Self; 8] = [
        Self::Tempo,
        Self::Pitch,
        Self::TrackBpm,
        Self::TimeLeft,
        Self::TimeElapsed,
        Self::BeatsToEnd,
        Self::NextCue,
        Self::Key,
    ];
    /// The two columns of the header, in the order they stack.
    pub const TEMPO_COLUMN: [Self; 3] = [Self::Tempo, Self::Pitch, Self::TrackBpm];
    pub const TIME_COLUMN: [Self; 5] = [
        Self::TimeLeft,
        Self::TimeElapsed,
        Self::BeatsToEnd,
        Self::NextCue,
        Self::Key,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tempo => "Tempo (BPM)",
            Self::Pitch => "Pitch %",
            Self::TrackBpm => "Track BPM",
            Self::TimeLeft => "Time left",
            Self::TimeElapsed => "Time elapsed",
            Self::BeatsToEnd => "Beats to the end",
            Self::NextCue => "Next hotcue",
            Self::Key => "Key",
        }
    }
}

/// Which readouts the header shows. A missing field keeps its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools, reason = "one switch per readout")]
pub struct Readouts {
    pub tempo: bool,
    pub pitch: bool,
    pub track_bpm: bool,
    pub time_left: bool,
    pub time_elapsed: bool,
    pub beats_to_end: bool,
    pub next_cue: bool,
    pub key: bool,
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
            beats_to_end: false,
            next_cue: true,
            key: true,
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
            Readout::BeatsToEnd => self.beats_to_end,
            Readout::NextCue => self.next_cue,
            Readout::Key => self.key,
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
            Readout::BeatsToEnd => &mut r.beats_to_end,
            Readout::NextCue => &mut r.next_cue,
            Readout::Key => &mut r.key,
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
            [Readout::TimeLeft, Readout::NextCue, Readout::Key],
            "as before there was a choice"
        );
        let r = r
            .with(Readout::TimeLeft, false)
            .with(Readout::BeatsToEnd, true);
        assert_eq!(
            r.column(&Readout::TIME_COLUMN, 3),
            [Readout::BeatsToEnd, Readout::NextCue, Readout::Key]
        );
        assert_eq!(r.column(&Readout::TIME_COLUMN, 1), [Readout::BeatsToEnd]);
        let none = Readout::ALL
            .into_iter()
            .fold(r, |r, readout| r.with(readout, false));
        assert_eq!(none.column(&Readout::TEMPO_COLUMN, 3), []);
    }

    #[test]
    fn readouts_saved_without_a_field_keep_its_default() {
        let r: Readouts = serde_json::from_str(r#"{"key": false}"#).unwrap();
        assert_eq!(r, Readouts::default().with(Readout::Key, false));
    }
}
