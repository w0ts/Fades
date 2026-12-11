//! The result of one device test. Every field reads with a default, so a
//! file written by an earlier or later version still loads (`store`).

use serde::{Deserialize, Serialize};

use crate::score::{KeylockQuality, StemModel};

/// Where the stem separation ran.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Backend {
    /// The processor, with this many threads.
    Cpu {
        threads: u8,
    },
    CoreMl,
    DirectMl,
    Cuda,
    /// Any other provider, by its name.
    Other(String),
    /// Not measured (the stem test did not run).
    #[default]
    Unknown,
}

impl Backend {
    /// The backend of a graphics processor reached through the runtime's
    /// provider `name` (`Device::Gpu`).
    pub fn gpu(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "coreml" | "core ml" => Self::CoreMl,
            "directml" => Self::DirectMl,
            "cuda" => Self::Cuda,
            other => Self::Other(other.to_owned()),
        }
    }

    /// The badge: "CPU", "GPU Core ML"; empty when nothing ran.
    pub fn badge(&self) -> String {
        match self {
            Self::Cpu { .. } => "CPU".to_owned(),
            Self::CoreMl => "GPU Core ML".to_owned(),
            Self::DirectMl => "GPU DirectML".to_owned(),
            Self::Cuda => "GPU CUDA".to_owned(),
            Self::Other(name) => format!("GPU {name}"),
            Self::Unknown => String::new(),
        }
    }

    /// Whether two results ran on the same kind of backend (the processor's
    /// thread count does not make another one).
    pub fn same_kind(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Cpu { .. }, Self::Cpu { .. }) => true,
            (a, b) => a == b,
        }
    }
}

/// Which window the stem model runs on: it decides the hop, the time one
/// window of stems has to be made in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ModelWindow {
    Long,
    #[default]
    Short,
}

/// How the audio load was measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MeasuredIn {
    /// In the running audio stream: the real callback, on the device's own
    /// clock, with the test decks rendered inside it and left silent.
    Live,
    /// No audio device: the same decks rendered by the test itself, one
    /// period at a time on the clock. Lighter than the real thing.
    Offline,
    #[default]
    Unknown,
}

/// Which device the result is for.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceId {
    pub platform: String,
    /// The model name, where a safe call gives it.
    pub model: Option<String>,
    pub os: String,
    pub physical_mib: u32,
    pub cores_active: u8,
    pub cores_fast: u8,
}

impl DeviceId {
    /// Whether both are the same machine, as far as a test can tell: the
    /// platform, the system, the memory and the cores. A different iPad, a
    /// new machine or an update of the system asks for a new test.
    pub fn same_device(&self, other: &Self) -> bool {
        self.platform == other.platform
            && self.os == other.os
            && self.physical_mib == other.physical_mib
            && self.cores_active == other.cores_active
            && self.cores_fast == other.cores_fast
    }

    /// The device to show: the model where it is known, else the computer's
    /// platform; nothing for a phone or tablet whose model is unknown (never
    /// a guess).
    pub fn name(&self) -> Option<String> {
        match (&self.model, self.platform.as_str()) {
            (Some(model), _) if !model.is_empty() => Some(model.clone()),
            (_, "macos") => Some("Mac".to_owned()),
            (_, "windows") => Some("Windows PC".to_owned()),
            (_, "linux") => Some("Linux PC".to_owned()),
            _ => None,
        }
    }
}

/// The four audio cases of one keylock engine: the same fields as
/// [`AudioResult`]'s own (which are the Light engine's).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CaseSet {
    pub headroom_pct_2: Option<f32>,
    pub headroom_pct_4: Option<f32>,
    pub headroom_pct_2s: Option<f32>,
    pub headroom_pct_4s: Option<f32>,
    pub dropouts_2: u32,
    pub dropouts_4: u32,
    pub dropouts_2s: u32,
    pub dropouts_4s: u32,
    /// The mean load of the same cases, in percent of a callback's time
    /// (a result from before the mean reads as none).
    pub mean_load_pct_2: Option<f32>,
    pub mean_load_pct_4: Option<f32>,
    pub mean_load_pct_2s: Option<f32>,
    pub mean_load_pct_4s: Option<f32>,
}

impl CaseSet {
    /// Whether any case was measured.
    pub fn measured(&self) -> bool {
        [
            self.headroom_pct_2,
            self.headroom_pct_4,
            self.headroom_pct_2s,
            self.headroom_pct_4s,
        ]
        .iter()
        .any(Option::is_some)
    }
}

