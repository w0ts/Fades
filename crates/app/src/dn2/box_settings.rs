//! An Overbridge deck's settings, kept per box: the safety buffer, the USB
//! transfer size, on a
//! Digitone II the latency switch (Low latency, or Normal with its early
//! start), where each of its pairs goes and whether it keeps playing when
//! the other decks stop. Per box: what a box does when the others stop
//! depends on what it plays, as its routes do. Read field by field: an
//! earlier file, or one with a field this version does not know (the shift
//! of earlier versions), keeps whatever it can.

use std::collections::BTreeMap;
use std::time::Duration;

use super::fm1_matrix::Matrix;
use fades_dn2::audio::{SAFETY_MS, SAFETY_RANGE};
use fades_dn2::route::{self, PAIRS, Route, Routes};
use fades_dn2::usb::{BoxId, transfer};
use fades_engine::dn2_deck::{BOOST_DB, BOOST_RANGE, Tuning, lead_ms};
use fades_engine::dn2_lead::OthersStop;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The latency switch of a Digitone II: Normal gives a start that reaches
/// the box a little late its first beat (tight starts), at the price of
/// their lead; Low latency does without.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Latency {
    Low,
    Normal,
}

impl Latency {
    pub const ALL: [Self; 2] = [Self::Low, Self::Normal];

    pub fn tight_starts(self) -> bool {
        self == Self::Normal
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low latency",
            Self::Normal => "Normal",
        }
    }

    /// The switch's place for settings with or without tight starts.
    pub fn of(tight_starts: bool) -> Self {
        if tight_starts {
            Self::Normal
        } else {
            Self::Low
        }
    }
}

/// What the box's sound waits for before it is heard, ms: the deck's ring
/// and resampler, the early start's lead, and the output device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatencyParts {
    pub ring: f64,
    pub lead: f64,
    pub output: f64,
}

impl LatencyParts {
    /// From the engine's deck latency (`None`: no deck running), whether
    /// its starts are tight, and the output device's latency.
    pub fn of(deck: Option<Duration>, tight_starts: bool, output: Duration) -> Option<Self> {
        let deck_ms = deck?.as_secs_f64() * 1000.0;
        let lead_ms = lead_ms(tight_starts).min(deck_ms);
        Some(Self {
            ring: deck_ms - lead_ms,
            lead: lead_ms,
            output: output.as_secs_f64() * 1000.0,
        })
    }

    pub fn total_ms(&self) -> f64 {
        self.ring + self.lead + self.output
    }
}

/// Whether the USB transfer size is the User's choice on this system: only
/// where Fades or its dn2d stream the box over USB themselves (macOS). On
/// Windows the maker's driver streams it in its own blocks, so the panel
/// leaves the choice out.
pub const TRANSFER_CHOICE: bool = cfg!(target_os = "macos");

