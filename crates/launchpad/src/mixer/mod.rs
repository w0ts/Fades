//! The mixer page: each of the 8 pad columns is one track; up / down
//! switch the bank, tracks 1-8 / 9-16. It opens on the overview, and the
//! scene buttons (top to bottom) switch to the sub modes: 1 volume, 2 pan,
//! 3 delay send, 4 reverb send, 5 chorus send; 6, 7 and 8 the mute, solo
//! and cue screen.
//!
//! The overview, a pad row per thing from the top: volume, pan, delay,
//! reverb, chorus (each in its fader's colour, a press opens that sub
//! mode), mute (green, dim when muted), solo (blue when soloed, dim when
//! not), cue (pink when cued, dim when not; a tap pair toggles it). With
//! the Digitone's track cue the solo pads are cue pads (purple when cued,
//! dim when not; one press toggles it), on the overview and the mute /
//! solo / cue screen alike.
//!
//! The fader views are 8-pad faders (the bottom pad is 0 and lights
//! nothing), pan a bar from the centre pair out to the value. The mute,
//! solo and cue screen is on / off buttons for all 16 tracks in the lower
//! six pad rows: from the top mute 1-8, mute 9-16, solo 1-8, solo 9-16,
//! cue 1-8, cue 9-16, whatever the bank.
//!
//! The faders are slow faders: a pad pressed is only remembered, and
//! while it is held it steps through ten colours, one every 0.2 s. Let
//! go, the fader travels to that pad's step: the time held (up to 2 s)
//! picks how long a sweep of the whole range takes, from at once to 40 s.
//! The slide writes as it moves, keeps running when the view, the bank or
//! the page changes, is replaced by a new one on the same track and
//! fader, and stops when the Digitone's value leaves the path it travelled
//! (its own knob moved it). The values come from MIXER, so the faders move
//! when the Digitone's values do.

mod cue;
mod frame;
mod press;
mod slides;
mod views;

#[cfg(test)]
mod tests;

pub use views::View;

use crate::act::{Act, ActKind};
use crate::live::types::{self, MixParam};

/// How many tracks the Digitone's cue takes at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CueWidth {
    /// Several (the multi-track cue, or not known to be refused).
    Several,
    /// One at a time: it refused several.
    One,
}

/// Pad columns: tracks a bank.
pub const COLUMNS: u8 = 8;
/// Tracks 1-8, 9-16.
pub const BANKS: u8 = 2;
/// The host reads MIXER this often while the page is shown.
pub const READ_MS: u32 = 300;

/// The mixer's own button: mint, its third when not shown.
pub const COLOR_BUTTON: u8 = 29;
pub const COLOR_BUTTON_DIM: u8 = 31;
/// The faders' colours: volume, pan, the three sends.
pub const COLOR_VOL: u8 = 25;
pub const COLOR_PAN: u8 = 17;
pub const COLOR_SEND: u8 = 50;
/// ... their thirds (the empty part of a fader, a scene button off).
pub const COLOR_VOL_DIM: u8 = 27;
pub const COLOR_PAN_DIM: u8 = 19;
pub const COLOR_SEND_DIM: u8 = 51;
/// A send's scene button while its view is shown.
pub const COLOR_SEND_ON: u8 = 48;
/// Mute: green, its third when muted.
pub const COLOR_UNMUTED: u8 = 21;
pub const COLOR_MUTED: u8 = 23;
/// Solo: blue when soloed, its third when not.
pub const COLOR_SOLO: u8 = 45;
pub const COLOR_NOSOLO: u8 = 47;
/// Cue: pink when cued, its third when not.
pub const COLOR_CUE: u8 = 53;
pub const COLOR_NOCUE: u8 = 55;
/// A solo pad that cues (the Digitone has the track cue): purple when the
/// track is cued, its third when not; scene 7's purple outside the mixer.
pub const COLOR_SOLO_CUE: u8 = 48;
pub const COLOR_SOLO_NOCUE: u8 = 51;

