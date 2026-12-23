//! The surface's numbers: palette indexes, button places, timings.

use crate::{mixer, step};

// ---- palette indexes: "on" is the bright one, "off" its third ----

pub const GREEN: u8 = 21;
pub const GREEN_THIRD: u8 = 23;
pub const RED: u8 = 5;
pub const RED_THIRD: u8 = 7;
pub const BLUE: u8 = 45;
pub const BLUE_THIRD: u8 = 47;
pub const AMBER: u8 = 9;
pub const AMBER_THIRD: u8 = 11;
/// The Delete button: pink held, its third otherwise.
pub const PINK: u8 = 53;
pub const PINK_THIRD: u8 = 55;

/// Custom, by the step mode it leads to: blue for melodic, yellow for
/// drum; full while that step mode is on, the third otherwise.
pub const COLOR_CUSTOM_MELODIC: u8 = BLUE;
pub const COLOR_CUSTOM_MELODIC_DIM: u8 = BLUE_THIRD;
pub const COLOR_CUSTOM_DRUM: u8 = 13;
pub const COLOR_CUSTOM_DRUM_DIM: u8 = 15;
/// The scale page's fixed velocity pad, on and off.
pub const COLOR_FIXED_VEL: u8 = AMBER;
pub const COLOR_FIXED_VEL_OFF: u8 = AMBER_THIRD;

/// The track pads (`step::track_pad_colour`): every track white (yellow in
/// TRIGGER), the current one amber, one that sounds (or whose pad is down)
/// green; muted red and cued purple at three levels.
pub const COLOR_TRACK_IDLE: u8 = step::PAD_PLAIN;
pub const COLOR_TRACK_CURRENT: u8 = step::PAD_SELECTED;
pub const COLOR_TRACK_PLAYING: u8 = step::PAD_PLAYED;
/// The track pads in TRIGGER: yellow.
pub const COLOR_TRIG_IDLE: u8 = step::PAD_PLAIN_TRIG;
/// The track pads switch in SPLIT: amber, apart from Note mode's light
/// blue, TRIGGER's yellow and SELECT's white.
pub const COLOR_TRACKS_SPLIT: u8 = AMBER;
/// SPLIT: the tracks below this (the upper track row) trigger, the others
/// select.
pub const SPLIT_TRIGGERS: u8 = 8;

/// An arrow: green while its way is open, the third at the limit.
pub const COLOR_ARROW_ON: u8 = GREEN;
pub const COLOR_ARROW_OFF: u8 = GREEN_THIRD;
/// Left and right while FOLLOW is on.
pub const COLOR_FOLLOW_ON: u8 = AMBER;
pub const COLOR_FOLLOW_OFF: u8 = AMBER_THIRD;
/// The Note button: light blue in Note mode, its third otherwise.
pub const COLOR_MODE: u8 = 37;
pub const COLOR_MODE_DIM: u8 = 39;
/// The Session button: white on the Session page or in the colour chart,
/// dark grey otherwise.
pub const COLOR_PALETTE_ON: u8 = 3;
pub const COLOR_PALETTE_OFF: u8 = 1;

/// Scene 3, grid speed: purple for a moment after a press.
pub const COLOR_GRID: u8 = 48;
pub const COLOR_GRID_DIM: u8 = 51;
/// Scene 6, Mute: red (the muted pads' hue), full while held or while a
/// track is muted, its third otherwise.
pub const COLOR_MUTE: u8 = 5;
pub const COLOR_MUTE_DIM: u8 = 7;
/// Scene 7, Solo: the mixer's solo blue while the current track is
/// soloed.
pub const COLOR_SOLO: u8 = mixer::COLOR_SOLO;
pub const COLOR_SOLO_DIM: u8 = mixer::COLOR_NOSOLO;
/// Scene 7 as the cue (the Digitone has the track cue): purple while a
/// track is cued, its third while none is; the cued track pads are purple
/// too (`step::track_pad_colour`). The mixer's solo pads that cue share it.
pub const COLOR_CUE: u8 = mixer::COLOR_SOLO_CUE;
pub const COLOR_CUE_DIM: u8 = mixer::COLOR_SOLO_NOCUE;
/// A muted track pad; the muted current one.
pub const COLOR_MUTED_PAD: u8 = step::PAD_MUTED;
pub const COLOR_MUTED_CURRENT: u8 = step::PAD_MUTED_SELECTED;

