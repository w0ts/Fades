//! The messages for a screen: upper case, 7-bit, at most `MSG_MAX`
//! characters; the newest replaces one nobody has taken.

use super::{Surface, WHY_EVERY_MS};
use crate::live::types::{MSG_MAX, State};

/// The note names, C = 0.
pub(super) const NOTE_NAME: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// `text` as a screen takes it: upper case, a character it cannot show
/// as '?', cut at `MSG_MAX`.
pub fn screen_text(text: &str) -> String {
    text.chars()
        .take(MSG_MAX)
        .map(|c| {
            let c = c.to_ascii_uppercase();
            if c == ' ' || c.is_ascii_graphic() {
                c
            } else {
                '?'
            }
        })
        .collect()
}

impl Surface {
    /// A message to show; replaces one not taken yet.
    pub(super) fn say(&mut self, text: &str) {
        self.message = Some(screen_text(text));
    }

    /// "<what> ON" / "<what> OFF".
    pub(super) fn say_on(&mut self, what: &str, on: bool) {
        self.say(&format!("{what} {}", if on { "ON" } else { "OFF" }));
    }

    /// The message to show now, once.
    pub fn take_message(&mut self) -> Option<String> {
        self.message.take()
    }

    /// A "why not" message may be said now (at most every
    /// `WHY_EVERY_MS`); the clock for the next one starts.
    pub(super) fn why_due(&mut self) -> bool {
        if super::within(self.now_ms, self.why_ms, WHY_EVERY_MS) {
            return false;
        }
        self.why_ms = Some(self.now_ms);
        true
    }

    /// A press that cannot do anything says why: live control is not
    /// there, or the Digitone does not play.
    pub(super) fn say_why_not(&mut self) {
        if !self.why_due() {
            return;
        }
        let text = match self.live {
            State::RemoteOff => "REMOTE CONTROL OFF",
            State::NoLive => "NO LIVE CONTROL",
            State::Live if !self.play_ok => "DN2 HAS NO PLAY",
            _ => "DN2 NOT READY",
        };
        self.say(text);
    }

    pub(super) fn say_key(&mut self) {
        let name = NOTE_NAME[usize::from(self.notes.key % 12)];
        self.say(&format!("KEY {name}"));
    }

    pub(super) fn say_chart_page(&mut self) {
        let first = u32::from(self.palette_page) * 64;
        self.say(&format!("COLOURS {first}-{}", first + 63));
    }

    pub(super) fn say_track(&mut self) {
        self.say(&format!("TRACK {}", u32::from(self.notes.track) + 1));
    }
}
