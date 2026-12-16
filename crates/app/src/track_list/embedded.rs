//! A recording's track list as its own file carries it, for other players:
//! chapters (MP3) or markers (WAV), and plain text. Fades itself reads the
//! list beside the recording ([`super::file`]), which also says when each
//! track went out.

use fades_mp3::Chapter;

use super::{ListedTrack, TrackList, text};

/// Tracks that came in closer together than this share a chapter.
const APART_S: f64 = 1.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Embedded {
    pub chapters: Vec<Chapter>,
    /// A line per track, as [`text`] writes it.
    pub text: String,
}

impl Embedded {
    pub fn of(list: &TrackList) -> Self {
        let tracks: Vec<ListedTrack> = list.tracks.iter().map(on_one_line).collect();
        Self {
            chapters: chapters(&tracks, list.length_s),
            text: text(&tracks),
        }
    }
}

/// The track with its names free of line ends and other control characters.
fn on_one_line(track: &ListedTrack) -> ListedTrack {
    let plain = |s: &str| s.replace(char::is_control, " ");
    ListedTrack {
        artist: plain(&track.artist),
        title: plain(&track.title),
        ..track.clone()
    }
}

/// The chapters of a file `length_s` long: each starts when its track came
/// in and lasts until the next one does, whether the track before still
/// plays or stopped earlier, so that no two overlap. `tracks` are in the
/// order they came in.
fn chapters(tracks: &[ListedTrack], length_s: f64) -> Vec<Chapter> {
    let mut out: Vec<Chapter> = Vec::new();
    for track in tracks.iter().filter(|t| t.in_s < length_s) {
        let start_s = track.in_s.max(0.0);
        match out.last_mut() {
            Some(last) if start_s - last.start_s < APART_S => {
                last.name = format!("{} / {}", last.name, track.name());
                continue;
            }
            Some(last) => last.end_s = start_s,
            None => {}
        }
        out.push(Chapter {
            start_s,
            end_s: length_s,
            name: track.name(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(title: &str, in_s: f64, out_s: f64) -> ListedTrack {
        ListedTrack {
            title: title.into(),
            in_s,
            out_s,
            ..ListedTrack::default()
        }
    }

    fn of(tracks: Vec<ListedTrack>, length_s: f64) -> Vec<(String, f64, f64)> {
        let list = TrackList { length_s, tracks };
        let chapters = Embedded::of(&list).chapters.into_iter();
        chapters.map(|c| (c.name, c.start_s, c.end_s)).collect()
    }

    #[test]
    fn a_chapter_lasts_until_the_next_track_comes_in() {
        let tracks = vec![
            listed("One", 5.0, 100.0),
            // Comes in while One plays, leaves before Three.
            listed("Two", 80.0, 150.0),
            listed("Three", 170.0, 200.0),
        ];
        assert_eq!(
            of(tracks, 300.0),
            [
                ("One".to_owned(), 5.0, 80.0),
                ("Two".to_owned(), 80.0, 170.0),
                ("Three".to_owned(), 170.0, 300.0)
            ]
        );
    }

    #[test]
    fn tracks_that_came_in_together_share_a_chapter() {
        // Both playing already when the file starts.
        let tracks = vec![
            listed("One", 0.0, 10.0),
            listed("Two", 0.0, 60.0),
            listed("Three", 0.9, 60.0),
            listed("Four", 1.0, 60.0),
        ];
        assert_eq!(
            of(tracks, 60.0),
            [
                ("One / Two / Three".to_owned(), 0.0, 1.0),
                ("Four".to_owned(), 1.0, 60.0)
            ]
        );
    }

    #[test]
    fn no_tracks_make_no_chapters_and_no_text() {
        let list = TrackList {
            length_s: 60.0,
            tracks: Vec::new(),
        };
        assert_eq!(Embedded::of(&list), Embedded::default());
        // Nor does one that comes in at the very end.
        assert_eq!(of(vec![listed("One", 60.0, 60.0)], 60.0), []);
    }

    #[test]
    fn a_name_stays_on_its_line() {
        let list = TrackList {
            length_s: 60.0,
            tracks: vec![listed("One\nand\0more", 61.0, 70.0)],
        };
        assert_eq!(Embedded::of(&list).text, "1:01 One and more");
    }
}
