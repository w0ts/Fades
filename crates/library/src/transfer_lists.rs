//! The two playlists that remember transfers between devices: exactly one
//! "Received" and one "Sent", made on first use and reused after. Each
//! entry carries a one-line comment about who, when and where (the entry's
//! comment in the playlist, never the track's tags or the audio file).
//!
//! The formatting and the merge rules are pure functions; the library
//! methods only apply them.

use crate::clock::LocalTime;
use crate::playlist_notes::COMMENT_MAX_CHARS;
use crate::{Library, NodeKind, Result};

/// The name of the one playlist of received tracks.
pub const RECEIVED_LIST: &str = "Received";
/// The name of the one playlist of sent tracks.
pub const SENT_LIST: &str = "Sent";
/// The name the playlist made for one "Share…" of tracks had, with " (2)"…
/// after it when the name was taken. These are merged into [`SENT_LIST`].
pub const OLD_SENT_LIST: &str = "Sent tracks";
/// Most transfer lines one comment keeps (the oldest go first).
pub const MAX_LINES: usize = 20;

const SEPARATOR: &str = " | ";
const RECEIVED_PREFIX: &str = "Received from ";
const SENT_PREFIX: &str = "Sent to ";

/// Which way a transfer went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Received,
    Sent,
}

impl Direction {
    #[must_use]
    pub fn list_name(self) -> &'static str {
        match self {
            Self::Received => RECEIVED_LIST,
            Self::Sent => SENT_LIST,
        }
    }
}

/// "Received from Sam · 2026-12-09 14:32 · Wi-Fi": who (the other device's
/// name), when (local), where (the way it travelled).
#[must_use]
pub fn info_line(direction: Direction, device: &str, at: LocalTime, place: &str) -> String {
    let prefix = match direction {
        Direction::Received => RECEIVED_PREFIX,
        Direction::Sent => SENT_PREFIX,
    };
    let word = |text: &str| text.replace(SEPARATOR, " ").trim().to_owned();
    let device = match word(device).as_str() {
        "" => "someone".to_owned(),
        name => name.to_owned(),
    };
    format!(
        "{prefix}{device} · {:04}-{:02}-{:02} {:02}:{:02} · {}",
        at.year,
        at.month,
        at.day,
        at.seconds / 3600,
        at.seconds / 60 % 60,
        word(place)
    )
}

fn is_info(segment: &str) -> bool {
    segment.starts_with(RECEIVED_PREFIX) || segment.starts_with(SENT_PREFIX)
}

/// The comment after a transfer: the old comment (a comment of the user
/// first, earlier transfer lines after it) with `line` added at the end.
/// At most [`MAX_LINES`] transfer lines and [`COMMENT_MAX_CHARS`]
/// characters stay; the oldest transfer lines go first, the user's own text
/// is kept while any transfer line is left to drop.
#[must_use]
pub fn append_info(existing: &str, line: &str) -> String {
    let mut segments: Vec<&str> = existing
        .split(SEPARATOR)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    segments.push(line);
    let joined = |s: &[&str]| s.join(SEPARATOR);
    while segments.iter().filter(|s| is_info(s)).count() > MAX_LINES {
        if let Some(at) = segments.iter().position(|s| is_info(s)) {
            segments.remove(at);
        }
    }
    while joined(&segments).chars().count() > COMMENT_MAX_CHARS && segments.len() > 1 {
        // The new line is the last one: it is never the one dropped.
        let last = segments.len() - 1;
        let at = segments[..last]
            .iter()
            .position(|s| is_info(s))
            .unwrap_or(0);
        segments.remove(at);
    }
    joined(&segments)
}

/// Whether `name` is one a "Share…" of tracks gave its playlist before the
/// single "Sent" list: "Sent tracks" or "Sent tracks (N)".
#[must_use]
pub fn is_old_sent_name(name: &str) -> bool {
    match name.strip_prefix(OLD_SENT_LIST) {
        Some("") => true,
        Some(rest) => rest
            .strip_prefix(" (")
            .and_then(|r| r.strip_suffix(')'))
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())),
        None => false,
    }
}

