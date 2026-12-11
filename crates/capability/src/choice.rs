//! The limits as the person sets them: each one follows the test
//! (`Auto`) or is a value of their own (`Manual`) that wins until it is set
//! back to Auto. A new test changes only the `Auto` ones.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::score::{KeylockQuality, Limits, MAX_DECKS, StemModel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum Choice<T> {
    #[default]
    Auto,
    Manual(T),
}

impl<T: Copy> Choice<T> {
    /// The value to use: the person's, else `auto`.
    pub fn or(self, auto: T) -> T {
        match self {
            Self::Auto => auto,
            Self::Manual(v) => v,
        }
    }

    pub fn is_manual(self) -> bool {
        matches!(self, Self::Manual(_))
    }
}

/// Read tolerantly: anything that is not `"Auto"` or `{"Manual": value}` with
/// a value of the right kind is `Auto`, never an error (a file of a later
/// version, or a value that changed its type).
impl<'de, T: DeserializeOwned> Deserialize<'de> for Choice<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Ok(value
            .get("Manual")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .map_or(Self::Auto, Self::Manual))
    }
}

/// The limits the person can override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitChoices {
    /// The decks the screen shows at most.
    pub max_decks: Choice<u8>,
    /// Live stems on the first this many decks (0: off).
    pub live_stems_decks: Choice<u8>,
    /// The stem model: `Long` or `Short`.
    pub stem_model: Choice<StemModel>,
    /// The keylock engine: Fine or Light.
    pub keylock: Choice<KeylockQuality>,
}

/// The limits in force: the person's choices over the test's values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effective {
    pub max_decks: u8,
    pub live_stems_decks: u8,
    /// The model the live stems ask for; `None`: whatever the stem model
    /// preference gives (nothing tested, or the test turned the stems off).
    pub stem_model: Option<StemModel>,
    /// The keylock engine in use.
    pub keylock: KeylockQuality,
}

impl Default for Effective {
    /// Nothing limited, as before a test.
    fn default() -> Self {
        Self {
            max_decks: MAX_DECKS,
            live_stems_decks: MAX_DECKS,
            stem_model: None,
            keylock: KeylockQuality::default(),
        }
    }
}

/// The keylock engine in use: the person's, else what the test picked, else
/// Light (what a device that was not tested has always had, so no sound
/// changes before a test says so).
pub fn effective_keylock(effective: Effective) -> KeylockQuality {
    effective.keylock
}

impl Effective {
    /// The limits in force with the test's `tested` (none: the device was
    /// not tested, or its result no longer applies).
    pub fn of(choices: &LimitChoices, tested: Option<&Limits>) -> Self {
        let keylock = choices
            .keylock
            .or(tested.and_then(|l| l.keylock).unwrap_or_default());
        // What the engine in use allows (the person's own choice of engine
        // included): the numbers the page shows are what they get.
        let auto = tested.map_or_else(|| Limits::none().light, |l| l.allowed(keylock));
        let auto_model = tested
            .map(|_| auto.stem_model)
            .filter(|m| *m != StemModel::Off);
        let stem_model = match choices.stem_model {
            Choice::Manual(StemModel::Off) | Choice::Auto => auto_model,
            Choice::Manual(model) => Some(model),
        };
        Self {
            max_decks: choices.max_decks.or(auto.max_decks).clamp(1, MAX_DECKS),
            live_stems_decks: choices
                .live_stems_decks
                .or(auto.live_stems_decks)
                .min(MAX_DECKS),
            stem_model,
            keylock,
        }
    }

