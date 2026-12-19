//! Each turntable input's calibration: the correction that brings its two
//! channels to the same level and a quarter turn apart
//! (`fades_engine::timecode::Correction`), stored per input pair in
//! `TimecodeSettings::calibrations`, measured while the record plays or
//! set by hand.
//!
//! Fades measures each input by itself once per session, the first time its
//! record is read and plays steadily (`plays_steadily`). An input set by hand
//! is left alone, and a measure that cannot finish keeps what was saved.
//!
//! Auto measures about two seconds of the deck's input while the record
//! turns and the decoder reads it, then stores the correction. It refuses
//! without a signal or with the record not turning, and stops if the
//! signal goes meanwhile.

use fades_engine::timecode::{
    Correction, Estimator, Format, SPEED_33, SPEED_45, Signal, TimecodeState,
};
use serde::{Deserialize, Deserializer, Serialize};

use super::stability::{Grade, Stability};

/// One input pair's calibration, as saved.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InputCalibration {
    /// The input pair (left, right), counted from 0.
    pub input: (u16, u16),
    /// How much the right channel is raised against the left, in dB.
    pub balance_db: f32,
    /// How far the channels were from a quarter turn apart, in degrees.
    pub phase_deg: f32,
    /// Set by hand: Fades does not measure it by itself. Files from before
    /// this was kept read as measured.
    pub by_hand: bool,
}

impl InputCalibration {
    pub fn correction(&self) -> Correction {
        Correction {
            balance_db: self.balance_db,
            phase_deg: self.phase_deg,
        }
        .clamped()
    }
}

/// Every input's calibration; an input not listed has none.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(transparent)]
pub struct Calibrations(Vec<InputCalibration>);

impl Calibrations {
    /// The correction of `input` (none when it has no calibration).
    pub fn get(&self, input: Option<(u16, u16)>) -> Correction {
        input
            .and_then(|input| self.0.iter().find(|c| c.input == input))
            .map_or(Correction::NONE, InputCalibration::correction)
    }

    /// Every input's calibration, in the order they were made.
    pub fn all(&self) -> &[InputCalibration] {
        &self.0
    }

    /// Whether `input`'s correction was set by hand.
    pub fn by_hand(&self, input: (u16, u16)) -> bool {
        self.0.iter().any(|c| c.input == input && c.by_hand)
    }

    /// `input`'s correction as measured.
    #[must_use]
    pub fn measured(&self, input: (u16, u16), correction: Correction) -> Self {
        self.with(input, correction, false)
    }

    /// `input`'s correction as set by hand; none is a reset, after which
    /// Fades measures the input again.
    #[must_use]
    pub fn set_by_hand(&self, input: (u16, u16), correction: Correction) -> Self {
        self.with(input, correction, true)
    }

    /// `input`'s correction, clamped; no correction removes its entry.
    fn with(&self, input: (u16, u16), correction: Correction, by_hand: bool) -> Self {
        let correction = correction.clamped();
        let others = self.0.iter().filter(|c| c.input != input).copied();
        let entry = (!correction.is_none()).then_some(InputCalibration {
            input,
            balance_db: correction.balance_db,
            phase_deg: correction.phase_deg,
            by_hand,
        });
        Self(others.chain(entry).collect())
    }
}

/// Each entry read field by field; an entry that is not an object is left
/// out. Files from before calibrations have none.
impl<'de> Deserialize<'de> for Calibrations {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        let serde_json::Value::Array(entries) = value else {
            return Ok(Self::default());
        };
        let mut list: Vec<InputCalibration> = Vec::new();
        for entry in entries.into_iter().filter(serde_json::Value::is_object) {
            let calibration: InputCalibration = super::tolerant(entry);
            if !list.iter().any(|c| c.input == calibration.input) {
                list.push(calibration);
            }
        }
        Ok(Self(list))
    }
}

/// How long Auto measures, in seconds.
pub const MEASURE_S: f64 = 2.0;
/// The record turns when its speed is at least this share of normal.
const MIN_TURNING: f64 = 0.5;

/// Why Auto did not, or could not finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NoSignal,
    NotTurning,
    /// The signal went or the record stopped while measuring.
    Lost,
    /// A channel nearly silent, or both nearly the same signal.
    Uncorrectable,
}