impl Library {
    /// The top-level playlist of this direction: found, or made.
    ///
    /// # Errors
    /// The database fails.
    pub fn transfer_list(&mut self, direction: Direction) -> Result<i64> {
        let name = direction.list_name();
        let found = self
            .nodes()?
            .into_iter()
            .find(|n| n.parent.is_none() && n.kind == NodeKind::Playlist && n.name == name);
        match found {
            Some(n) => Ok(n.id),
            None => self.create_node(None, NodeKind::Playlist, name, None),
        }
    }

    /// Notes a transfer of `tracks`: each is in the list of this direction
    /// once (a track already there keeps its entry) and its entry's comment
    /// gets `info` added. Returns the playlist's id.
    ///
    /// # Errors
    /// The database fails.
    pub fn record_transfer(
        &mut self,
        direction: Direction,
        tracks: &[i64],
        info: &str,
    ) -> Result<i64> {
        let list = self.transfer_list(direction)?;
        let present = self.node_tracks(list)?;
        let mut fresh: Vec<i64> = Vec::new();
        for &track in tracks {
            if !present.contains(&track) && !fresh.contains(&track) {
                fresh.push(track);
            }
        }
        self.add_to_playlist(list, &fresh)?;
        let order = self.node_tracks(list)?;
        let mut comments = self.entry_comments(list)?;
        comments.resize(order.len(), String::new());
        for (index, track) in order.iter().enumerate() {
            if tracks.contains(track) {
                let text = append_info(&comments[index], info);
                if text != comments[index] {
                    self.set_entry_comment(list, index, &text)?;
                }
            }
        }
        Ok(list)
    }

