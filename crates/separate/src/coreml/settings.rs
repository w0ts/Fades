//! What the marker file `Documents/coreml-stems.txt` may say besides being
//! there: which processors run the model and at which quality of service the
//! stems thread runs. Words in any order, split by spaces, commas or lines,
//! `key=value` with the key and value in any case: `units=ane`, `qos=background`.
//! Anything else (an empty file, an old marker, a typo) is ignored, so the
//! defaults stay: the processor and the graphics processor, and the thread's
//! own policy (`threads::stem_qos`).

use std::sync::atomic::{AtomicU8, Ordering};

use crate::threads::Qos;

/// The processors Core ML may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Units {
    /// Processor and graphics processor (the default).
    #[default]
    CpuAndGpu,
    /// Processor and neural engine.
    CpuAndNeuralEngine,
    /// Whatever Core ML picks.
    All,
}

impl Units {
    pub const fn name(self) -> &'static str {
        match self {
            Self::CpuAndGpu => "CPUAndGPU",
            Self::CpuAndNeuralEngine => "CPUAndNeuralEngine",
            Self::All => "All",
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::CpuAndGpu => 0,
            Self::CpuAndNeuralEngine => 1,
            Self::All => 2,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            1 => Self::CpuAndNeuralEngine,
            2 => Self::All,
            _ => Self::CpuAndGpu,
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "gpu" | "cpugpu" | "cpuandgpu" => Some(Self::CpuAndGpu),
            "ane" | "neural" | "cpuane" | "cpuandneuralengine" => Some(Self::CpuAndNeuralEngine),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

/// What the marker asked for; `None` is "not said".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Settings {
    pub units: Units,
    pub qos: Option<Qos>,
}

/// The settings in the marker's `text`.
pub fn parse(text: &str) -> Settings {
    let mut settings = Settings::default();
    for word in text.split(|c: char| c.is_whitespace() || c == ',') {
        let Some((key, value)) = word.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim().to_lowercase(), value.trim().to_lowercase());
        match key.as_str() {
            "units" => {
                if let Some(units) = Units::parse(&value) {
                    settings.units = units;
                }
            }
            "qos" => {
                if let Some(qos) = Qos::parse(&value) {
                    settings.qos = Some(qos);
                }
            }
            _ => {}
        }
    }
    settings
}

static UNITS: AtomicU8 = AtomicU8::new(0);

/// Takes the marker's settings from the `Documents` folder: the units are
/// kept for the next model load, the quality of service for the stems
/// thread. No marker, or one that is unreadable: the defaults.
pub fn load(documents: &std::path::Path) -> Settings {
    let text = std::fs::read_to_string(documents.join(super::MARKER)).unwrap_or_default();
    let settings = parse(&text);
    UNITS.store(settings.units.code(), Ordering::Relaxed);
    crate::threads::set_requested_qos(settings.qos);
    settings
}

/// The units the next model load uses.
pub fn units() -> Units {
    Units::from_code(UNITS.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_words_keep_the_defaults() {
        assert_eq!(parse(""), Settings::default());
        assert_eq!(parse("on\n"), Settings::default());
        assert_eq!(Settings::default().units, Units::CpuAndGpu);
        assert_eq!(Settings::default().qos, None);
    }

    #[test]
    fn units_are_read_in_any_case_and_spelling() {
        assert_eq!(parse("units=ane").units, Units::CpuAndNeuralEngine);
        assert_eq!(
            parse("UNITS = ALL").units,
            Units::CpuAndGpu,
            "spaces split a word"
        );
        assert_eq!(parse("Units=All").units, Units::All);
        assert_eq!(parse("units=gpu").units, Units::CpuAndGpu);
    }

    #[test]
    fn words_come_in_any_order_split_by_commas_or_lines() {
        let s = parse("qos=background,units=ane\r\n");
        assert_eq!(s.units, Units::CpuAndNeuralEngine);
        assert_eq!(s.qos, Some(Qos::Background));
    }

    #[test]
    fn what_is_not_understood_is_ignored() {
        let s = parse("units=tpu qos=loud speed=9 units");
        assert_eq!(s, Settings::default());
    }
}