/// What a USB transfer size reads as in the panel: its time, in the fewest
/// decimals that say it exactly (at most two), else one ("3.5 ms",
/// "2.3 ms", "1.75 ms", "1.5 ms").
pub fn transfer_label(blocks: usize) -> String {
    let ms = transfer::period_ms(blocks);
    let hundredths = (ms * 100.0).round();
    let text = if (ms * 100.0 - hundredths).abs() < 1e-6 {
        let exact = format!("{ms:.2}");
        exact.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        format!("{ms:.1}")
    };
    format!("{text} ms")
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxSettings {
    pub safety_ms: f32,
    /// Blocks per USB transfer (`transfer::CHOICES`): smaller is heard
    /// sooner; a change opens the box's stream again.
    pub transfer_blocks: usize,
    /// The latency switch (`Latency`): Normal = tight starts.
    pub tight_starts: bool,
    pub routes: Routes,
    /// The box's level above its own output, dB (`BOOST_RANGE`).
    pub boost_db: f32,
    /// The box keeps running when the other decks stop, and its deck
    /// becomes the tempo master when no other deck can lead; off, it stops
    /// with the master deck (a Digitone II).
    pub keep_playing: bool,
    /// Where an FM-1's sources go; another box has `routes`.
    pub matrix: Matrix,
}

impl Default for BoxSettings {
    fn default() -> Self {
        Self {
            safety_ms: SAFETY_MS,
            transfer_blocks: transfer::DEFAULT_BLOCKS,
            tight_starts: false,
            routes: route::default_routes(),
            boost_db: BOOST_DB,
            keep_playing: false,
            matrix: Matrix::default(),
        }
    }
}

impl BoxSettings {
    /// Within the limits: the safety buffer 2..100 ms, the transfer size
    /// one of the choices.
    #[must_use]
    pub fn clamped(self) -> Self {
        let safety = if self.safety_ms.is_finite() {
            self.safety_ms
        } else {
            SAFETY_MS
        };
        Self {
            safety_ms: safety.clamp(*SAFETY_RANGE.start(), *SAFETY_RANGE.end()),
            transfer_blocks: transfer::allowed(self.transfer_blocks),
            boost_db: if self.boost_db.is_finite() {
                self.boost_db
                    .clamp(*BOOST_RANGE.start(), *BOOST_RANGE.end())
            } else {
                BOOST_DB
            },
            ..self
        }
    }

    /// The latency switch's place.
    pub fn latency(&self) -> Latency {
        Latency::of(self.tight_starts)
    }

    /// The latency switch set: tight starts or none; the safety buffer
    /// stays as it is.
    #[must_use]
    pub fn with_latency(self, latency: Latency) -> Self {
        Self {
            tight_starts: latency.tight_starts(),
            ..self
        }
    }

    /// The routes as the box plays them: on a box running Wishes the input
    /// is its cue mix, locked to the headphones.
    pub fn routes(&self, wishes: bool) -> Routes {
        route::locked(self.routes, wishes)
    }

    /// What the engine's deck takes. Only a Digitone II has its pairs and
    /// follows the master clock; another box keeps its safety buffer and
    /// transfer size only.
    pub fn tuning(&self, digitone_ii: bool, wishes: bool) -> Tuning {
        let s = self.clamped();
        if !digitone_ii {
            return Tuning {
                safety_ms: s.safety_ms,
                transfer_blocks: s.transfer_blocks,
                boost_db: s.boost_db,
                ..Tuning::default()
            };
        }
        Tuning {
            safety_ms: s.safety_ms,
            transfer_blocks: s.transfer_blocks,
            tight_starts: s.tight_starts,
            routes: s.routes(wishes),
            in_locked: wishes,
            boost_db: s.boost_db,
            groups: true,
            others_stop: OthersStop::of(s.keep_playing),
        }
    }

    /// `tuning` for the box `id`: an FM-1 has stems and follows the clock as
    /// well; it mixes its routes itself (`matrix`).
    pub fn tuning_for(&self, id: &BoxId, wishes: bool) -> Tuning {
        let tuning = self.tuning(id.is_digitone_ii(), wishes);
        if !id.is_fm1() {
            return tuning;
        }
        Tuning {
            groups: true,
            tight_starts: self.tight_starts,
            others_stop: OthersStop::of(self.keep_playing),
            ..tuning
        }
    }

    /// A box's settings before its owner changed any: an FM-1 is as loud as
    /// a track by itself (peaks near full scale), so nothing is added.
    pub fn defaults_of(id: &BoxId) -> Self {
        Self {
            boost_db: if id.is_fm1() { 0.0 } else { BOOST_DB },
            ..Self::default()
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
        let transfer_blocks = value
            .get("transfer_blocks")
            .and_then(serde_json::Value::as_u64)
            .map_or(d.transfer_blocks, |b| {
                usize::try_from(b).unwrap_or(usize::MAX)
            });
        let flag = |key: &str, or: bool| {
            value
                .get(key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(or)
        };
        Self {
            safety_ms: number("safety_ms", d.safety_ms),
            transfer_blocks,
            tight_starts: flag("tight_starts", d.tight_starts),
            routes,
            boost_db: number("boost_db", d.boost_db),
            keep_playing: flag("keep_playing", d.keep_playing),
            matrix: Matrix::read(value.get("matrix")),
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
            "transfer_blocks": self.transfer_blocks,
            "tight_starts": self.tight_starts,
            "routes": routes,
            "boost_db": self.boost_db,
            "keep_playing": self.keep_playing,
            "matrix": self.matrix.saved(),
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
        .unwrap_or_else(|| BoxSettings::defaults_of(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gain_boost_is_kept_read_tolerantly_and_reaches_every_box() {
        let old: BoxSettings = serde_json::from_str(r#"{"safety_ms": 8}"#).unwrap();
        assert!(
            (old.boost_db - BOOST_DB).abs() < f32::EPSILON,
            "an old save: the default"
        );
        let loud = BoxSettings {
            boost_db: 9.0,
            ..BoxSettings::default()
        };
        let back: BoxSettings =
            serde_json::from_str(&serde_json::to_string(&loud).unwrap()).unwrap();
        assert!((back.boost_db - 9.0).abs() < f32::EPSILON);
        let wild: BoxSettings = serde_json::from_str(r#"{"boost_db": 99}"#).unwrap();
        assert!((wild.boost_db - 24.0).abs() < f32::EPSILON, "capped");
        assert!((loud.tuning(false, false).boost_db - 9.0).abs() < f32::EPSILON);
        assert!((loud.tuning(true, true).boost_db - 9.0).abs() < f32::EPSILON);
    }

    #[test]
    fn keep_playing_is_off_unless_saved_on_and_reaches_a_digitone_ii_only() {
        let read = |text: &str| serde_json::from_str::<BoxSettings>(text).unwrap();
        assert!(!read("{}").keep_playing, "an earlier save: as before");
        assert!(!read(r#"{"keep_playing": "yes"}"#).keep_playing);
        let on = read(r#"{"keep_playing": true}"#);
        assert!(on.keep_playing);
        assert_eq!(on.tuning(true, false).others_stop, OthersStop::KeepPlaying);
        assert_eq!(
            on.tuning(false, false).others_stop,
            OthersStop::Stop,
            "it follows no clock"
        );
    }

    #[test]
    fn an_fm1_plays_at_its_own_level_with_its_tracks_as_stems() {
        let fm1 = BoxId {
            usb_pid: fades_dn2::usb::fm1::PID,
            serial: "S9".into(),
            name: fades_dn2::usb::fm1::NAME.into(),
        };
        let settings = of(&BTreeMap::new(), &fm1);
        assert!(settings.boost_db.abs() < f32::EPSILON);
        let tuning = settings.tuning_for(&fm1, false);
        assert!(tuning.groups && !tuning.tight_starts && !tuning.in_locked);
        assert_eq!(tuning.routes, route::default_routes());
        let other = of(&BTreeMap::new(), &dn2("A1"));
        assert!((other.boost_db - BOOST_DB).abs() < f32::EPSILON);
    }

    fn dn2(serial: &str) -> BoxId {
        BoxId {
            serial: serial.into(),
            ..BoxId::digitone_ii()
        }
    }

    #[test]
    fn the_switch_is_tight_starts_and_leaves_the_safety_buffer_alone() {
        let s = BoxSettings {
            safety_ms: 12.0,
            ..BoxSettings::default()
        };
        assert_eq!(s.latency(), Latency::Low, "the default: no early start");
        let normal = s.with_latency(Latency::Normal);
        assert!(normal.tight_starts);
        assert_eq!(normal.latency(), Latency::Normal);
        assert_eq!(normal.safety_ms, 12.0);
        assert_eq!(normal.with_latency(Latency::Low), s);
    }

    #[test]
    fn the_safety_buffer_stays_within_its_limits() {
        let clamp = |safety_ms| {
            BoxSettings {
                safety_ms,
                ..BoxSettings::default()
            }
            .clamped()
            .safety_ms
        };
        assert_eq!(clamp(500.0), 100.0);
        assert_eq!(clamp(1.0), 2.0);
        assert_eq!(clamp(f32::NAN), 32.0);
    }

    #[test]
    fn the_latency_is_the_deck_s_and_the_output_s() {
        let output = Duration::from_micros(9_300);
        assert_eq!(LatencyParts::of(None, true, output), None, "no deck");
        let deck = Duration::from_millis(42);
        let low = LatencyParts::of(Some(deck), false, output).unwrap();
        assert!((low.ring - 42.0).abs() < 1e-9 && low.lead == 0.0);
        assert!((low.total_ms() - 51.3).abs() < 1e-9);
        let normal = LatencyParts::of(Some(deck + Duration::from_millis(36)), true, output);
        let normal = normal.unwrap();
        assert!((normal.ring - 42.0).abs() < 1e-9);
        assert!((normal.lead - 36.0).abs() < 1e-9);
        assert!((normal.total_ms() - low.total_ms() - 36.0).abs() < 1e-9);
    }

    #[test]
    fn the_transfer_sizes_read_as_their_times() {
        let labels = transfer::CHOICES.map(transfer_label);
        assert_eq!(labels, ["3.5 ms", "2.3 ms", "1.75 ms", "1.5 ms"]);
    }

    #[test]
    fn the_transfer_size_is_one_of_the_choices_and_reaches_every_box() {
        let s = |transfer_blocks| {
            BoxSettings {
                transfer_blocks,
                ..BoxSettings::default()
            }
            .clamped()
        };
        assert_eq!(BoxSettings::default().transfer_blocks, 24, "as before");
        assert_eq!(s(12).transfer_blocks, 12);
        assert_eq!(s(4).transfer_blocks, 10);
        assert_eq!(s(99).transfer_blocks, 24);
        assert_eq!(s(13).transfer_blocks, 12);
        assert_eq!(s(10).tuning(true, false).transfer_blocks, 10);
        assert_eq!(s(16).tuning(false, false).transfer_blocks, 16);
    }

    #[test]
    fn settings_are_saved_and_read_back() {
        let mut routes = route::default_routes();
        routes[3] = Route::Headphones;
        routes[route::REVERB] = Route::Stem2;
        let s = BoxSettings {
            safety_ms: 12.0,
            transfer_blocks: 12,
            tight_starts: true,
            routes,
            boost_db: BOOST_DB,
            keep_playing: true,
            matrix: Matrix::default().with(0, None),
        };
        let text = serde_json::to_string(&s).unwrap();
        assert!(text.contains("\"transfer_blocks\":12"), "{text}");
        assert!(text.contains("\"REVERB\":\"stem2\""), "{text}");
        assert!(!text.contains("shift"), "{text}");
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
        assert!(!partial.tight_starts, "the old shift is ignored");
        // A save of the old presets: Low latency was an 8 ms buffer, kept
        // as it is; its tight starts are the switch now.
        let old = read(r#"{"safety_ms": 8.0, "tight_starts": true, "shift_ms": -3.0}"#);
        assert_eq!((old.safety_ms, old.latency()), (8.0, Latency::Normal));
        assert_eq!(partial.routes[0], Route::Stem4);
        assert_eq!(
            partial.routes[1],
            Route::Stem1,
            "an unknown route: the default"
        );
        assert_eq!(read("[1, 2]"), BoxSettings::default());
        // Saved before the transfer size: today's; out of range or not a
        // size: an allowed one, else the default.
        assert_eq!(old.transfer_blocks, 24);
        assert_eq!(read(r#"{"transfer_blocks": 6}"#).transfer_blocks, 10);
        assert_eq!(read(r#"{"transfer_blocks": 1000}"#).transfer_blocks, 24);
        assert_eq!(read(r#"{"transfer_blocks": -3}"#).transfer_blocks, 24);
        assert_eq!(read(r#"{"transfer_blocks": "small"}"#).transfer_blocks, 24);
        assert_eq!(read(r#"{"transfer_blocks": 1e30}"#).transfer_blocks, 24);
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
            safety_ms: 4.0,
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
            transfer_blocks: 12,
            tight_starts: true,
            routes,
            boost_db: BOOST_DB,
            keep_playing: true,
            matrix: Matrix::default(),
        };
        let wishes = s.tuning(true, true);
        assert_eq!(wishes.routes[route::IN], Route::Headphones);
        assert!(wishes.in_locked && wishes.tight_starts && wishes.groups);
        assert_eq!(wishes.others_stop, OthersStop::KeepPlaying);
        let stock = s.tuning(true, false);
        assert_eq!(stock.routes[route::IN], Route::Stem1);
        assert!(!stock.in_locked);
        let other = s.tuning(false, false);
        assert_eq!(
            other,
            Tuning {
                safety_ms: 8.0,
                transfer_blocks: 12,
                ..Tuning::default()
            }
        );
    }
}
