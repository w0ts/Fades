//! Timecode control: a deck played from a timecode record on a turntable.
//! The deck's input pair is its live input setting; the engine decodes the
//! record and drives the deck (`fades_engine::timecode`). Here: the
//! settings, the pure rules that turn them into what the engine needs, the
//! worker that builds the record's table off the UI thread, and the
//! monitoring (lock lamp, quality, X/Y scope).

pub(crate) mod calibration;
mod diagnose;
pub(crate) mod dvs_log;
pub(crate) mod exact;
mod run;
pub(crate) mod scope;
pub(crate) mod stability;
pub(crate) mod tuning;

#[cfg(test)]
mod tests;

use fades_engine::timecode as engine;
use fades_engine::timecode::Format;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use fades_engine::DECKS;

pub use run::{DeckMonitor, HeaderTimecode, Runtime};

/// How the record controls the deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    /// The needle's place on the record is the place in the track.
    Absolute,
    /// The record gives the speed and direction only.
    #[default]
    Relative,
    /// The deck plays on its own; the record is ignored.
    Internal,
}

impl Mode {
    #[cfg(test)]
    pub const ALL: [Self; 3] = [Self::Absolute, Self::Relative, Self::Internal];

    /// The next one, as the header's button cycles them.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Absolute => Self::Relative,
            Self::Relative => Self::Internal,
            Self::Internal => Self::Absolute,
        }
    }

    /// The mode a controller value (0 to 1) picks: three equal parts.
    pub fn of_value(value: f32) -> Self {
        match value {
            v if v < 1.0 / 3.0 => Self::Absolute,
            v if v < 2.0 / 3.0 => Self::Relative,
            _ => Self::Internal,
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Absolute => "ABS",
            Self::Relative => "REL",
            Self::Internal => "INT",
        }
    }

    pub fn engine(self) -> engine::Mode {
        match self {
            Self::Absolute => engine::Mode::Absolute,
            Self::Relative => engine::Mode::Relative,
            Self::Internal => engine::Mode::Internal,
        }
    }

    /// The app's name of an engine mode.
    pub fn of_engine(mode: engine::Mode) -> Self {
        match mode {
            engine::Mode::Absolute => Self::Absolute,
            engine::Mode::Relative => Self::Relative,
            engine::Mode::Internal => Self::Internal,
        }
    }
}

/// What a deck does when the needle is lifted: one setting for every deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Lost {
    /// It plays on at its last speed.
    Continue,
    /// It stops.
    #[default]
    Stop,
}

impl Lost {
    pub fn engine(self) -> engine::LostSignal {
        match self {
            Self::Continue => engine::LostSignal::Continue,
            Self::Stop => engine::LostSignal::Stop,
        }
    }
}

/// How an absolute deck follows its needle: one setting for every deck
/// (named by where a needle drop lands, its first use).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum NeedleDrop {
    /// The record's time is the track's time, and only the record moves the
    /// deck (`exact`).
    #[serde(alias = "Time")]
    Exact,
    /// The record side spans the track; cues, loops and SYNC work, and a
    /// needle drop counts from where the deck is. The default: what DJs
    /// expect of a timecode record.
    #[default]
    #[serde(alias = "WholeTrack")]
    Adaptive,
}

impl NeedleDrop {
    pub fn engine(self) -> engine::NeedleMap {
        match self {
            Self::Exact => engine::NeedleMap::Exact,
            Self::Adaptive => engine::NeedleMap::Adaptive,
        }
    }
}

/// Which record a deck reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Record {
    /// Found from the signal; the last one found until then.
    Detect,
    Format(Format),
    /// A name this version does not know: the deck is not driven.
    Unknown,
}

/// One deck's timecode settings, in `Settings::timecode`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)] // independent switches, saved as they are
pub struct DeckTimecode {
    pub on: bool,
    /// The record's short name (`Format::from_name`); empty: detected.
    pub record: String,
    /// The record turns at 45 rpm.
    pub rpm_45: bool,
    pub mode: Mode,
    /// The input is at phono level (a turntable straight in).
    pub phono: bool,
    /// The input's polarity: `None` detects it.
    pub invert: Option<bool>,
    /// The global `TimecodeSettings::lost`, copied in for the deck's panel
    /// like `needle_drop`. Never saved here; read only from earlier files,
    /// which kept it per deck (`TimecodeFile` takes it from there once).
    #[serde(skip_serializing)]
    pub lost: Lost,
    /// The record last detected (its short name) and its speed, used
    /// while the record is detected and until the signal names it again.
    pub detected: String,
    pub detected_45: bool,
    /// The global `TimecodeSettings::needle_drop`, copied in for the
    /// deck's panel (which edits one deck's settings); never saved here.
    #[serde(skip)]
    pub needle_drop: NeedleDrop,
}

