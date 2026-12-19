//! What the matching cards remember between sessions.

use std::collections::BTreeMap;

use fades_library::matching::scores::{MAX_SHIFT, MAX_SHIFT_RANGE};
use fades_library::matching::{DIMS, Dim, Kind, dim_of};
use serde::{Deserialize, Serialize};

/// How the key card compares keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KeyMode {
    /// In key as written.
    Strict,
    /// In key once the deck's key is shifted.
    #[default]
    Shift,
    /// Key left out.
    Off,
}

impl KeyMode {
    /// The next mode a click on the card gives.
    pub fn next(self) -> Self {
        match self {
            Self::Strict => Self::Shift,
            Self::Shift => Self::Off,
            Self::Off => Self::Strict,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Strict => "Key",
            Self::Shift => "Key-T",
            Self::Off => "Key off",
        }
    }
}

/// One card's settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    /// Shown among the cards.
    pub shown: bool,
    /// Counted in the ranking.
    pub active: bool,
    /// How much it counts, 0..100.
    pub strength: u8,
    /// The target, 0..100.
    pub value: u8,
    /// Whether the target follows the playing track.
    pub sync: bool,
}

impl Default for Card {
    fn default() -> Self {
        Self::of(&DIMS[0])
    }
}

impl Card {
    /// A dimension's card out of the box.
    pub fn of(dim: &Dim) -> Self {
        Self {
            shown: dim.starred(),
            active: true,
            strength: dim.default_strength(),
            value: dim.value,
            sync: dim.sync,
        }
    }

    /// Whether it counts in the ranking now.
    pub fn counts(self) -> bool {
        self.shown && self.active && self.strength > 0
    }

    /// The target set by hand: the card counts and stops following.
    pub fn set_value(&mut self, value: u8, dim: &Dim) {
        self.value = value.min(100);
        self.sync = false;
        self.turn_on(dim);
    }

    /// Follows the playing track again (or not); following turns it on.
    pub fn set_sync(&mut self, sync: bool, dim: &Dim) {
        self.sync = sync;
        if sync {
            self.turn_on(dim);
        }
    }

    /// Counts again, at its usual strength when it had none.
    pub fn turn_on(&mut self, dim: &Dim) {
        self.active = true;
        if self.strength == 0 {
            self.strength = dim.default_strength();
        }
    }
}

/// The widest tempo window offered, in percent.
pub const MAX_BPM_WINDOW: u8 = 20;

/// The matching settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchSettings {
    /// The cards changed from their defaults, by dimension.
    pub cards: BTreeMap<String, Card>,
    pub key_mode: KeyMode,
    /// The most semitones Key-T shifts a deck's key.
    pub shift_range: u8,
    /// Only tracks within `bpm_window` percent of the tempo.
    pub bpm_restrict: bool,
    /// The tempo window, in percent (1..20).
    pub bpm_window: u8,
    /// Only tracks that mix by the classic key rule.
    pub harmonic_only: bool,
    /// How alike two dimensions must move to count as one, for the pick.
    pub related_at: f64,
}

impl Default for MatchSettings {
    fn default() -> Self {
        Self {
            cards: BTreeMap::new(),
            key_mode: KeyMode::default(),
            shift_range: MAX_SHIFT,
            bpm_restrict: false,
            bpm_window: 10,
            harmonic_only: false,
            related_at: 0.85,
        }
    }
}

impl MatchSettings {
    pub fn card(&self, key: &str) -> Card {
        self.cards
            .get(key)
            .copied()
            .or_else(|| dim_of(key).map(Card::of))
            .unwrap_or_default()
    }

    pub fn card_mut(&mut self, key: &str) -> &mut Card {
        let card = self.card(key);
        self.cards.entry(key.to_owned()).or_insert(card)
    }

