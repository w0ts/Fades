//! Stands in for the timecode decoder in a build without it (the `timecode`
//! feature off): the same names, so that the rest of the engine and the app
//! build unchanged, and nothing behind them. No record is described, no
//! signal is read or made: a decoder here never finds a position, and such
//! a build offers no DVS decks (`crate::TIMECODE`).

use std::sync::Arc;

/// The speed of a record made for 33 rpm, and of one played at 45.
pub const SPEED_33: f64 = 1.0;
pub const SPEED_45: f64 = 1.35;

/// The one description every record has here: no name, and numbers that
/// only keep the sums made from them finite.
static NO_RECORD: Definition = Definition {
    name: "",
    description: "",
    bits: 2,
    resolution: 1000,
    safe: 1,
};

/// What a record's description holds for the callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Definition {
    pub name: &'static str,
    pub description: &'static str,
    pub bits: u32,
    pub resolution: u32,
    pub safe: u32,
}

/// The records a deck can be set to; saved settings may name any of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Serato2A,
    Serato2B,
    SeratoCd,
    TraktorA,
    TraktorB,
    MixvibesV2,
    Mixvibes7Inch,
    PioneerA,
    PioneerB,
    TraktorMk2A,
    TraktorMk2B,
}

impl Format {
    /// No record can be picked or detected in this build.
    pub const ALL: [Format; 0] = [];

    #[must_use]
    pub fn definition(self) -> &'static Definition {
        &NO_RECORD
    }

    /// No name is known here: a saved one is kept as it is and reads as none.
    #[must_use]
    pub fn from_name(_name: &str) -> Option<Format> {
        None
    }
}

/// How much the input is upsampled before decoding: never, here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Upsample {
    #[default]
    Off,
    Twice,
    Four,
}

impl Upsample {
    #[must_use]
    pub fn needed(_sample_rate: u32, _carrier_hz: f64) -> Upsample {
        Upsample::Off
    }

    #[must_use]
    pub fn factor(self) -> usize {
        1
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub sample_rate: u32,
    pub speed: f64,
    pub phono: bool,
    pub invert: Option<bool>,
    pub interpolate: bool,
    pub upsample: Upsample,
}

impl Config {
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            speed: SPEED_33,
            phono: false,
            invert: None,
            interpolate: false,
            upsample: Upsample::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub cycle: u32,
    pub seconds: f64,
    pub age: f64,
    pub past_safe: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Output {
    pub pitch: f64,
    pub forwards: bool,
    pub position: Option<Position>,
    pub valid_bits: u32,
    pub level: f64,
    pub since_last_bit: f64,
    pub inverted: bool,
}

/// What a decoder that hears nothing reports: a record at rest, no signal.
const SILENT: Output = Output {
    pitch: 0.0,
    forwards: true,
    position: None,
    valid_bits: 0,
    level: 0.0,
    since_last_bit: f64::INFINITY,
    inverted: false,
};

/// A record's table: empty here.
#[derive(Debug)]
pub struct Table;

impl Table {
    #[must_use]
    pub fn build(_format: Format) -> Self {
        Self
    }

    #[must_use]
    pub fn definition(&self) -> &'static Definition {
        &NO_RECORD
    }
}

/// A decoder that reads nothing: what it reports never changes.
#[derive(Debug)]
pub struct Timecoder {
    heard: Output,
}

impl Timecoder {
    #[must_use]
    pub fn new(_table: Arc<Table>, _config: Config) -> Self {
        Self { heard: SILENT }
    }

    pub fn process(&mut self, _left: &[f32], _right: &[f32]) -> Output {
        self.heard
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detection {
    pub format: Format,
    pub rpm_45: bool,
    pub inverted: bool,
    pub pitch: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    pub format: Format,
    pub run: u32,
    pub valid_bits: u32,
    pub cycle: Option<u32>,
    pub pitch: f64,
    pub inverted: bool,
}

/// A detector that never recognises a record.
#[derive(Debug)]
pub struct Detector;

impl Detector {
    #[must_use]
    pub fn new(_sample_rate: u32) -> Self {
        Self
    }

    #[must_use]
    pub fn with_tables(_tables: &[Arc<Table>], _sample_rate: u32, _phono: bool) -> Self {
        Self
    }

    pub fn feed(&mut self, _frames: &[f32]) -> Option<Detection> {
        None
    }

    #[must_use]
    pub fn candidates(&self) -> Vec<Candidate> {
        Vec::new()
    }
}

/// A generator of silence.
#[derive(Debug, Clone)]
pub struct Generator {
    range: (u32, u32),
}

impl Generator {
    #[must_use]
    pub fn new(_format: Format, first_cycle: u32, last_cycle: u32) -> Self {
        Self {
            range: (first_cycle, last_cycle),
        }
    }

    #[must_use]
    pub fn with_depth(self, _depth: f64) -> Self {
        self
    }

    #[must_use]
    pub fn with_one_half(self) -> Self {
        self
    }

    #[must_use]
    pub fn range(&self) -> (u32, u32) {
        self.range
    }

    #[must_use]
    pub fn frame(&self, _position: f64) -> (f32, f32) {
        (0.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, Detector, Format, Table, Timecoder};
    use std::sync::Arc;

    #[test]
    fn nothing_is_read_and_no_record_is_known() {
        let table = Arc::new(Table::build(Format::TraktorA));
        let mut decoder = Timecoder::new(table, Config::new(48_000));
        let heard = decoder.process(&[0.5; 256], &[0.5; 256]);
        assert_eq!(heard.position, None);
        assert_eq!(heard.valid_bits, 0);
        assert_eq!(Detector::new(48_000).feed(&[0.5; 256]), None);
        assert!(Format::ALL.is_empty());
        assert_eq!(Format::from_name("anything"), None);
    }
}
