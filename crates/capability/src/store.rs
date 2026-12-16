//! The capability file (`device-capability.json`, next to the settings):
//! `{ "version": 1, "offered": true, "results": [ ... ] }`. Read field by
//! field like the settings: an unknown field is ignored, a result that does
//! not read is dropped, a file of a later version gives no results and keeps
//! the rest. File I/O stays in the app; here only text goes in and out.
//!
//! It is a measurement, not a choice: Reset All Settings does not touch it.

use serde_json::{Value, json};

use crate::model::{Backend, Capability, DeviceId, ModelWindow};

/// The file's format.
pub const VERSION: u64 = 1;
/// Results kept: one per device and backend, the latest, at most this many.
pub const KEEP: usize = 8;

/// What the device and the app are now, to tell whether a result applies.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    pub device: DeviceId,
    /// The window the stem model gives with the person's own preference.
    pub quality: ModelWindow,
    pub app_version: String,
    /// The backend the stems would run on now, when that is known before a
    /// separator is loaded; `None`: any backend's result applies.
    pub backend: Option<Backend>,
    /// The audio stream playing now; `None` (no audio device): any stream's
    /// result applies.
    pub stream: Option<Stream>,
}

/// An audio stream's sample rate and buffer size: a callback has the time of
/// its buffer, so a result measured on another stream says nothing of this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Stream {
    pub sample_rate: u32,
    pub period_frames: u32,
}

/// The file's contents.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Store {
    /// The first-launch question was asked (once, whatever the answer).
    pub offered: bool,
    /// The audio streams the test was offered for again (the device was
    /// tested on another one): each is offered once, across launches.
    pub asked: Vec<Stream>,
    pub results: Vec<Capability>,
}

/// A read file, and what it had that could not be kept.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Loaded {
    pub store: Store,
    /// Results dropped: unreadable, or of a later version.
    pub dropped: usize,
}

/// `major.minor` of a version: the engine and the model change speed with
/// those, not with a patch.
fn minor_of(version: &str) -> (&str, &str) {
    let mut parts = version.split('.');
    (parts.next().unwrap_or(""), parts.next().unwrap_or(""))
}

impl Setup {
    /// Whether `c` was measured on this setup.
    pub fn applies(&self, c: &Capability) -> bool {
        c.device.same_device(&self.device)
            && c.quality == self.quality
            && minor_of(&c.app_version) == minor_of(&self.app_version)
            && self
                .backend
                .as_ref()
                .is_none_or(|b| c.backend.same_kind(b) || c.backend == Backend::Unknown)
            && self.stream.is_none_or(|s| {
                c.audio.sample_rate == s.sample_rate && c.audio.period_frames == s.period_frames
            })
    }
}

impl Store {
    /// The latest result that applies to `setup`.
    pub fn applying(&self, setup: &Setup) -> Option<&Capability> {
        self.results
            .iter()
            .filter(|c| setup.applies(c))
            .max_by_key(|c| c.measured_at)
    }

    /// Whether a result would apply to `setup` but for its audio stream: the
    /// device was tested, on another sample rate or buffer size.
    pub fn tested_on_another_stream(&self, setup: &Setup) -> bool {
        let any_stream = Setup {
            stream: None,
            ..setup.clone()
        };
        self.applying(setup).is_none() && self.applying(&any_stream).is_some()
    }

    /// Keeps `c`: it replaces the result of the same device and backend, and
    /// the oldest go when more than [`KEEP`] are kept.
    pub fn record(&mut self, c: Capability) {
        self.results
            .retain(|o| !(o.device.same_device(&c.device) && o.backend.same_kind(&c.backend)));
        self.results.push(c);
        self.results
            .sort_by_key(|c| std::cmp::Reverse(c.measured_at));
        self.results.truncate(KEEP);
    }
}