/// After a cue press the Digitone's status is not believed this long (its
/// answer to CUE SET is).
pub const CUE_HOLD_MS: u32 = 800;
/// The same cue pad pressed twice within this (press to press) toggles
/// the track's cue.
pub const CUE_TAP_MS: u32 = 400;
/// The overview's cue row: the bottom one.
pub const CUE_ROW: u8 = 0;

/// The time held picks one of this many sweep times and colours ...
pub const HOLD_STEPS: u32 = 10;
/// ... one every this many ms.
pub const HOLD_STEP_MS: u32 = 200;
/// A slide moves this often ...
pub const SLIDE_TICK_MS: u32 = 100;
/// ... and its first step, taken at the release, is this long.
pub const SLIDE_FIRST_MS: u32 = 50;
/// Slides at once; one more replaces the oldest.
pub const SLIDES: usize = 16;
/// After a press, the Digitone's older reading does not put the fader
/// back for this long (its write applies at its next pass).
pub const HOLD_MS: u32 = 400;

const PAD_ROWS: u8 = 8;
/// The overview's rows from the top: 0 volume .. 4 chorus, 5 mute, 6 solo.
const OVERVIEW_LAST_VALUE_ROW: u8 = 4;
const OVERVIEW_MUTE_ROW: u8 = 5;
const OVERVIEW_SOLO_ROW: u8 = 6;
/// The mute / solo / cue screen's rows: the lower six.
const MUTE_SOLO_ROWS: u8 = 6;

/// What a press asks the Digitone to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    /// MIXER SET: track 0..15, the parameter, 0..127.
    Value {
        track: u8,
        param: MixParam,
        value: u8,
    },
    /// MUTE SET: the whole new mute mask, bit t = track t. Never a solo
    /// mask: the Launchpad does not solo the Digitone.
    Mask { mask: u16 },
    /// The whole new cue mask (bit t = track t), mode 0 off, 1 dim, 2
    /// bright.
    Cue { mask: u16, mode: u8 },
}

/// What a solo pad press does (`Mixer::solo_cue_press`): it cues, or the
/// Digitone's cue is not there and nothing goes out. Never a solo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoloPad {
    /// The track's cue toggled: the whole new cue mask.
    Cue(Write),
    /// No cue on the Digitone now (no protocol 14 status, or its cue
    /// stream lost): nothing is written.
    NotReady,
}

impl Write {
    /// The act that carries it (`Mix`, `Mute` or `Cue`).
    pub fn act(self) -> Act {
        match self {
            Self::Value {
                track,
                param,
                value,
            } => Act {
                vel: value,
                op: param as u8,
                ..Act::new(ActKind::Mix, track, 0)
            },
            Self::Mask { mask } => Act {
                step: (mask >> 8) as u8,
                ..Act::new(ActKind::Mute, 0, mask as u8)
            },
            Self::Cue { mask, mode } => Act {
                vel: mode,
                step: (mask >> 8) as u8,
                ..Act::new(ActKind::Cue, 0, mask as u8)
            },
        }
    }
}

/// A fader pad held (one per column: a new press replaces it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    y: u8,
    track: u8,
    view: View,
    /// When it went down.
    ms: u32,
}

/// A fader on its way to a pad's step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slide {
    track: u8,
    view: View,
    /// The value at the release, the pad's step, the last one written.
    from: u8,
    target: u8,
    sent: u8,
    /// It moves 127 per `sweep_ms` from `start_ms`.
    start_ms: u32,
    sweep_ms: u32,
    /// The oldest is replaced when every slot is taken.
    serial: u32,
}