impl Default for DeckTimecode {
    fn default() -> Self {
        Self {
            on: false,
            record: String::new(),
            rpm_45: false,
            mode: Mode::Relative,
            phono: false,
            invert: None,
            lost: Lost::default(),
            detected: String::new(),
            detected_45: false,
            needle_drop: NeedleDrop::default(),
        }
    }
}

/// Reads an object field by field: a field that does not read keeps its
/// default, the others are kept.
fn tolerant<T: DeserializeOwned + Default>(value: serde_json::Value) -> T {
    let serde_json::Value::Object(fields) = value else {
        return T::default();
    };
    let mut accepted = serde_json::Map::new();
    for (key, field) in fields {
        let mut trial = accepted.clone();
        trial.insert(key.clone(), field.clone());
        if serde_json::from_value::<T>(serde_json::Value::Object(trial)).is_ok() {
            accepted.insert(key, field);
        }
    }
    serde_json::from_value(serde_json::Value::Object(accepted)).unwrap_or_default()
}

impl DeckTimecode {
    pub fn record(&self) -> Record {
        if self.record.is_empty() {
            Record::Detect
        } else {
            Format::from_name(&self.record).map_or(Record::Unknown, Record::Format)
        }
    }

    /// The record the decoder reads and its speed: the one chosen, or the
    /// one last detected (Traktor side A at 33 before any).
    pub fn reading(&self) -> Option<(Format, bool)> {
        match self.record() {
            Record::Format(f) => Some((f, self.rpm_45)),
            Record::Detect => Some(
                Format::from_name(&self.detected)
                    .map_or((Format::TraktorA, false), |f| (f, self.detected_45)),
            ),
            Record::Unknown => None,
        }
    }

    /// What the engine needs that takes no new decoder, with the global
    /// needle drop and needle lifted settings.
    pub fn engine(&self, needle_drop: NeedleDrop, lost: Lost) -> engine::DeckTimecode {
        engine::DeckTimecode {
            mode: self.mode.engine(),
            lost: lost.engine(),
            needle: needle_drop.engine(),
            ..engine::DeckTimecode::default()
        }
    }
}

/// Every deck's timecode settings.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(from = "TimecodeFile")]
pub struct TimecodeSettings {
    pub decks: [DeckTimecode; DECKS],
    /// How an absolute deck follows its needle, for every deck.
    pub needle_drop: NeedleDrop,
    /// What a deck does when the needle is lifted, for every deck.
    pub lost: Lost,
    /// Each turntable input's calibration (Auto or set by hand).
    pub calibrations: calibration::Calibrations,
    /// How every deck reads its record (the DVS page).
    pub tuning: tuning::DvsTuning,
}

/// `TimecodeSettings` as files hold it, earlier ones included: those kept
/// the needle lifted setting per deck and have no global one.
#[derive(Deserialize)]
#[serde(default)]
struct TimecodeFile {
    #[serde(deserialize_with = "tolerant_decks")]
    decks: [DeckTimecode; DECKS],
    #[serde(deserialize_with = "tolerant_value")]
    needle_drop: NeedleDrop,
    #[serde(deserialize_with = "tolerant_value")]
    lost: Option<Lost>,
    calibrations: calibration::Calibrations,
    #[serde(deserialize_with = "tolerant_fields")]
    tuning: tuning::DvsTuning,
}

impl Default for TimecodeFile {
    fn default() -> Self {
        let TimecodeSettings {
            decks,
            needle_drop,
            calibrations,
            tuning,
            ..
        } = TimecodeSettings::default();
        Self {
            decks,
            needle_drop,
            lost: None,
            calibrations,
            tuning,
        }
    }
}