// ---- places ----

/// The pads.
pub const PADS: usize = 64;
/// The top buttons, left to right.
pub const TOP_UP: u8 = 0;
pub const TOP_DOWN: u8 = 1;
pub const TOP_LEFT: u8 = 2;
pub const TOP_RIGHT: u8 = 3;
pub const TOP_SESSION: u8 = 4;
pub const TOP_NOTE: u8 = 5;
pub const TOP_CUSTOM: u8 = 6;
/// The mixer's button.
pub const TOP_CAPTURE: u8 = 7;
/// The scene buttons, top (scene 1) = 0. Scenes 1 and 2 are dark.
pub const SIDE_GRID: u8 = 2;
pub const SIDE_DELETE: u8 = 3;
pub const SIDE_START_STOP: u8 = 4;
pub const SIDE_MUTE: u8 = 5;
pub const SIDE_SOLO: u8 = 6;
pub const SIDE_RECORD: u8 = 7;
/// The scale page shows the scales 16 at a time.
pub const SCALES_PER_PAGE: usize = 16;
/// The track pads: the two bottom rows, 8 tracks a row.
pub const TRACK_ROWS: u8 = 2;
/// The colour chart's pages (64 indexes each).
pub const PALETTE_PAGES: u8 = 2;

// ---- timings ----

/// The bottom pads show the chosen track this long after left / right.
pub const SELECT_MS: u32 = 1000;
/// FOLLOW asks the Digitone for its active track this often ...
pub const FOLLOW_MS: u32 = 250;
/// ... and does not trust an answer this long after the Launchpad chose
/// a track.
pub const FOLLOW_HOLD_MS: u32 = 500;
/// The Session button held this long opens the colour chart.
pub const SESSION_HOLD_MS: u32 = 1000;
/// The Note button let go within this is a tap.
pub const TAP_MS: u32 = 400;
/// "Why the pads do not play" is said at most this often.
pub const WHY_EVERY_MS: u32 = 2000;
/// The grid speed button's flash after a press.
pub const GRID_FLASH_MS: u32 = 150;
/// After a Record press the Digitone's older status does not put the
/// light back for this long.
pub const RECORD_HOLD_MS: u32 = 1000;
/// Record held: this long undoes the tap's arm and starts the ring ...
pub const RECHOLD_ARM_MS: u32 = 700;
/// ... which fills in this long, then the track is cleared.
pub const RECHOLD_CLEAR_MS: u32 = 1300;
/// The ring's bar on the screen: this many steps.
pub const RECHOLD_BARS: u32 = 8;
/// The clear sends this many STEP clears a pass ...
pub const RECHOLD_CHUNK: usize = 6;
/// ... this far apart.
pub const RECHOLD_GAP_MS: u32 = 40;
/// The clear waits this long for the track's pages, then clears what it
/// has read.
pub const RECHOLD_SCAN_MS: u32 = 2000;

// ---- messages ----

/// The Delete button's message.
pub const TXT_DELETE: &str = "DEL NOTE UNDER HEAD";
/// The grid speeds a press steps through: 1/4, 1/8, 1/16, 1/32.
pub const GRID_NAMES: [&str; 4] = ["1/4", "1/8", "1/16", "1/32"];
pub const GRID_4: u8 = 0;
pub const GRID_8: u8 = 1;
pub const GRID_16: u8 = 2;
pub const GRID_32: u8 = 3;
/// A division that is none of the four.
pub const GRID_OTHER: u8 = 255;