/// Phase A: the audio load.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioResult {
    pub measured_in: MeasuredIn,
    pub sample_rate: u32,
    pub period_frames: u32,
    /// How much of the time of a callback was left over, in percent, at the
    /// 99th slowest callback of 2 decks and of 4 decks with keylock and
    /// effects, playing a plain track. `None`: not measured.
    pub headroom_pct_2: Option<f32>,
    pub headroom_pct_4: Option<f32>,
    /// The same with the decks playing stems (the stem layers mixed in):
    /// what live stems cost the audio.
    pub headroom_pct_2s: Option<f32>,
    pub headroom_pct_4s: Option<f32>,
    /// Callbacks that took longer than their period, plus the device's own
    /// stream errors and stalls, in the 2 decks run and the 4 decks run.
    pub dropouts_2: u32,
    pub dropouts_4: u32,
    pub dropouts_2s: u32,
    pub dropouts_4s: u32,
    /// The mean load of the same cases, in percent of a callback's time
    /// (a result from before the mean reads as none).
    pub mean_load_pct_2: Option<f32>,
    pub mean_load_pct_4: Option<f32>,
    pub mean_load_pct_2s: Option<f32>,
    pub mean_load_pct_4s: Option<f32>,
    /// The slowest callback of the 4 decks run, in milliseconds.
    pub worst_ms_4: f32,
    /// Dropouts while the stem windows ran with the 4 decks playing. `None`:
    /// not measured (offline, or the stem test did not run).
    pub dropouts_while_separating: Option<u32>,
    /// The same four cases on the fine keylock. The fields above are the light
    /// keylock's (a result from before the keylock cases has only those, and
    /// this one reads as not measured).
    pub fine: CaseSet,
}

impl AudioResult {
    /// The light keylock's four cases.
    pub fn light_set(&self) -> CaseSet {
        CaseSet {
            headroom_pct_2: self.headroom_pct_2,
            headroom_pct_4: self.headroom_pct_4,
            headroom_pct_2s: self.headroom_pct_2s,
            headroom_pct_4s: self.headroom_pct_4s,
            dropouts_2: self.dropouts_2,
            dropouts_4: self.dropouts_4,
            dropouts_2s: self.dropouts_2s,
            dropouts_4s: self.dropouts_4s,
            mean_load_pct_2: self.mean_load_pct_2,
            mean_load_pct_4: self.mean_load_pct_4,
            mean_load_pct_2s: self.mean_load_pct_2s,
            mean_load_pct_4s: self.mean_load_pct_4s,
        }
    }

    /// This result with `set` as its four cases.
    #[must_use]
    pub fn with_set(&self, set: &CaseSet) -> Self {
        Self {
            headroom_pct_2: set.headroom_pct_2,
            headroom_pct_4: set.headroom_pct_4,
            headroom_pct_2s: set.headroom_pct_2s,
            headroom_pct_4s: set.headroom_pct_4s,
            dropouts_2: set.dropouts_2,
            dropouts_4: set.dropouts_4,
            dropouts_2s: set.dropouts_2s,
            dropouts_4s: set.dropouts_4s,
            mean_load_pct_2: set.mean_load_pct_2,
            mean_load_pct_4: set.mean_load_pct_4,
            mean_load_pct_2s: set.mean_load_pct_2s,
            mean_load_pct_4s: set.mean_load_pct_4s,
            ..self.clone()
        }
    }
}

/// Why a part of the stem test did not run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Skipped {
    /// The stem model is not on the device (the test never downloads it).
    NoModel,
    /// One window of one deck already takes more than the time it has: the
    /// bigger runs would only be slower.
    TooSlow,
    /// Not enough memory to run it safely.
    NotEnoughMemory,
    Cancelled,
    /// Stems cannot run here (the system is too old, or the runtime is
    /// missing).
    Unsupported,
    /// The model did not load, or a window failed.
    Failed(String),
}

/// Phase B: the stem separation.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StemsResult {
    /// Seconds to load the model.
    pub load_s: Option<f32>,
    /// Seconds per window when the one worker serves 1, 2 and 4 decks.
    pub window_s: [Option<f32>; 3],
    /// Why part of the test did not run (the windows of 2 or 4 decks, or all).
    pub skipped: Option<Skipped>,
    /// The mean of the last three windows over the mean of the first three:
    /// above 1 the device slowed down while it ran.
    pub thermal_ratio: Option<f32>,
}

/// Phase C: memory.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryResult {
    /// The least the system still allowed the app (MiB) during the test, with
    /// 4 decks and stems loaded and a separation running. `None`: the system
    /// does not tell (computers): no limit.
    pub free_mib: Option<u32>,
    /// The app's footprint at its highest during the test (MiB).
    pub footprint_peak_mib: Option<u32>,
}