/// The mixer page.
#[derive(Debug, Clone)]
pub struct Mixer {
    view: View,
    /// 0: tracks 1-8, 1: tracks 9-16.
    bank: u8,
    /// A MIXER answer has come.
    have: bool,
    /// The mute and solo masks are known (a toggle writes the whole mask).
    masks: bool,
    /// A press changed the local copy at this time.
    held: Option<u32>,
    /// The cued tracks (bit t = track t): local until the Digitone says
    /// its own, then the Digitone's.
    cue: u16,
    /// The Digitone has the track cue.
    cue_unit: bool,
    /// How many tracks its cue takes (one, once it refused several).
    cue_width: CueWidth,
    /// Its mode: 0 off, 1 dim, 2 bright.
    cue_mode: u8,
    /// A press changed the cue at this time.
    cue_held: Option<u32>,
    /// The last cue pad press: its track and time.
    cue_tap: Option<(u8, u32)>,
    slide_serial: u32,
    tick_ms: u32,
    m: types::Mixer,
    hold: [Option<Held>; COLUMNS as usize],
    slide: [Option<Slide>; SLIDES],
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    /// On the overview, bank 1-8, nothing known.
    pub fn new() -> Self {
        Self {
            view: View::Overview,
            bank: 0,
            have: false,
            masks: false,
            held: None,
            cue: 0,
            cue_unit: false,
            cue_width: CueWidth::Several,
            cue_mode: 0,
            cue_held: None,
            cue_tap: None,
            slide_serial: 0,
            tick_ms: 0,
            m: types::Mixer::default(),
            hold: [None; COLUMNS as usize],
            slide: [None; SLIDES],
        }
    }

    pub fn view(&self) -> View {
        self.view
    }

    pub fn bank(&self) -> u8 {
        self.bank
    }

    /// A MIXER answer has come.
    pub fn have(&self) -> bool {
        self.have
    }

    /// The Digitone's values as last known (with the local writes).
    pub fn values(&self) -> &types::Mixer {
        &self.m
    }

    /// A scene button (0 the top one): its view, `true`; `false` for an
    /// index with no view.
    pub fn scene(&mut self, idx: u8) -> bool {
        let Some(view) = View::from_scene(idx) else {
            return false;
        };
        self.view = view;
        self.drop_holds();
        true
    }

    /// Back to the overview.
    pub fn overview(&mut self) {
        self.view = View::Overview;
        self.drop_holds();
    }

    /// Up (+1) / down (-1): the bank; `true` when it changed.
    pub fn bank_step(&mut self, dir: i8) -> bool {
        let b = i16::from(self.bank) + i16::from(dir);
        if dir == 0 || !(0..i16::from(BANKS)).contains(&b) {
            return false;
        }
        self.bank = b as u8;
        self.drop_holds();
        true
    }

    /// The overview's pad row `y` (from the bottom): rows 1-5 from the top
    /// open that sub mode, `true`; anything else, or not on the overview:
    /// `false`.
    pub fn open(&mut self, y: u8) -> bool {
        if self.view != View::Overview || y >= PAD_ROWS {
            return false;
        }
        let r = row_from_top(y);
        if r > OVERVIEW_LAST_VALUE_ROW {
            return false;
        }
        self.view = View::from_scene(r).unwrap_or_default();
        self.drop_holds();
        true
    }

    /// The track a pad of the current screen names: the mute / solo / cue
    /// screen's rows (tracks 1-8 above 9-16, whatever the bank), else the
    /// bank's column.
    pub fn pad_track(&self, x: u8, y: u8) -> u8 {
        if self.view.is_mute_solo() {
            mute_solo_track(x, y)
        } else {
            self.bank * COLUMNS + x
        }
    }

    /// A pad held when the screen changes does nothing at its release.
    fn drop_holds(&mut self) {
        self.hold = [None; COLUMNS as usize];
    }
}

/// A pad row counted from the top (0 the top one).
fn row_from_top(y: u8) -> u8 {
    PAD_ROWS - 1 - y
}

/// The pair of rows of the mute / solo / cue screen a row is in: 0 mute,
/// 1 solo, 2 cue (y 5 4 / 3 2 / 1 0).
fn msc_group(y: u8) -> u8 {
    (MUTE_SOLO_ROWS - 1 - y) / 2
}

/// The track of a pad of the mute / solo / cue screen: the upper row of
/// a pair is tracks 1-8.
fn mute_solo_track(x: u8, y: u8) -> u8 {
    if y & 1 != 0 { x } else { COLUMNS + x }
}
