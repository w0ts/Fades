//! An Overbridge deck's settings, kept per box: the latency (the safety
//! buffer, with its Low latency and Normal presets), tight starts, the
//! shift against the master grid, and on a Digitone II where each of its
//! pairs goes. Read field by field: an earlier file, or one with a field
//! this version does not know, keeps whatever it can.

use std::collections::BTreeMap;

use fades_dn2::audio::{LOW_SAFETY_MS, SAFETY_MS, SAFETY_RANGE};
use fades_dn2::route::{self, PAIRS, Route, Routes};
use fades_dn2::usb::BoxId;
use fades_engine::dn2_deck::{SHIFT_MS, Tuning};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The shift's step, ms.
pub const SHIFT_STEP_MS: f32 = 0.01;

/// The latency presets the safety buffer can be set to at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Latency {
    Low,
    Normal,
}

impl Latency {
    pub const ALL: [Self; 2] = [Self::Low, Self::Normal];

    pub fn safety_ms(self) -> f32 {
        match self {
            Self::Low => LOW_SAFETY_MS,
            Self::Normal => SAFETY_MS,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low latency",
            Self::Normal => "Normal",
        }
    }

    /// The preset a safety buffer is, if it is one (one moved by hand
    /// between them is neither).
    pub fn of(safety_ms: f32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|l| (l.safety_ms() - safety_ms).abs() < 0.5)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxSettings {
    pub safety_ms: f32,
    pub tight_starts: bool,
    /// Positive = the box later than the master grid.
    pub shift_ms: f32,
    pub routes: Routes,
}

impl Default for BoxSettings {
    fn default() -> Self {
        Self {
            safety_ms: SAFETY_MS,
            tight_starts: false,
            shift_ms: 0.0,
            routes: route::default_routes(),
        }
    }
}

impl BoxSettings {
    /// Within the limits: the safety buffer 2..100 ms, the shift ±20 ms on
    /// its step.
    #[must_use]
    pub fn clamped(self) -> Self {
        let safety = if self.safety_ms.is_finite() {
            self.safety_ms
        } else {
            SAFETY_MS
        };
        let shift = if self.shift_ms.is_finite() {
            self.shift_ms
        } else {
            0.0
        };
        Self {
            safety_ms: safety.clamp(*SAFETY_RANGE.start(), *SAFETY_RANGE.end()),
            shift_ms: ((shift / SHIFT_STEP_MS).round() * SHIFT_STEP_MS)
                .clamp(*SHIFT_MS.start(), *SHIFT_MS.end()),
            ..self
        }
    }

    /// A latency preset picked: its safety buffer.
    #[must_use]
    pub fn with_latency(self, latency: Latency) -> Self {
        Self {
            safety_ms: latency.safety_ms(),
            ..self
        }
    }

    /// The routes as the box plays them: on a box running Wishes the input
    /// is its cue mix, locked to the headphones.
    pub fn routes(&self, wishes: bool) -> Routes {
        route::locked(self.routes, wishes)
    }

    /// What the engine's deck takes. Only a Digitone II has its pairs and
    /// follows the master clock; another box keeps its safety buffer only.
    pub fn tuning(&self, digitone_ii: bool, wishes: bool) -> Tuning {
        let s = self.clamped();
        if !digitone_ii {
            return Tuning {
                safety_ms: s.safety_ms,
                ..Tuning::default()
            };
        }
        Tuning {
            safety_ms: s.safety_ms,
            tight_starts: s.tight_starts,
            shift_ms: s.shift_ms,
            routes: s.routes(wishes),
            in_locked: wishes,
        }
    }

    /// A box's settings, read field by field.
    fn read(value: &serde_json::Value) -> Self {
        let d = Self::default();
        let number = |key: &str, or: f32| {
            value
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .map_or(or, |v| v as f32)
        };
        let mut routes = d.routes;
        if let Some(saved) = value.get("routes").and_then(serde_json::Value::as_object) {
            for (p, route) in routes.iter_mut().enumerate() {
                let found = saved
                    .get(route::pair_name(p))
                    .and_then(serde_json::Value::as_str)
                    .and_then(Route::from_key);
                if let Some(found) = found {
                    *route = found;
                }
            }
        }
        Self {
            safety_ms: number("safety_ms", d.safety_ms),
            tight_starts: value
                .get("tight_starts")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(d.tight_starts),
            shift_ms: number("shift_ms", d.shift_ms),
            routes,
        }
        .clamped()
    }
}

impl Serialize for BoxSettings {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let routes: BTreeMap<&str, &str> = (0..PAIRS)
            .map(|p| (route::pair_name(p), self.routes[p].key()))
            .collect();
        serde_json::json!({
            "safety_ms": self.safety_ms,
            "tight_starts": self.tight_starts,
            "shift_ms": self.shift_ms,
            "routes": routes,
        })
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for BoxSettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(Self::read(&value))
    }
}

/// The key a box's settings are kept under: its model, and its serial when
/// known (a box picked before it was on USB has none yet).
pub fn key(id: &BoxId) -> String {
    if id.serial.is_empty() {
        id.name.clone()
    } else {
        format!("{} {}", id.name, id.serial)
    }
}