impl From<TimecodeFile> for TimecodeSettings {
    /// Without a global needle lifted setting, the first DVS deck's saved
    /// one is taken; the per-deck values are then dropped.
    fn from(file: TimecodeFile) -> Self {
        let lost = file.lost.unwrap_or_else(|| {
            file.decks
                .iter()
                .find(|deck| deck.on)
                .map_or_else(Lost::default, |deck| deck.lost)
        });
        Self {
            decks: file.decks.map(|deck| DeckTimecode {
                lost: Lost::default(),
                ..deck
            }),
            needle_drop: file.needle_drop,
            lost,
            calibrations: file.calibrations,
            tuning: file.tuning,
        }
    }
}

/// A value that does not read keeps its default.
fn tolerant_value<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    d: D,
) -> Result<T, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// An object read field by field (`tolerant`).
fn tolerant_fields<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    d: D,
) -> Result<T, D::Error> {
    Ok(tolerant(serde_json::Value::deserialize(d)?))
}

impl TimecodeSettings {
    /// Deck `d`'s settings as its DVS panel and the DVS page edit them:
    /// with the needle drop and needle lifted settings, every deck's,
    /// copied in.
    pub fn panel(&self, d: usize) -> DeckTimecode {
        DeckTimecode {
            needle_drop: self.needle_drop,
            lost: self.lost,
            ..self.decks[d].clone()
        }
    }

    /// A panel's edit of deck `d` taken back: the needle settings go to
    /// every deck; whether the deck is DVS stays the deck type's.
    pub fn take_panel(&mut self, d: usize, deck: DeckTimecode) {
        let on = self.decks[d].on;
        self.needle_drop = deck.needle_drop;
        self.lost = deck.lost;
        self.decks[d] = DeckTimecode {
            on,
            needle_drop: NeedleDrop::default(),
            lost: Lost::default(),
            ..deck
        };
    }
}

/// Each deck read field by field; missing decks are off.
fn tolerant_decks<'de, D: Deserializer<'de>>(d: D) -> Result<[DeckTimecode; DECKS], D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(d)?;
    let mut decks = std::array::from_fn(|_| DeckTimecode::default());
    for (deck, value) in decks.iter_mut().zip(values) {
        *deck = tolerant(value);
    }
    Ok(decks)
}

/// What a deck's decoder is built from: a change of any of them needs a
/// new decoder (and the table of a new record).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub format: Format,
    pub rpm_45: bool,
    pub phono: bool,
    pub invert: Option<bool>,
    pub routing: (u16, u16),
    pub sample_rate: u32,
}

pub use fades_engine::counts_as_playing;

/// The decoder a deck needs, if any: only with the feature on, the deck's
/// timecode on, not a live input, an input pair chosen, a known record and
/// a running engine.
pub fn wanted(
    deck: &DeckTimecode,
    feature_on: bool,
    live: bool,
    routing: Option<(u16, u16)>,
    sample_rate: Option<u32>,
) -> Option<Key> {
    if !feature_on || !deck.on || live {
        return None;
    }
    let (format, rpm_45) = deck.reading()?;
    Some(Key {
        format,
        rpm_45,
        phono: deck.phono,
        invert: deck.invert,
        routing: routing?,
        sample_rate: sample_rate?,
    })
}

/// The decoder settings for `key`.
/// What the deck's END mark says, when it shows: the needle near the label,
/// or past the track's end (absolute, exact: the deck waits there, silent).
pub(crate) fn end_note(state: &engine::TimecodeState) -> Option<&'static str> {
    if state.past_safe {
        Some(
            "The needle is near the label: the deck plays on, its place is not taken from the needle",
        )
    } else if state.past_end {
        Some("The needle is past the end of the track: the deck waits at its end")
    } else {
        None
    }
}

pub fn decoder_config(key: &Key) -> engine::DecoderConfig {
    let mut config = engine::decoder_config(key.format, key.sample_rate, key.rpm_45, key.phono);
    config.invert = key.invert;
    config
}

/// The records a deck can pick, by their maker's names: detected first.
pub fn record_choices() -> Vec<(String, String)> {
    std::iter::once((
        String::new(),
        crate::i18n::tr("Detect from the signal").to_owned(),
    ))
    .chain(Format::ALL.into_iter().map(|f| {
        let def = f.definition();
        (def.name.to_owned(), def.description.to_owned())
    }))
    .collect()
}

/// A record's name as the settings show it.
pub fn record_label(name: &str) -> String {
    match Format::from_name(name) {
        Some(f) => f.definition().description.to_owned(),
        None if name.is_empty() => crate::i18n::tr("Detect from the signal").to_owned(),
        None => format!("{} ({name})", crate::i18n::tr("Unknown record")),
    }
}