/// Reads the file's text; anything unreadable gives an empty store.
pub fn read(text: &str) -> Loaded {
    let Ok(Value::Object(file)) = serde_json::from_str::<Value>(text) else {
        return Loaded::default();
    };
    let version = file.get("version").and_then(Value::as_u64).unwrap_or(0);
    let offered = file
        .get("offered")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let asked: Vec<Stream> = file
        .get("asked")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(|s| serde_json::from_value(s.clone()).ok())
        .collect();
    let entries = file
        .get("results")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    if version > VERSION {
        return Loaded {
            store: Store {
                offered,
                asked,
                results: Vec::new(),
            },
            dropped: entries.len(),
        };
    }
    let mut results = Vec::new();
    let mut dropped = 0;
    for entry in entries {
        match serde_json::from_value::<Capability>(entry.clone()) {
            Ok(c) => results.push(c),
            Err(_) => dropped += 1,
        }
    }
    let mut store = Store {
        offered,
        asked,
        results,
    };
    // Through `record`, so a file with two of one device and backend, or
    // more than are kept, is tidied as it loads.
    let all = std::mem::take(&mut store.results);
    for c in all {
        store.record(c);
    }
    Loaded { store, dropped }
}

/// The file's text.
pub fn write(store: &Store) -> String {
    let file = json!({
        "version": VERSION,
        "offered": store.offered,
        "asked": store.asked,
        "results": store.results,
    });
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(memory: u32) -> DeviceId {
        DeviceId {
            platform: "ios".into(),
            os: "ios aarch64".into(),
            physical_mib: memory,
            cores_active: 6,
            cores_fast: 2,
            ..DeviceId::default()
        }
    }

    fn result(memory: u32, backend: Backend, at: u64) -> Capability {
        Capability {
            device: device(memory),
            app_version: "0.3.1".into(),
            measured_at: at,
            backend,
            quality: ModelWindow::Short,
            ..Capability::default()
        }
    }

    fn setup(memory: u32) -> Setup {
        Setup {
            device: device(memory),
            quality: ModelWindow::Short,
            app_version: "0.3.9".into(),
            backend: None,
            stream: None,
        }
    }

    #[test]
    fn a_result_applies_to_its_device_model_window_and_minor_version() {
        let c = result(3_700, Backend::Cpu { threads: 2 }, 10);
        assert!(setup(3_700).applies(&c), "a patch does not matter");
        assert!(!setup(7_700).applies(&c), "another iPad");
        let mut s = setup(3_700);
        s.quality = ModelWindow::Long;
        assert!(!s.applies(&c), "the other model");
        let mut s = setup(3_700);
        s.app_version = "0.4.0".into();
        assert!(!s.applies(&c), "a new minor version");
        s = setup(3_700);
        s.backend = Some(Backend::CoreMl);
        assert!(!s.applies(&c), "the backend changed: test again");
        s.backend = Some(Backend::Cpu { threads: 4 });
        assert!(s.applies(&c));
    }

    #[test]
    fn a_result_applies_only_to_the_stream_it_was_measured_on() {
        let mut c = result(3_700, Backend::CoreMl, 10);
        c.audio.sample_rate = 48_000;
        c.audio.period_frames = 256;
        let on = |sample_rate, period_frames| Setup {
            stream: Some(Stream {
                sample_rate,
                period_frames,
            }),
            ..setup(3_700)
        };
        assert!(on(48_000, 256).applies(&c));
        assert!(!on(48_000, 64).applies(&c), "a smaller buffer: test again");
        assert!(!on(48_000, 512).applies(&c), "another buffer: test again");
        assert!(!on(44_100, 256).applies(&c), "another rate: test again");
        assert!(setup(3_700).applies(&c), "no audio device: any stream's");
        let older = result(3_700, Backend::CoreMl, 10);
        assert!(
            !on(48_000, 256).applies(&older),
            "a result without its stream"
        );
        let mut store = Store::default();
        store.record(c);
        assert!(!store.tested_on_another_stream(&on(48_000, 256)));
        assert!(store.tested_on_another_stream(&on(48_000, 64)));
        assert!(!store.tested_on_another_stream(&setup(3_700)), "no device");
        let mut newer = on(48_000, 64);
        newer.app_version = "0.4.0".into();
        assert!(
            !store.tested_on_another_stream(&newer),
            "not for the stream"
        );
    }

    #[test]
    fn the_latest_result_of_a_device_and_backend_wins_and_the_other_backend_stays() {
        let mut store = Store::default();
        store.record(result(3_700, Backend::Cpu { threads: 2 }, 10));
        store.record(result(3_700, Backend::CoreMl, 20));
        store.record(result(3_700, Backend::Cpu { threads: 2 }, 30));
        assert_eq!(store.results.len(), 2);
        let mut s = setup(3_700);
        s.backend = Some(Backend::Cpu { threads: 2 });
        assert_eq!(store.applying(&s).map(|c| c.measured_at), Some(30));
        s.backend = Some(Backend::CoreMl);
        assert_eq!(store.applying(&s).map(|c| c.measured_at), Some(20));
    }

    #[test]
    fn at_most_eight_are_kept_the_newest() {
        let mut store = Store::default();
        for i in 0..12u32 {
            store.record(result(1_000 + i, Backend::CoreMl, u64::from(i)));
        }
        assert_eq!(store.results.len(), KEEP);
        assert_eq!(store.results[0].measured_at, 11);
    }

    #[test]
    fn the_file_round_trips() {
        let mut store = Store {
            offered: true,
            asked: vec![Stream {
                sample_rate: 48_000,
                period_frames: 512,
            }],
            results: Vec::new(),
        };
        store.record(result(3_700, Backend::Cpu { threads: 2 }, 5));
        let loaded = read(&write(&store));
        assert_eq!(loaded.store, store);
        assert_eq!(loaded.dropped, 0);
        let older = read(r#"{"version": 1, "offered": true, "results": []}"#);
        assert!(older.store.asked.is_empty(), "a file from before it");
    }

    #[test]
    fn a_broken_entry_or_a_later_version_is_dropped_not_an_error() {
        let ok = serde_json::to_value(result(3_700, Backend::CoreMl, 5)).unwrap();
        let text = json!({
            "version": 1, "offered": true, "future": [1],
            "results": [ok, {"measured_at": "yesterday"}, 7]
        })
        .to_string();
        let loaded = read(&text);
        assert_eq!(loaded.dropped, 2);
        assert_eq!(loaded.store.results.len(), 1);
        assert!(loaded.store.offered);
        let later = read(&json!({"version": 9, "offered": true, "results": [ok]}).to_string());
        assert_eq!(later.dropped, 1);
        assert!(
            later.store.results.is_empty() && later.store.offered,
            "the offer is kept"
        );
        assert_eq!(read("not json"), Loaded::default());
        assert_eq!(read("[1, 2]"), Loaded::default());
    }

    #[test]
    fn a_file_from_before_the_version_field_reads() {
        let c = serde_json::to_value(result(3_700, Backend::CoreMl, 5)).unwrap();
        let loaded = read(&json!({"results": [c]}).to_string());
        assert_eq!(loaded.store.results.len(), 1);
        assert!(!loaded.store.offered);
    }

    #[test]
    fn the_scenarios_survive_the_file() {
        use crate::model::{ScenarioResult, StemMode};
        let mut c = result(3_700, Backend::Cpu { threads: 2 }, 10);
        c.scenarios = vec![ScenarioResult {
            decks: 2,
            stems: StemMode::Offline,
            passed: true,
            ..ScenarioResult::default()
        }];
        let store = Store {
            offered: true,
            results: vec![c],
            ..Store::default()
        };
        let loaded = read(&write(&store));
        assert_eq!(loaded.store, store);
        assert_eq!(loaded.dropped, 0);
    }
}
