//! Which of an FM-1's sources goes to which stem of the deck: its three
//! tracks, its ten drum lanes and its three effect returns, down to the deck's
//! four stems: a channel each over USB, or a stereo pair each on a box that
//! sends eight. Kept with the box's settings; the FM-1
//! mixes it (`fm1_setup` sends it the masks).

use std::collections::BTreeMap;

/// The sources the User routes.
pub const SOURCES: usize = 16;
const TRACKS: usize = 3;
#[cfg(any(target_os = "macos", windows, test))]
const LANES: usize = 10;
/// The FM-1's own list of sources: its main, the tracks, the drums, the
/// drum bus, the drum lanes, the returns.
#[cfg(any(target_os = "macos", windows, test))]
pub const MASKS: usize = 19;
#[cfg(any(target_os = "macos", windows, test))]
const DRUMS: usize = 4;
#[cfg(any(target_os = "macos", windows, test))]
const DRUM_BUS: usize = 5;
#[cfg(any(target_os = "macos", windows, test))]
const FIRST_LANE: usize = 6;
#[cfg(any(target_os = "macos", windows, test))]
const FIRST_RETURN: usize = FIRST_LANE + LANES;

const NAMES: [&str; SOURCES] = [
    "T1", "T2", "T3", "DR1", "DR2", "DR3", "DR4", "DR5", "DR6", "DR7", "DR8", "DR9", "DR10",
    "RET A", "RET B", "RET C",
];

/// The same, short enough for a column.
const SHORT: [&str; SOURCES] = [
    "T1", "T2", "T3", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8", "D9", "D10", "A", "B", "C",
];

/// A source's stem, or none: not in the deck at all.
pub type Stem = Option<u8>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Matrix([Stem; SOURCES]);

impl Default for Matrix {
    /// A track per stem, the drums on the fourth with the returns, so the
    /// deck sounds with its effects.
    fn default() -> Self {
        Self(std::array::from_fn(|s| {
            Some(if s < TRACKS { s as u8 } else { TRACKS as u8 })
        }))
    }
}

pub fn short_name(source: usize) -> &'static str {
    SHORT.get(source).copied().unwrap_or("")
}

pub fn name(source: usize) -> &'static str {
    NAMES.get(source).copied().unwrap_or("")
}

/// A stem's channels on a box that sends `channels`, a bit each: one, or a
/// pair.
#[cfg(any(target_os = "macos", windows, test))]
fn bits(stem: Stem, channels: u8) -> u8 {
    stem.map_or(0, |s| {
        if channels > 4 {
            0b11 << (2 * (s % 4))
        } else {
            1 << (s % 4)
        }
    })
}

impl Matrix {
    #[cfg(test)]
    pub const NOWHERE: Self = Self([None; SOURCES]);

    pub fn stem(&self, source: usize) -> Stem {
        self.0.get(source).copied().flatten()
    }

    #[must_use]
    pub fn with(mut self, source: usize, stem: Stem) -> Self {
        if let Some(slot) = self.0.get_mut(source) {
            *slot = stem.filter(|s| usize::from(*s) < fades_engine::STEMS);
        }
        self
    }

    /// Each source's channels as an FM-1 that sends `channels` takes them.
    /// While all drums go the same way they come as one: the drum bus in
    /// stereo, with its inserts, or on one channel the drum track. Lanes
    /// sent apart come each by itself.
    #[cfg(any(target_os = "macos", windows, test))]
    pub fn masks(&self, channels: u8) -> [u8; MASKS] {
        let pair = |stem| bits(stem, channels);
        let drums = if channels > 4 { DRUM_BUS } else { DRUMS };
        let mut masks = [0; MASKS];
        let lanes = &self.0[TRACKS..TRACKS + LANES];
        for (mask, stem) in masks[1..].iter_mut().zip(&self.0[..TRACKS]) {
            *mask = pair(*stem);
        }
        if lanes.iter().all(|l| *l == lanes[0]) {
            masks[drums] = pair(lanes[0]);
        } else {
            for (mask, stem) in masks[FIRST_LANE..].iter_mut().zip(lanes) {
                *mask = pair(*stem);
            }
        }
        for (mask, stem) in masks[FIRST_RETURN..]
            .iter_mut()
            .zip(&self.0[TRACKS + LANES..])
        {
            *mask = pair(*stem);
        }
        masks
    }

    /// For the settings file: a stem's number from 1, 0 = none.
    pub fn saved(&self) -> BTreeMap<&'static str, u8> {
        (0..SOURCES)
            .map(|s| (NAMES[s], self.0[s].map_or(0, |stem| stem + 1)))
            .collect()
    }

    /// Read source by source; what is missing or unknown is the default.
    pub fn read(value: Option<&serde_json::Value>) -> Self {
        let mut matrix = Self::default();
        for (s, name) in NAMES.iter().enumerate() {
            let saved = value
                .and_then(|v| v.get(name))
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| usize::from(*n) <= fades_engine::STEMS);
            if let Some(n) = saved {
                matrix = matrix.with(s, n.checked_sub(1));
            }
        }
        matrix
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_a_track_a_stem_and_the_drums_with_the_returns() {
        let m = Matrix::default().masks(8);
        assert_eq!(m[..6], [0, 0b11, 0b1100, 0b11_0000, 0, 0b1100_0000]);
        assert_eq!(m[6..16], [0; 10], "the drums come as their bus");
        assert_eq!(m[16..], [0b1100_0000; 3]);
    }

    #[test]
    fn on_four_channels_a_stem_is_one_of_them() {
        let m = Matrix::default().masks(4);
        assert_eq!(m[..6], [0, 1, 2, 4, 8, 0], "the drums as one, in mono");
        assert_eq!(m[16..], [8; 3]);
        let m = Matrix::default().with(3, Some(0)).masks(4);
        assert_eq!(m[4..8], [0, 0, 1, 8]);
    }

    #[test]
    fn drums_sent_apart_come_lane_by_lane_and_never_twice() {
        let m = Matrix::default().with(3, Some(0)).with(4, None).masks(8);
        assert_eq!(m[DRUM_BUS], 0);
        assert_eq!(m[6..9], [0b11, 0, 0b1100_0000]);
        let none = (3..13).fold(Matrix::default(), |m, s| m.with(s, None));
        assert_eq!(none.masks(8)[5..16], [0; 11]);
    }

    #[test]
    fn it_is_kept_and_read_tolerantly() {
        let m = Matrix::default().with(0, None).with(12, Some(1));
        let json = serde_json::to_value(m.saved()).unwrap();
        assert_eq!(Matrix::read(Some(&json)), m);
        assert_eq!(Matrix::read(None), Matrix::default());
        let odd = serde_json::json!({"T1": 9, "T2": "x", "T3": 1, "T9": 2});
        assert_eq!(Matrix::read(Some(&odd)), Matrix::default().with(2, Some(0)));
    }
}