impl Refusal {
    pub fn text(self) -> &'static str {
        match self {
            Self::NoSignal => "No signal: play the record, then Auto",
            Self::NotTurning => "The record is not turning: play it, then Auto",
            Self::Lost => "Stopped: the signal went while measuring",
            Self::Uncorrectable => "Cannot correct: check the cables and the cartridge",
        }
    }
}

/// Whether the input can be measured now: the decoder hears the record's
/// bits (locked, or its speed read) and the record turns.
pub fn readable(state: Option<&TimecodeState>) -> Result<(), Refusal> {
    let Some(state) = state.filter(|s| s.signal != Signal::None) else {
        return Err(Refusal::NoSignal);
    };
    if state.pitch.abs() < MIN_TURNING {
        return Err(Refusal::NotTurning);
    }
    Ok(())
}

/// Whether Fades can measure the input by itself now: the record's code is
/// read and it plays steadily, not scratched, stopping or just set down.
pub(super) fn plays_steadily(state: Option<&TimecodeState>, stability: Option<Stability>) -> bool {
    readable(state).is_ok()
        && state.is_some_and(|s| s.signal == Signal::Ok)
        && stability.is_some_and(|s| s.grade() == Grade::Steady)
}

/// The record's tone in cycles per input frame, at the speed read.
pub fn cycles_per_frame(format: Format, rpm_45: bool, pitch: f64, sample_rate: u32) -> f64 {
    let speed = if rpm_45 { SPEED_45 } else { SPEED_33 };
    f64::from(format.definition().resolution) * speed * pitch.abs() / f64::from(sample_rate)
}

/// Auto at work on one deck.
#[derive(Debug, Clone)]
pub struct Measure {
    pub input: (u16, u16),
    /// Auto was pressed; otherwise Fades measures by itself.
    pub asked: bool,
    estimator: Estimator,
    /// The frames that make the measure.
    needed: usize,
}

/// Where a measure stands after a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Measuring,
    Done(Correction),
    Refused(Refusal),
}

impl Measure {
    pub fn new(input: (u16, u16), sample_rate: u32, asked: bool) -> Self {
        Self {
            input,
            asked,
            estimator: Estimator::default(),
            needed: (MEASURE_S * f64::from(sample_rate)) as usize,
        }
    }

    /// The share measured (0 to 1).
    pub fn progress(&self) -> f32 {
        (self.estimator.frames() as f32 / self.needed.max(1) as f32).min(1.0)
    }

    /// Input frames as the decoder got them, `applied` being the correction
    /// they went through: measured as they came in.
    pub fn feed(&mut self, stereo: &[f32], applied: Correction, cycles_per_frame: f64) {
        if applied.is_none() {
            self.estimator.feed(stereo, cycles_per_frame);
            return;
        }
        let undo = applied.matrix().inverse();
        let raw: Vec<f32> = stereo
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[l, r]| {
                let (l, r) = undo.frame((l, r));
                [l, r]
            })
            .collect();
        self.estimator.feed(&raw, cycles_per_frame);
    }

    /// After a frame's input: the result once measured, a refusal when the
    /// signal is not (or no longer) readable.
    pub fn step(&self, state: Option<&TimecodeState>) -> Step {
        if let Err(refusal) = readable(state) {
            let started = self.estimator.frames() > 0;
            return Step::Refused(if started { Refusal::Lost } else { refusal });
        }
        if self.estimator.frames() < self.needed {
            return Step::Measuring;
        }
        match self.estimator.estimate().and_then(|e| e.correction()) {
            Some(correction) => Step::Done(correction),
            None => Step::Refused(Refusal::Uncorrectable),
        }
    }
}

/// A calibration asked for in a deck's DVS panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Calibrate {
    /// Measure the input while the record plays.
    Auto,
    /// This correction for the deck's input (none: reset).
    Set(Correction),
}