/// One device test.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Capability {
    pub device: DeviceId,
    pub app_version: String,
    /// Seconds since 1970 (UTC).
    pub measured_at: u64,
    pub backend: Backend,
    pub quality: ModelWindow,
    /// The hop of that window in seconds: the time to separate one window of
    /// a deck playing at its normal speed.
    pub hop_s: f32,
    pub audio: AudioResult,
    pub stems: StemsResult,
    pub memory: MemoryResult,
    /// The scenario grid's results (decks x stem mode x keylock). Empty in a
    /// file from before the grid: the limits then come from the old fields.
    #[serde(deserialize_with = "tolerant_list")]
    pub scenarios: Vec<ScenarioResult>,
    /// What the stem bench chose and measured; `None`: not run.
    #[serde(deserialize_with = "tolerant_one")]
    pub stem_bench: Option<StemBench>,
    /// Every model the bench measured, Best first (the one in `stem_bench`
    /// too). Empty in a file from before both were run: only `stem_bench`.
    #[serde(deserialize_with = "tolerant_list")]
    pub stem_benches: Vec<StemBench>,
}

/// Reads a list entry by entry: one that does not read (a later version's
/// variant) is dropped, the rest stay.
fn tolerant_list<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let values = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(values
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

/// Reads a value that is `None` when it does not read.
fn tolerant_one<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
}

/// What the stems of a scenario are doing.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub enum StemMode {
    /// Plain tracks, no stems.
    #[default]
    None,
    /// Stem files playing (the stem layers mixed in).
    Offline,
    /// Live separation running as well.
    Realtime,
}

/// The saved outcome of one scenario of the grid.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScenarioResult {
    pub decks: u8,
    pub stems: StemMode,
    /// Stored as `Light` (the interface calls it Fast).
    pub keylock: KeylockQuality,
    pub passed: bool,
    pub headroom_pct: f32,
    /// The mean load of the callbacks, in percent; `None` in a file saved
    /// before it was recorded.
    pub avg_load_pct: Option<f32>,
    /// The slowest callback's load, in percent of its time (over 100 when
    /// it ran late); `None` in a file saved before it was recorded.
    pub max_load_pct: Option<f32>,
    pub dropouts: u32,
    pub worst_ms: f32,
    /// Seconds one window of one deck took (realtime scenarios): for
    /// information.
    pub window_s: Option<f32>,
    /// The least seconds of ready stems ahead of a playhead (realtime
    /// scenarios); `None`: not measured.
    pub min_stem_buffer_s: Option<f32>,
    /// Seconds the slowest deck waited from play to its first stems
    /// (realtime scenarios), for information; `None`: not measured, or a
    /// file saved before it was recorded.
    pub first_stems_s: Option<f32>,
    /// The app's footprint at its highest during the scenario (MiB).
    pub footprint_mib: Option<u32>,
    /// The scenario failed once and was run again.
    pub retried: bool,
}

impl Default for ScenarioResult {
    fn default() -> Self {
        Self {
            decks: 1,
            stems: StemMode::None,
            keylock: KeylockQuality::Light,
            passed: false,
            headroom_pct: 0.0,
            avg_load_pct: None,
            max_load_pct: None,
            dropouts: 0,
            worst_ms: 0.0,
            window_s: None,
            min_stem_buffer_s: None,
            first_stems_s: None,
            footprint_mib: None,
            retried: false,
        }
    }
}

/// Where the stems of the bench ran: the graphics processor when it gives a
/// valid result, else the processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BenchBackend {
    Gpu,
    #[default]
    Cpu,
}

/// The stem bench's result.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StemBench {
    pub backend: BenchBackend,
    pub model: StemModel,
    /// Seconds one window of one deck took on the chosen backend.
    pub window_s: f32,
    pub hop_s: f32,
    /// The graphics processor's match against the reference, in dB.
    pub gpu_valid_db: Option<f32>,
    /// The processor's window; never recorded when a graphics processor
    /// validated.
    pub cpu_window_s: Option<f32>,
}

/// The headroom in percent of a callback whose 99th slowest took
/// `p99_permille` of its period (a thousandth is one tenth of a percent).
pub fn headroom_pct(p99_permille: u64) -> f32 {
    (100.0 - p99_permille as f32 / 10.0).clamp(0.0, 100.0)
}

/// The mean load in percent of a callback whose mean took `mean_permille`
/// of its period.
pub fn mean_load_pct(mean_permille: u64) -> f32 {
    (mean_permille as f32 / 10.0).clamp(0.0, 100.0)
}