    /// Takes the rules set in Preferences (tempo window, keys, Key-T's
    /// range) from `prefs`; the cards stay.
    pub fn take_rules(&mut self, prefs: &Self) {
        self.bpm_restrict = prefs.bpm_restrict;
        self.bpm_window = prefs.bpm_window;
        self.harmonic_only = prefs.harmonic_only;
        self.shift_range = prefs.shift_range;
    }

    /// The tempo window in percent, 0 when tempo is not restricted.
    pub fn tempo_window(&self) -> f64 {
        if self.bpm_restrict {
            f64::from(self.bpm_window.clamp(1, MAX_BPM_WINDOW))
        } else {
            0.0
        }
    }

    /// The semitones Key-T may shift, held to the allowed range.
    pub fn shift_limit(&self) -> u8 {
        self.shift_range.clamp(0, MAX_SHIFT_RANGE)
    }

    /// The axes to rank on: the cards that count, the key as its mode says,
    /// each synced target from `synced` (the playing track's value).
    pub fn axes(&self, synced: impl Fn(&Dim) -> Option<f64>) -> Vec<fades_library::matching::Axis> {
        DIMS.iter()
            .filter_map(|d| {
                let card = self.card(d.key);
                if !card.counts() || (d.kind == Kind::Key && self.key_mode == KeyMode::Off) {
                    return None;
                }
                let own = f64::from(card.value) / 100.0;
                let value = if card.sync && d.kind == Kind::Scalar {
                    synced(d).unwrap_or(own)
                } else {
                    own
                };
                Some(fades_library::matching::Axis {
                    key: d.key,
                    strength: f64::from(card.strength) / 100.0,
                    value,
                    sync: card.sync,
                    shift_limit: if d.kind == Kind::Key && self.key_mode == KeyMode::Shift {
                        self.shift_limit()
                    } else {
                        0
                    },
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_starred_cards_count_out_of_the_box() {
        let s = MatchSettings::default();
        let keys: Vec<&str> = s.axes(|_| None).iter().map(|a| a.key).collect();
        assert_eq!(
            keys,
            [
                "bpm",
                "key",
                "rating",
                "genre",
                "imported",
                "party",
                "valence",
                "similarity",
                "melodic"
            ]
        );
        assert_eq!(s.axes(|_| None)[1].shift_limit, 3, "Key-T out of the box");
        assert_eq!(s.card("rating").value, 100);
        assert!(!s.card("rating").sync);
    }

    #[test]
    fn touching_a_target_stops_following_and_turns_the_card_on() {
        let mut s = MatchSettings::default();
        let party = dim_of("party").unwrap();
        let card = s.card_mut("party");
        card.active = false;
        card.strength = 0;
        card.set_value(70, party);
        assert!(card.active && !card.sync && card.strength == 30);
        let axes = s.axes(|_| Some(0.2));
        let a = axes.iter().find(|a| a.key == "party").unwrap();
        assert!(
            (a.value - 0.7).abs() < 1e-9,
            "its own target, not the track's"
        );
        s.card_mut("party").set_sync(true, party);
        let axes = s.axes(|_| Some(0.2));
        assert_eq!(axes.iter().find(|a| a.key == "party").unwrap().value, 0.2);
    }

    #[test]
    fn the_key_mode_cycles_and_off_leaves_the_key_out() {
        let mut s = MatchSettings {
            key_mode: KeyMode::Off,
            ..MatchSettings::default()
        };
        assert!(s.axes(|_| None).iter().all(|a| a.key != "key"));
        s.key_mode = s.key_mode.next();
        assert_eq!(s.key_mode, KeyMode::Strict);
        assert_eq!(s.axes(|_| None)[1].shift_limit, 0);
        let old: MatchSettings = serde_json::from_str(r#"{"shift_range": 9}"#).unwrap();
        assert_eq!(old.shift_limit(), 5);
        assert_eq!(old.bpm_window, 10, "missing fields take their defaults");
        let restricted = MatchSettings {
            bpm_restrict: true,
            bpm_window: 40,
            ..MatchSettings::default()
        };
        assert!((restricted.tempo_window() - 20.0).abs() < f64::EPSILON);
    }
}
