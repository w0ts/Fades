//! The track list of a recording: which tracks were in the master out, from
//! when to when. An audio recording keeps its own beside it ([`file`],
//! written by the recorder as it records); a recorded set's is worked out
//! from the moves it holds ([`of_set`]). [`heard`] is the one rule for both.

pub mod embedded;
pub mod file;
pub mod heard;
mod of_set;

pub use of_set::of_set;

use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use crate::set_file::TrackEntry;
use heard::{HEARD_S, Span};

/// One track's time in the master out, in seconds from the recording's
/// start.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListedTrack {
    /// The track's identity, as a set's `TrackEntry` has it; `None` for a
    /// guest's track and a file outside the library.
    pub uid: Option<String>,
    pub artist: String,
    pub title: String,
    /// The track's own length.
    pub length_s: f64,
    pub deck: usize,
    pub in_s: f64,
    pub out_s: f64,
}

impl ListedTrack {
    pub fn new<T>(span: &Span<T>, entry: &TrackEntry) -> Self {
        Self {
            uid: entry.uid.clone(),
            artist: entry.artist.clone(),
            title: entry.title.clone(),
            length_s: entry.length_s,
            deck: span.deck,
            in_s: span.in_s,
            out_s: span.out_s,
        }
    }

    /// `Artist - Title`, as much of it as is known.
    pub fn name(&self) -> String {
        match (self.artist.is_empty(), self.title.is_empty()) {
            (_, true) => tr("Unknown track").to_owned(),
            (true, false) => self.title.clone(),
            (false, false) => format!("{} - {}", self.artist, self.title),
        }
    }
}

/// A recording's track list: its length and its tracks, in the order they
/// came in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackList {
    pub length_s: f64,
    pub tracks: Vec<ListedTrack>,
}

/// The list of the part of a recording from `from_s` to `to_s`, its times
/// counted from the part's start. A track still in ends with the part. Of
/// one cut by the part's ends less than `HEARD_S` is left out: a split at a
/// transition does not list the track just leaving.
pub fn part(tracks: &[ListedTrack], from_s: f64, to_s: f64) -> TrackList {
    let tracks = tracks.iter().filter_map(|t| {
        let (in_s, out_s) = (t.in_s.max(from_s), t.out_s.min(to_s));
        let whole = in_s <= t.in_s && out_s >= t.out_s;
        (whole || out_s - in_s >= HEARD_S).then(|| ListedTrack {
            in_s: in_s - from_s,
            out_s: out_s - from_s,
            ..t.clone()
        })
    });
    TrackList {
        length_s: to_s - from_s,
        tracks: tracks.collect(),
    }
}

/// Seconds as m:ss, with the hours in front from the first hour on.
pub fn time_text(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    }
}

/// The list as plain text, a line per track: when it came in and its name.
pub fn text(tracks: &[ListedTrack]) -> String {
    let lines = tracks
        .iter()
        .map(|t| format!("{} {}", time_text(t.in_s), t.name()));
    lines.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(title: &str, in_s: f64, out_s: f64) -> ListedTrack {
        ListedTrack {
            artist: "Ann".into(),
            title: title.into(),
            in_s,
            out_s,
            ..ListedTrack::default()
        }
    }

    fn times(list: &TrackList) -> Vec<(&str, f64, f64)> {
        let tracks = list.tracks.iter();
        tracks
            .map(|t| (t.title.as_str(), t.in_s, t.out_s))
            .collect()
    }

    #[test]
    fn each_part_of_a_split_recording_lists_its_own_tracks() {
        let all = [
            listed("One", 0.0, 100.0),
            listed("Two", 80.0, 201.0),
            listed("Three", 190.0, f64::INFINITY),
        ];
        let first = part(&all, 0.0, 90.0);
        assert_eq!(first.length_s, 90.0);
        assert_eq!(times(&first), [("One", 0.0, 90.0), ("Two", 80.0, 90.0)]);
        // Two leaves a second into the last part: not listed there.
        let last = part(&all, 200.0, 260.0);
        assert_eq!(times(&last), [("Three", 0.0, 60.0)]);
        let middle = part(&all, 90.0, 200.0);
        assert_eq!(
            times(&middle),
            [
                ("One", 0.0, 10.0),
                ("Two", 0.0, 110.0),
                ("Three", 100.0, 110.0)
            ]
        );
    }

    #[test]
    fn times_show_their_hours_only_once_there_are_some() {
        assert_eq!(time_text(-1.0), "0:00");
        assert_eq!(time_text(65.9), "1:05");
        assert_eq!(time_text(3599.0), "59:59");
        assert_eq!(time_text(3661.0), "1:01:01");
    }

    #[test]
    fn the_text_has_a_line_per_track() {
        let unnamed = ListedTrack {
            in_s: 3700.0,
            ..ListedTrack::default()
        };
        let untitled = ListedTrack {
            artist: String::new(),
            ..listed("Loose file", 75.0, 90.0)
        };
        let tracks = [listed("One", 0.0, 100.0), untitled, unnamed];
        assert_eq!(
            text(&tracks),
            "0:00 Ann - One\n1:15 Loose file\n1:01:40 Unknown track"
        );
    }
}
