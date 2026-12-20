//! Timecode control: a deck driven by a timecode record or CD on the
//! deck's input pair. The decoder (`fades-timecode`) runs in the render
//! callback, before sync, on the block the input feed delivers; the policy
//! (`policy`) turns its reading into what the deck does.
//!
//! A `TimecodeDeck` is built off the audio thread (its decoder's table can
//! be 17 MB, shared as an `Arc`), sent with `Command::Timecode`, and the
//! one it replaces goes back through the garbage queue, so the table is
//! never freed on the audio thread.

pub mod band;
pub mod correction;
pub(crate) mod drive;
pub mod estimate;
pub mod log;
pub mod policy;
pub mod tuning;
pub mod watch;

use std::sync::Arc;

#[cfg(not(feature = "timecode"))]
mod absent;
#[cfg(not(feature = "timecode"))]
use absent as decoder;
#[cfg(feature = "timecode")]
use fades_timecode as decoder;

pub use decoder::{
    Candidate, Config as DecoderConfig, Detection, Detector, Format, Generator, SPEED_33, SPEED_45,
    Table, Upsample,
};
use decoder::{Output, Timecoder};

pub use band::Margin;
pub use correction::Correction;
pub use estimate::{Estimate, Estimator};
use policy::{DeckView, Drive, Policy, Reading, Settings};
pub use policy::{LostSignal, Mode, NeedleMap, needle_to_track};
pub use tuning::Tuning;

/// What a record holds of its deck between blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hand {
    /// The record started the deck's scratch.
    pub scratching: bool,
    /// The scratch began while the deck played: a hand's move on a playing
    /// record, kept when let go (a start from standstill is not one).
    pub nudging: bool,
    /// The record bent the deck's sync.
    pub bent: bool,
}

/// How strong the record's signal is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Signal {
    /// No bits for 50 ms.
    #[default]
    None,
    /// Bits arrive, but the code does not verify (pitch only).
    Weak,
    /// The code verifies: the position is known.
    Ok,
}

/// The signal is gone after this long without a bit.
const NO_SIGNAL_S: f64 = 0.05;
/// The quality is the share of locked blocks over about this long.
const QUALITY_S: f64 = 1.0;

/// A timecode deck's settings that need no new decoder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckTimecode {
    pub mode: Mode,
    pub lost: LostSignal,
    pub margin: Margin,
    /// Where a needle position puts an absolute deck.
    pub needle: NeedleMap,
    /// The input pair's correction, applied before the decoder and the
    /// scope's tap.
    pub correction: Correction,
    /// The policy's times, every deck's.
    pub tuning: Tuning,
}

impl Default for DeckTimecode {
    fn default() -> Self {
        DeckTimecode {
            mode: Mode::Relative,
            lost: LostSignal::Continue,
            margin: Margin::default(),
            needle: NeedleMap::Exact,
            correction: Correction::NONE,
            tuning: Tuning::default(),
        }
    }
}

/// What a timecode deck shows (in `EngineState`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[allow(clippy::struct_excessive_bools)] // independent flags shown apart on screen
pub struct TimecodeState {
    /// The mode asked for.
    pub requested: Mode,
    /// The mode in effect: always the one asked for (only the User
    /// changes it).
    pub mode: Mode,
    pub signal: Signal,
    /// The record's speed, 1 is normal; negative backward.
    pub pitch: f64,
    pub forwards: bool,
    /// The needle's position on the record, when locked: seconds of play
    /// at the record's speed (33 or 45 rpm).
    pub record_s: Option<f64>,
    /// The needle is near the label.
    pub past_safe: bool,
    /// The needle is past the track's end (absolute, exact): the deck waits
    /// at its end.
    pub past_end: bool,
    /// The signal's peak level (0 to 1).
    pub level: f64,
    /// The share of locked blocks over the last second (0 to 1).
    pub quality: f32,
    /// The input reads as inverted.
    pub inverted: bool,
    /// The needle is lifted and the deck plays on at its last speed.
    pub coasting: bool,
    /// The platter rolls (not handled).
    pub rolling: bool,
    /// A synced deck follows the platter beyond the margin.
    pub following: bool,
    /// The record this deck reads.
    pub format: Option<Format>,
}