/// What the panel shows of Auto.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum AutoView {
    #[default]
    Idle,
    /// Measuring, this share done.
    Measuring(f32),
    Done,
    Refused(Refusal),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_input_without_a_calibration_has_no_correction() {
        let c = Calibrations::default();
        assert!(c.get(Some((0, 1))).is_none());
        assert!(c.get(None).is_none());
        let set = Correction {
            balance_db: 3.0,
            phase_deg: 40.0,
        };
        let c = c.measured((2, 3), set);
        assert_eq!(c.get(Some((2, 3))), set);
        assert!(c.get(Some((0, 1))).is_none(), "per input");
        let c = c.measured((2, 3), Correction::NONE);
        assert_eq!(c, Calibrations::default(), "reset removes it");
    }

    #[test]
    fn calibrations_read_field_by_field_and_old_files_have_none() {
        let read: Calibrations = serde_json::from_str(
            r#"[{"input": [2, 3], "balance_db": "loud", "phase_deg": 30.0},
                 7, {"input": [0, 1], "balance_db": 1.5}]"#,
        )
        .unwrap();
        assert_eq!(read.get(Some((2, 3))).phase_deg, 30.0);
        assert_eq!(read.get(Some((2, 3))).balance_db, 0.0);
        assert_eq!(read.get(Some((0, 1))).balance_db, 1.5);
        let none: Calibrations = serde_json::from_str("{}").unwrap();
        assert_eq!(none, Calibrations::default());
        let back: Calibrations =
            serde_json::from_str(&serde_json::to_string(&read).unwrap()).unwrap();
        assert_eq!(back, read);
    }

    #[test]
    fn set_by_hand_stays_so_until_measured_or_reset() {
        let set = Correction {
            balance_db: 3.0,
            phase_deg: 40.0,
        };
        let c = Calibrations::default().set_by_hand((0, 1), set);
        assert!(c.by_hand((0, 1)) && !c.by_hand((2, 3)));
        let back: Calibrations = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c, "kept in the settings");
        assert!(!c.measured((0, 1), set).by_hand((0, 1)), "Auto");
        let reset = c.set_by_hand((0, 1), Correction::NONE);
        assert!(!reset.by_hand((0, 1)), "a reset");
        let before: Calibrations =
            serde_json::from_str(r#"[{"input": [0, 1], "balance_db": 1.5}]"#).unwrap();
        assert!(!before.by_hand((0, 1)), "an earlier file");
    }

    #[test]
    fn only_a_record_read_and_steady_is_measured_by_itself() {
        let reading = |signal, pitch| TimecodeState {
            signal,
            pitch,
            ..TimecodeState::default()
        };
        let wobble = |steady| {
            Some(Stability {
                wobble: 1.0 - steady,
                steady,
            })
        };
        let playing = reading(Signal::Ok, 1.0);
        assert!(plays_steadily(Some(&playing), wobble(1.0)));
        assert!(!plays_steadily(Some(&playing), wobble(0.5)), "scratched");
        assert!(!plays_steadily(Some(&playing), None), "just set down");
        let weak = reading(Signal::Weak, 1.0);
        assert!(!plays_steadily(Some(&weak), wobble(1.0)), "not read");
        let slow = reading(Signal::Ok, 0.2);
        assert!(!plays_steadily(Some(&slow), wobble(1.0)), "stopping");
        assert!(!plays_steadily(None, wobble(1.0)));
    }

    #[test]
    fn auto_needs_a_turning_record() {
        let reading = |signal, pitch| TimecodeState {
            signal,
            pitch,
            ..TimecodeState::default()
        };
        assert_eq!(readable(None), Err(Refusal::NoSignal));
        assert_eq!(
            readable(Some(&reading(Signal::None, 1.0))),
            Err(Refusal::NoSignal)
        );
        assert_eq!(
            readable(Some(&reading(Signal::Ok, 0.1))),
            Err(Refusal::NotTurning)
        );
        assert_eq!(readable(Some(&reading(Signal::Weak, -1.0))), Ok(()));
        let measure = Measure::new((0, 1), 44_100, true);
        assert_eq!(
            measure.step(Some(&reading(Signal::Ok, 0.0))),
            Step::Refused(Refusal::NotTurning)
        );
        assert_eq!(
            measure.step(Some(&reading(Signal::Ok, 1.0))),
            Step::Measuring
        );
    }

    #[test]
    fn the_tone_s_frequency_follows_the_record_and_its_speed() {
        let res = f64::from(Format::TraktorA.definition().resolution);
        let at_33 = cycles_per_frame(Format::TraktorA, false, -1.0, 44_100);
        assert!((at_33 - res / 44_100.0).abs() < 1e-12);
        let at_45 = cycles_per_frame(Format::TraktorA, true, 1.0, 44_100);
        assert!((at_45 / at_33 - SPEED_45).abs() < 1e-9);
    }
}