    /// Merges the playlists a "Share…" of tracks made one by one ("Sent
    /// tracks", "Sent tracks (2)"…) into "Sent". Their tracks are added
    /// there; a list is removed only when nothing in it is the user's own
    /// writing (no entry comment, no note), so nothing is lost. Returns how
    /// many lists were removed. Files on disk are not touched.
    ///
    /// # Errors
    /// The database fails.
    pub fn merge_old_sent_lists(&mut self) -> Result<usize> {
        let old: Vec<i64> = self
            .nodes()?
            .into_iter()
            .filter(|n| {
                n.parent.is_none() && n.kind == NodeKind::Playlist && is_old_sent_name(&n.name)
            })
            .map(|n| n.id)
            .collect();
        if old.is_empty() {
            return Ok(0);
        }
        let notes = self.playlist_notes()?;
        let sent = self.transfer_list(Direction::Sent)?;
        let mut removed = 0;
        for id in old {
            let tracks = self.node_tracks(id)?;
            let present = self.node_tracks(sent)?;
            let fresh: Vec<i64> = tracks
                .iter()
                .copied()
                .filter(|t| !present.contains(t))
                .collect();
            self.add_to_playlist(sent, &fresh)?;
            let written =
                self.entry_comments(id)?.iter().any(|c| !c.is_empty()) || notes.contains_key(&id);
            if !written {
                self.delete_node(id)?;
                removed += 1;
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn at(seconds: u32) -> LocalTime {
        LocalTime {
            year: 2026,
            month: 12,
            day: 9,
            seconds,
        }
    }

    fn tracks(lib: &mut Library, n: usize) -> Vec<i64> {
        (0..n)
            .map(|i| lib.add_file(Path::new(&format!("/m/{i}.mp3"))).unwrap())
            .collect()
    }

    #[test]
    fn the_line_says_who_when_and_where() {
        let line = info_line(Direction::Received, "Sam", at(14 * 3600 + 32 * 60), "Wi-Fi");
        assert_eq!(line, "Received from Sam · 2026-12-09 14:32 · Wi-Fi");
        let sent = info_line(Direction::Sent, " Sam | x ", at(60), "Wi-Fi");
        assert_eq!(sent, "Sent to Sam x · 2026-12-09 00:01 · Wi-Fi");
        assert!(info_line(Direction::Sent, "  ", at(0), "Wi-Fi").starts_with("Sent to someone"));
    }

    #[test]
    fn a_new_line_goes_after_the_users_own_text_and_earlier_lines() {
        assert_eq!(append_info("", "Sent to A · x"), "Sent to A · x");
        assert_eq!(
            append_info("great opener", "Sent to A · x"),
            "great opener | Sent to A · x"
        );
        assert_eq!(
            append_info("Sent to A · 1", "Sent to A · 2"),
            "Sent to A · 1 | Sent to A · 2"
        );
    }

    #[test]
    fn only_the_newest_twenty_lines_stay() {
        let mut text = String::from("mine");
        for i in 0..25 {
            text = append_info(&text, &format!("Sent to A · {i:02}"));
        }
        let parts: Vec<&str> = text.split(SEPARATOR).collect();
        assert_eq!(parts.len(), 21, "the user's text and 20 lines");
        assert_eq!(parts[0], "mine");
        assert_eq!(parts[1], "Sent to A · 05");
        assert_eq!(parts[20], "Sent to A · 24");
    }

    #[test]
    fn the_comment_never_passes_its_character_limit_and_keeps_the_new_line() {
        let long = "Received from A very long device name · 2026-12-09 14:32 · Wi-Fi";
        let mut text = String::new();
        for _ in 0..12 {
            text = append_info(&text, long);
            assert!(text.chars().count() <= COMMENT_MAX_CHARS);
            assert!(text.ends_with(long));
        }
    }

    #[test]
    fn old_names_are_told_from_the_users_own() {
        assert!(is_old_sent_name("Sent tracks"));
        assert!(is_old_sent_name("Sent tracks (2)"));
        assert!(!is_old_sent_name("Sent tracks (x)"));
        assert!(!is_old_sent_name("Sent tracks ()"));
        assert!(!is_old_sent_name("Sent tracks for Sam"));
        assert!(!is_old_sent_name("Sent"));
    }

    #[test]
    fn one_list_per_direction_is_made_once_and_tracks_are_not_doubled() {
        let mut lib = Library::open_in_memory().unwrap();
        let t = tracks(&mut lib, 3);
        let first = lib
            .record_transfer(Direction::Received, &t[..2], "Received from A")
            .unwrap();
        let again = lib
            .record_transfer(Direction::Received, &t[1..], "Received from B")
            .unwrap();
        assert_eq!(first, again);
        assert_eq!(lib.node_tracks(first).unwrap(), t);
        assert_eq!(
            lib.entry_comments(first).unwrap(),
            [
                "Received from A",
                "Received from A | Received from B",
                "Received from B"
            ]
        );
        let sent = lib
            .record_transfer(Direction::Sent, &t[..1], "Sent to C")
            .unwrap();
        assert_ne!(sent, first);
        let named = lib
            .nodes()
            .unwrap()
            .iter()
            .filter(|n| n.name == RECEIVED_LIST || n.name == SENT_LIST)
            .count();
        assert_eq!(named, 2);
    }

    #[test]
    fn old_sent_lists_merge_and_go_unless_the_user_wrote_in_them() {
        let mut lib = Library::open_in_memory().unwrap();
        let t = tracks(&mut lib, 3);
        let a = lib.create_playlist_named(None, OLD_SENT_LIST).unwrap();
        let b = lib.create_playlist_named(None, OLD_SENT_LIST).unwrap();
        let kept = lib.create_playlist_named(None, OLD_SENT_LIST).unwrap();
        lib.add_to_playlist(a, &t[..2]).unwrap();
        lib.add_to_playlist(b, &t[1..2]).unwrap();
        lib.add_to_playlist(kept, &t[2..]).unwrap();
        lib.set_entry_comment(kept, 0, "for Sam's set").unwrap();
        assert_eq!(lib.merge_old_sent_lists().unwrap(), 2);
        let names: Vec<String> = lib.nodes().unwrap().into_iter().map(|n| n.name).collect();
        assert_eq!(names.iter().filter(|n| *n == SENT_LIST).count(), 1);
        assert!(names.contains(&"Sent tracks (3)".to_owned()));
        let sent = lib.transfer_list(Direction::Sent).unwrap();
        assert_eq!(lib.node_tracks(sent).unwrap(), [t[0], t[1], t[2]]);
        assert_eq!(
            lib.merge_old_sent_lists().unwrap(),
            0,
            "a second run changes nothing"
        );
    }
}