/// A deck's timecode decoder, its input pair and its policy.
#[derive(Debug)]
pub struct TimecodeDeck {
    decoder: Timecoder,
    format: Format,
    routing: (u16, u16),
    left: Box<[f32]>,
    right: Box<[f32]>,
    stereo: Box<[f32]>,
    policy: Policy,
    settings: DeckTimecode,
    carrier_hz: f64,
    /// Seconds of play the table's position trails the needle when
    /// playing forward (`bits - 1` cycles).
    trail_s: f64,
    quality: f64,
    out: Option<Output>,
    /// What the record's hand holds of the deck.
    pub(crate) hand: Hand,
    /// The jumps made in the app since the last block.
    user_jumps: u32,
    /// The input is at phono level.
    phono: bool,
}

impl TimecodeDeck {
    /// A timecode deck reading `table`'s record on the input pair
    /// `routing`, for blocks of up to `max_frames`. Allocates: build it off
    /// the audio thread.
    pub fn new(
        table: Arc<Table>,
        config: DecoderConfig,
        routing: (u16, u16),
        settings: DeckTimecode,
        max_frames: usize,
    ) -> Box<Self> {
        let def = table.definition();
        let format = Format::from_name(def.name).unwrap_or(Format::TraktorA);
        let carrier_hz = f64::from(def.resolution) * config.speed;
        let trail_s = f64::from(def.bits - 1) / carrier_hz;
        let policy = Policy::new(&Self::policy_settings(&settings, carrier_hz, format));
        let phono = config.phono;
        Box::new(TimecodeDeck {
            decoder: Timecoder::new(table, config),
            format,
            routing,
            left: vec![0.0; max_frames].into_boxed_slice(),
            right: vec![0.0; max_frames].into_boxed_slice(),
            stereo: vec![0.0; 2 * max_frames].into_boxed_slice(),
            policy,
            settings,
            carrier_hz,
            trail_s,
            quality: 0.0,
            out: None,
            hand: Hand::default(),
            user_jumps: 0,
            phono,
        })
    }

    /// A deck for the engine's own block size (`MAX_BLOCK_FRAMES`).
    pub fn for_engine(
        table: Arc<Table>,
        config: DecoderConfig,
        routing: (u16, u16),
        settings: DeckTimecode,
    ) -> Box<Self> {
        Self::new(table, config, routing, settings, crate::MAX_BLOCK_FRAMES)
    }

    /// The policy's settings. Its times are the record's own: seconds of
    /// play at the record's speed (at 45 rpm the code runs 1.35 times as
    /// fast as at 33, and a second of play is 1.35 seconds of code).
    fn policy_settings(settings: &DeckTimecode, carrier_hz: f64, format: Format) -> Settings {
        let def = format.definition();
        Settings {
            mode: settings.mode,
            lost: settings.lost,
            lead_in_s: lead_in_s(format),
            side_s: f64::from(def.safe) / carrier_hz,
            needle: settings.needle,
            carrier_hz,
            margin: settings.margin,
            tuning: settings.tuning,
        }
    }

    /// The input pair it reads.
    pub fn routing(&self) -> (u16, u16) {
        self.routing
    }

    pub fn settings(&self) -> DeckTimecode {
        self.settings
    }

    pub(crate) fn set_settings(&mut self, settings: DeckTimecode) {
        self.settings = settings;
    }

    /// A command from the app made the deck jump: the policy hears it
    /// with the next block.
    pub(crate) fn set_user_jumped(&mut self) {
        self.user_jumps = self.user_jumps.saturating_add(1);
    }

    /// A jump made in the app waits for the next block's policy.
    pub(crate) fn user_jump_pending(&self) -> bool {
        self.user_jumps > 0
    }

    /// The decoder's output of the last block.
    pub(crate) fn output(&self) -> Option<Output> {
        self.out
    }

    /// The input is at phono level.
    pub(crate) fn phono(&self) -> bool {
        self.phono
    }

    /// The last trusted speed (0 once the platter stopped).
    pub(crate) fn speed(&self) -> f64 {
        self.policy.status().speed
    }

    /// The input pair's block, corrected (`correction`), planar for the
    /// decoder and interleaved for the scope.
    pub(crate) fn read_input(&mut self, feed: Option<&crate::input::InputFeed>, frames: usize) {
        let frames = frames.min(self.left.len());
        let (left, right) = (&mut self.left[..frames], &mut self.right[..frames]);
        if let Some(feed) = feed {
            feed.planar(self.routing, left, right);
        } else {
            left.fill(0.0);
            right.fill(0.0);
        }
        if !self.settings.correction.is_none() {
            self.settings.correction.matrix().apply(left, right);
        }
        for ((frame, l), r) in self.stereo[..2 * frames]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(left.iter())
            .zip(right.iter())
        {
            *frame = [*l, *r];
        }
    }

