//! What a controller with a two-deck text screen shows: each deck's track
//! name, tempo, tempo change, time left and whether it plays. Every field
//! is a message of its own, sent when it changes.

use std::time::{Duration, Instant};

/// The decks such a screen shows.
pub const DECKS: usize = 2;
const NAME: usize = 12;
/// The time moves all the time: no more often than this.
const TIME_EVERY: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeckText<'a> {
    pub name: &'a str,
    pub bpm: f64,
    /// The speed: 1 is the track's own.
    pub tempo: f64,
    pub left_s: f64,
    pub playing: bool,
}

/// `value` as `digits` hexadecimal digits, one per byte.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "held in range first; a NaN becomes 0"
)]
fn digits(value: f64, digits: u32) -> Vec<u8> {
    let most = f64::from((1_u32 << (4 * digits)) - 1);
    let whole = value.round().clamp(0.0, most) as u32;
    (0..digits)
        .rev()
        .map(|d| ((whole >> (4 * d)) & 0xF) as u8)
        .collect()
}

/// The first characters of `name`, filled up with spaces; what the screen
/// has no letter for is a question mark.
fn name(name: &str) -> Vec<u8> {
    let letter = |c: char| match u8::try_from(c) {
        Ok(b) if (b' '..=b'~').contains(&b) => b,
        _ => b'?',
    };
    let mut out = vec![NAME as u8];
    out.extend(
        name.chars()
            .map(letter)
            .chain(std::iter::repeat(b' '))
            .take(NAME),
    );
    out
}

/// The tempo change in hundredths of a percent, after its sign.
fn change(tempo: f64) -> Vec<u8> {
    let hundredths = ((tempo - 1.0) * 10_000.0).round();
    let mut out = vec![u8::from(hundredths > 0.0)];
    out.extend(digits(hundredths.abs(), 4));
    out
}

const FIELDS: usize = 5;

/// The fields of one deck, in the order of their numbers (from 1).
fn fields(d: &DeckText) -> [Vec<u8>; FIELDS] {
    [
        digits(d.bpm * 100.0, 6),
        name(d.name),
        vec![if d.playing { 2 } else { 1 }],
        digits(d.left_s * 1000.0, 6),
        change(d.tempo),
    ]
}

const TIME: usize = 3;

/// What the screen shows now.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    shown: [[Vec<u8>; FIELDS]; DECKS],
    timed: Option<Instant>,
}

impl Screen {
    /// The messages that bring the screen to `decks`.
    pub fn update(&mut self, decks: &[DeckText; DECKS], now: Instant) -> Vec<Vec<u8>> {
        let time_due = self
            .timed
            .is_none_or(|at| now.saturating_duration_since(at) >= TIME_EVERY);
        let mut out = Vec::new();
        for (deck, (shown, text)) in (1..).zip(self.shown.iter_mut().zip(decks)) {
            for (i, (old, new)) in shown.iter_mut().zip(fields(text)).enumerate() {
                if *old == new || (i == TIME && !time_due) {
                    continue;
                }
                let mut message = vec![0xF0, 0x00, 0x20, 0x7F, 0x03, deck, i as u8 + 1];
                message.extend(&new);
                message.push(0xF7);
                out.push(message);
                *old = new;
            }
        }
        if time_due {
            self.timed = Some(now);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(name: &str) -> DeckText<'_> {
        DeckText {
            name,
            bpm: 90.01,
            tempo: 1.2858,
            left_s: 219.443,
            playing: true,
        }
    }

    #[test]
    fn each_field_reads_as_the_screen_takes_it() {
        let [bpm, name, playing, left, change] = fields(&deck("04 - Hip Hop Loop"));
        assert_eq!(bpm, [0, 0, 2, 3, 2, 9]);
        assert_eq!(name, b"\x0C04 - Hip Hop");
        assert_eq!(playing, [2]);
        assert_eq!(left, [0, 3, 5, 9, 3, 3]);
        assert_eq!(change, [1, 0, 0xB, 2, 0xA]);
    }

    #[test]
    fn short_and_foreign_names_fill_the_screen() {
        assert_eq!(name("Été"), b"\x0C?t?         ");
        assert_eq!(name(""), b"\x0C            ");
    }

    #[test]
    fn slower_loses_the_sign_and_broken_numbers_are_zero() {
        assert_eq!(change(0.98), [0, 0, 0, 0xC, 8]);
        assert_eq!(change(1.0), [0; 5]);
        assert_eq!(digits(f64::NAN, 6), [0; 6]);
        assert_eq!(digits(1e12, 4), [15; 4], "held at the most it shows");
    }

    #[test]
    fn only_changes_are_sent_and_the_time_not_too_often() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut s = Screen::default();
        let mut decks = [deck("A"), deck("B")];
        assert_eq!(s.update(&decks, start).len(), 2 * FIELDS);
        assert_eq!(s.update(&decks, at(10)), Vec::<Vec<u8>>::new());
        decks[1].left_s = 200.0;
        assert_eq!(s.update(&decks, at(20)), Vec::<Vec<u8>>::new(), "too soon");
        let sent = s.update(&decks, at(50));
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0][..7], [0xF0, 0x00, 0x20, 0x7F, 0x03, 0x02, 0x04]);
        assert!(
            sent.iter()
                .flatten()
                .skip(1)
                .all(|b| *b < 0x80 || *b == 0xF7)
        );
    }
}