    /// Whether one more deck may have live stems while `others` decks
    /// already separate: the limit counts decks at once, whichever they are.
    pub fn stems_fit(self, others: usize) -> bool {
        others < usize::from(self.live_stems_decks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::score::Allowed;

    fn tested() -> Limits {
        Limits {
            max_decks: 2,
            live_stems_decks: 0,
            stem_model: StemModel::Off,
            keylock: Some(KeylockQuality::Light),
            light: Allowed {
                max_decks: 2,
                live_stems_decks: 0,
                stem_model: StemModel::Off,
            },
            fine: None,
            reasons: Vec::new(),
        }
    }

    #[test]
    fn untested_nothing_is_limited() {
        let e = Effective::of(&LimitChoices::default(), None);
        assert_eq!(e, Effective::default());
        assert!(e.stems_fit(3));
    }

    #[test]
    fn auto_follows_the_test_and_manual_wins() {
        let auto = Effective::of(&LimitChoices::default(), Some(&tested()));
        assert_eq!((auto.max_decks, auto.live_stems_decks), (2, 0));
        assert!(!auto.stems_fit(0));
        assert_eq!(auto.stem_model, None, "off: the preference decides");
        let mine = LimitChoices {
            max_decks: Choice::Manual(4),
            live_stems_decks: Choice::Manual(1),
            stem_model: Choice::Manual(StemModel::Short),
            keylock: Choice::Manual(KeylockQuality::Fine),
        };
        let e = Effective::of(&mine, Some(&tested()));
        assert_eq!((e.max_decks, e.live_stems_decks), (4, 1));
        assert!(e.stems_fit(0) && !e.stems_fit(1));
        assert_eq!(e.stem_model, Some(StemModel::Short));
        assert_eq!(auto.keylock, KeylockQuality::Light, "the test picked Light");
        assert_eq!(effective_keylock(e), KeylockQuality::Fine, "mine wins");
    }

    #[test]
    fn the_decks_allowed_are_those_of_the_engine_in_use() {
        let tested = Limits {
            max_decks: 4,
            live_stems_decks: 4,
            stem_model: StemModel::Long,
            keylock: Some(KeylockQuality::Light),
            light: Allowed {
                max_decks: 4,
                live_stems_decks: 4,
                stem_model: StemModel::Long,
            },
            fine: Some(Allowed {
                max_decks: 2,
                live_stems_decks: 1,
                stem_model: StemModel::Long,
            }),
            reasons: Vec::new(),
        };
        let auto = Effective::of(&LimitChoices::default(), Some(&tested));
        assert_eq!((auto.max_decks, auto.live_stems_decks), (4, 4));
        let fine = LimitChoices {
            keylock: Choice::Manual(KeylockQuality::Fine),
            ..LimitChoices::default()
        };
        let e = Effective::of(&fine, Some(&tested));
        assert_eq!((e.max_decks, e.live_stems_decks), (2, 1), "Fine by hand");
    }

    #[test]
    fn the_keylock_is_the_tests_pick_else_light_and_manual_wins() {
        let fine = Limits {
            keylock: Some(KeylockQuality::Fine),
            ..tested()
        };
        let auto = LimitChoices::default();
        let engine = |c: &LimitChoices, l: Option<&Limits>| effective_keylock(Effective::of(c, l));
        assert_eq!(engine(&auto, None), KeylockQuality::Light);
        assert_eq!(engine(&auto, Some(&fine)), KeylockQuality::Fine);
        let light = LimitChoices {
            keylock: Choice::Manual(KeylockQuality::Light),
            ..auto
        };
        assert_eq!(engine(&light, Some(&fine)), KeylockQuality::Light);
        let unmeasured = Limits {
            keylock: None,
            ..fine
        };
        assert_eq!(engine(&auto, Some(&unmeasured)), KeylockQuality::Light);
    }

    #[test]
    fn a_manual_value_outside_the_range_is_kept_inside() {
        let c = LimitChoices {
            max_decks: Choice::Manual(0),
            live_stems_decks: Choice::Manual(9),
            ..LimitChoices::default()
        };
        let e = Effective::of(&c, None);
        assert_eq!((e.max_decks, e.live_stems_decks), (1, 4));
    }

    #[test]
    fn choices_read_tolerantly() {
        let c: LimitChoices = serde_json::from_str(
            r#"{"max_decks": {"Manual": 2}, "live_stems_decks": "Wat",
                "stem_model": {"Manual": "Huge"}, "keylock": {"Manual": "Fine"}, "later": 1}"#,
        )
        .unwrap();
        assert_eq!(c.max_decks, Choice::Manual(2));
        assert_eq!(c.live_stems_decks, Choice::Auto, "unreadable: Auto");
        assert_eq!(c.stem_model, Choice::Auto);
        assert_eq!(c.keylock, Choice::Manual(KeylockQuality::Fine));
        let none: LimitChoices = serde_json::from_str("{}").unwrap();
        assert_eq!(none, LimitChoices::default());
        let back: LimitChoices = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
}