    /// The interleaved input of the last block (for the scope tap).
    pub(crate) fn stereo_mut(&mut self, frames: usize) -> &mut [f32] {
        let len = (2 * frames).min(self.stereo.len());
        &mut self.stereo[..len]
    }

    /// Decodes the block read by `read_input` and runs the policy.
    pub(crate) fn step(&mut self, frames: usize, deck: &DeckView, dt: f64) -> Drive {
        let frames = frames.min(self.left.len());
        let out = self
            .decoder
            .process(&self.left[..frames], &self.right[..frames]);
        self.out = Some(out);
        let locked = f64::from(u8::from(out.position.is_some()));
        self.quality += (locked - self.quality) * (dt / (QUALITY_S + dt));
        let trail = if out.forwards { self.trail_s } else { 0.0 };
        let reading = Reading {
            pitch: out.pitch,
            since_last_bit: out.since_last_bit,
            record_s: out
                .position
                .map(|p| self.record_time(p.cycle) + trail + out.pitch * p.age),
            read_age_s: out.position.map_or(0.0, |p| p.age),
            valid_bits: out.valid_bits,
            level: out.level,
            past_safe: out.position.is_some_and(|p| p.past_safe),
        };
        let settings = Self::policy_settings(&self.settings, self.carrier_hz, self.format);
        let deck = DeckView {
            user_jumped: std::mem::take(&mut self.user_jumps) > 0,
            ..*deck
        };
        let drive;
        (self.policy, drive) = self.policy.step(&reading, &deck, &settings, dt);
        drive
    }

    /// The record's time at `cycle`: seconds of play at its speed.
    fn record_time(&self, cycle: u32) -> f64 {
        f64::from(cycle) / self.carrier_hz
    }

    /// What it shows.
    pub fn state(&self) -> TimecodeState {
        let status = self.policy.status();
        let Some(out) = self.out else {
            return TimecodeState {
                requested: self.settings.mode,
                mode: status.mode,
                format: Some(self.format),
                ..TimecodeState::default()
            };
        };
        let signal = match (out.position, out.since_last_bit < NO_SIGNAL_S) {
            (Some(_), _) => Signal::Ok,
            (None, true) => Signal::Weak,
            (None, false) => Signal::None,
        };
        TimecodeState {
            requested: self.settings.mode,
            mode: status.mode,
            signal,
            pitch: out.pitch,
            forwards: out.forwards,
            record_s: out.position.map(|p| self.record_time(p.cycle)),
            past_safe: out.position.is_some_and(|p| p.past_safe),
            past_end: status.past_end_s > 0.0,
            level: out.level,
            quality: self.quality as f32,
            inverted: out.inverted,
            coasting: status.coasting,
            rolling: status.rolling,
            following: status.following,
            format: Some(self.format),
        }
    }
}

/// Seconds of record before a track's start, per record (absolute mode).
/// Measured on the User's Traktor MK1 records (recordings 02 and 03, the
/// needle set down at the outer edge): side A's first locked read is
/// 0.007 s into the code, so its lead-in is 0. Side B's recording started
/// later in the code (3.4 s), so it is not measured; neither are the other
/// records: 0 for them too, until a recording says otherwise.
pub fn lead_in_s(_format: Format) -> f64 {
    0.0
}

/// The decoder settings for a record at `rpm_45` on an input at
/// `sample_rate`: the upsampling front end is on only where the rate gives
/// the carrier too few samples per cycle (at 45 rpm and +50 %).
pub fn decoder_config(
    format: Format,
    sample_rate: u32,
    rpm_45: bool,
    phono: bool,
) -> DecoderConfig {
    let speed = if rpm_45 { SPEED_45 } else { SPEED_33 };
    let carrier = f64::from(format.definition().resolution) * speed * 1.5;
    let mut config = DecoderConfig::new(sample_rate);
    config.speed = speed;
    config.phono = phono;
    config.upsample = Upsample::needed(sample_rate, carrier);
    config
}

// They read records made by the decoder's own generator.
#[cfg(all(test, feature = "timecode"))]
mod tests;