/// The settings of box `id`: its own, else those kept for its model before
/// its serial was known, else the defaults.
pub fn of(saved: &BTreeMap<String, BoxSettings>, id: &BoxId) -> BoxSettings {
    saved
        .get(&key(id))
        .or_else(|| saved.get(&id.name))
        .copied()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dn2(serial: &str) -> BoxId {
        BoxId {
            serial: serial.into(),
            ..BoxId::digitone_ii()
        }
    }

    #[test]
    fn the_presets_set_the_safety_buffer_and_show_when_it_is_one() {
        let s = BoxSettings::default();
        assert_eq!(Latency::of(s.safety_ms), Some(Latency::Normal));
        let low = s.with_latency(Latency::Low);
        assert_eq!(low.safety_ms, 8.0);
        assert_eq!(Latency::of(low.safety_ms), Some(Latency::Low));
        assert_eq!(Latency::of(20.0), None, "moved by hand: neither");
        assert_eq!(
            low.with_latency(Latency::Normal).safety_ms,
            32.0,
            "Normal is the buffer the deck always had"
        );
    }

    #[test]
    fn settings_stay_within_their_limits() {
        let wild = BoxSettings {
            safety_ms: 500.0,
            shift_ms: -33.333,
            ..BoxSettings::default()
        }
        .clamped();
        assert_eq!((wild.safety_ms, wild.shift_ms), (100.0, -20.0));
        let s = BoxSettings {
            safety_ms: 1.0,
            shift_ms: 1.234_56,
            ..BoxSettings::default()
        }
        .clamped();
        assert_eq!(s.safety_ms, 2.0);
        assert!((s.shift_ms - 1.23).abs() < 1e-5, "{}", s.shift_ms);
        let nan = BoxSettings {
            safety_ms: f32::NAN,
            shift_ms: f32::INFINITY,
            ..BoxSettings::default()
        }
        .clamped();
        assert_eq!((nan.safety_ms, nan.shift_ms), (32.0, 0.0));
    }

    #[test]
    fn settings_are_saved_and_read_back() {
        let mut routes = route::default_routes();
        routes[3] = Route::Headphones;
        routes[route::REVERB] = Route::Stem2;
        let s = BoxSettings {
            safety_ms: 12.0,
            tight_starts: true,
            shift_ms: -3.25,
            routes,
        };
        let text = serde_json::to_string(&s).unwrap();
        assert!(text.contains("\"REVERB\":\"stem2\""), "{text}");
        assert_eq!(serde_json::from_str::<BoxSettings>(&text).unwrap(), s);
    }

    #[test]
    fn an_earlier_or_damaged_file_keeps_what_it_can() {
        let read = |text: &str| serde_json::from_str::<BoxSettings>(text).unwrap();
        assert_eq!(read("{}"), BoxSettings::default());
        let partial = read(
            r#"{"safety_ms": "fast", "shift_ms": 2.5, "routes": {"T1": "stem4", "T2": "moon", "XYZ": "stem1"}, "later": 1}"#,
        );
        assert_eq!(partial.safety_ms, 32.0);
        assert_eq!(partial.shift_ms, 2.5);
        assert_eq!(partial.routes[0], Route::Stem4);
        assert_eq!(
            partial.routes[1],
            Route::Stem1,
            "an unknown route: the default"
        );
        assert_eq!(read("[1, 2]"), BoxSettings::default());
    }

    #[test]
    fn each_box_has_its_own_and_a_box_found_later_keeps_its_model_s() {
        let mut saved = BTreeMap::new();
        let before = BoxSettings {
            tight_starts: true,
            ..BoxSettings::default()
        };
        saved.insert(key(&BoxId::digitone_ii()), before);
        assert_eq!(of(&saved, &dn2("A1")), before, "picked before it came");
        let own = BoxSettings {
            shift_ms: 4.0,
            ..BoxSettings::default()
        };
        saved.insert(key(&dn2("A1")), own);
        assert_eq!(of(&saved, &dn2("A1")), own);
        assert_eq!(of(&saved, &dn2("B2")), before);
        let other = BoxId {
            usb_pid: 0x0b4a,
            serial: "S1".into(),
            name: "Syntakt".into(),
        };
        assert_eq!(of(&saved, &other), BoxSettings::default());
    }

    #[test]
    fn the_engine_gets_the_locked_input_on_wishes_and_only_the_buffer_elsewhere() {
        let mut routes = route::default_routes();
        routes[route::IN] = Route::Stem1;
        let s = BoxSettings {
            safety_ms: 8.0,
            tight_starts: true,
            shift_ms: 1.0,
            routes,
        };
        let wishes = s.tuning(true, true);
        assert_eq!(wishes.routes[route::IN], Route::Headphones);
        assert!(wishes.in_locked && wishes.tight_starts);
        let stock = s.tuning(true, false);
        assert_eq!(stock.routes[route::IN], Route::Stem1);
        assert!(!stock.in_locked);
        let other = s.tuning(false, false);
        assert_eq!(
            other,
            Tuning {
                safety_ms: 8.0,
                ..Tuning::default()
            }
        );
    }
}