/// The load of a callback that took `worst_ms` of its `period_ms`, in
/// percent: over 100 when it ran late.
pub fn max_load_pct(worst_ms: f32, period_ms: f32) -> f32 {
    if period_ms > 0.0 {
        (worst_ms / period_ms * 100.0).max(0.0)
    } else {
        0.0
    }
}

/// The load in percent of a callback's time that a headroom leaves
/// unused is `100 - headroom`: what the bars show.
pub fn load_pct(headroom_pct: f32) -> f32 {
    (100.0 - headroom_pct).clamp(0.0, 100.0)
}

/// "9 Dec 2026" from seconds since 1970 (UTC).
pub fn date(seconds: u64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    // Days since 1970-01-01 to a civil date (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let name = MONTHS[usize::try_from(month - 1).unwrap_or(0).min(11)];
    format!("{day} {name} {year}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_date_is_the_calendar_one() {
        assert_eq!(date(0), "1 Jan 1970");
        assert_eq!(date(1_796_774_400), "9 Dec 2026");
        assert_eq!(date(951_782_400), "29 Feb 2000", "a leap day");
    }

    #[test]
    fn load_is_what_the_headroom_does_not_leave() {
        assert!((load_pct(92.0) - 8.0).abs() < 1e-4);
        assert_eq!(load_pct(120.0), 0.0);
    }

    #[test]
    fn a_device_never_reads_as_a_guess() {
        let ios = DeviceId {
            platform: "ios".into(),
            ..DeviceId::default()
        };
        assert_eq!(ios.name(), None);
        let ipad = DeviceId {
            model: Some("iPad13,18".into()),
            ..ios
        };
        assert_eq!(ipad.name().as_deref(), Some("iPad13,18"));
        let mac = DeviceId {
            platform: "macos".into(),
            ..DeviceId::default()
        };
        assert_eq!(mac.name().as_deref(), Some("Mac"));
        assert_eq!(Backend::CoreMl.badge(), "GPU Core ML");
        assert_eq!(Backend::Cpu { threads: 2 }.badge(), "CPU");
    }

    #[test]
    fn headroom_is_what_the_slowest_one_percent_leaves() {
        assert!((headroom_pct(620) - 38.0).abs() < 1e-4);
        assert_eq!(headroom_pct(1_000), 0.0);
        assert_eq!(headroom_pct(2_300), 0.0, "never below nothing");
        assert_eq!(headroom_pct(0), 100.0);
    }

    #[test]
    fn a_processors_thread_count_does_not_make_another_backend() {
        let a = Backend::Cpu { threads: 2 };
        assert!(a.same_kind(&Backend::Cpu { threads: 6 }));
        assert!(!a.same_kind(&Backend::CoreMl));
        assert_eq!(Backend::gpu("CoreML"), Backend::CoreMl);
        assert_eq!(Backend::gpu("Metal2"), Backend::Other("metal2".into()));
    }

    #[test]
    fn the_same_device_is_the_same_system_memory_and_cores() {
        let ipad = DeviceId {
            platform: "ios".into(),
            os: "ios aarch64".into(),
            physical_mib: 3_700,
            cores_active: 6,
            cores_fast: 2,
            ..DeviceId::default()
        };
        assert!(ipad.same_device(&ipad.clone()));
        let other = DeviceId {
            physical_mib: 7_700,
            ..ipad.clone()
        };
        assert!(!ipad.same_device(&other));
        assert_eq!(ipad.name(), None);
    }

    #[test]
    fn a_result_with_missing_fields_still_reads() {
        let c: Capability = serde_json::from_str(r#"{"hop_s": 2.9, "future": 1}"#).unwrap();
        assert!((c.hop_s - 2.9).abs() < 1e-6);
        assert_eq!(c.audio, AudioResult::default());
        assert_eq!(c.backend, Backend::Unknown);
    }

    #[test]
    fn the_wait_for_the_first_stems_survives_the_file_and_an_older_one_has_none() {
        let live = ScenarioResult {
            decks: 2,
            stems: StemMode::Realtime,
            min_stem_buffer_s: Some(2.4),
            first_stems_s: Some(1.4),
            ..ScenarioResult::default()
        };
        let text = serde_json::to_string(&live).unwrap();
        let back: ScenarioResult = serde_json::from_str(&text).unwrap();
        assert_eq!(back, live);
        let older: ScenarioResult =
            serde_json::from_str(r#"{"decks": 2, "stems": "Realtime", "min_stem_buffer_s": 0.4}"#)
                .unwrap();
        assert_eq!(older.first_stems_s, None);
        assert_eq!(older.min_stem_buffer_s, Some(0.4));
    }
}
