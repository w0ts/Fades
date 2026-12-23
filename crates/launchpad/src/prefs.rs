//! The Launchpad's remembered settings: the keyboard's layout, its
//! orientation and octave, the track pads, the step mode, the mixer's
//! view, FOLLOW and fixed velocity. The scale and the key are not kept:
//! they are the Digitone's.
//!
//! Stored as bytes: a version, one byte a setting, a checksum. Read field
//! by field: a blob of an earlier version keeps its settings and takes
//! the defaults for the ones it lacks; a value out of range takes that
//! setting's default; a damaged blob (bad checksum) is all defaults.

use crate::mixer::View;
use crate::note::Layout;
use crate::step::Kind;
use crate::surface::TrackPads;

/// The version written.
pub const VERSION: u8 = 2;
/// Its size: the version, 9 settings, the checksum.
pub const SIZE: usize = 11;
const CHECK_SEED: u8 = 0xA5;
const DEFAULT_OCTAVE: u8 = 3;
const OCTAVE_MAX: u8 = 6;

/// The settings.
#[allow(
    clippy::struct_excessive_bools,
    reason = "four independent switches of the surface, each stored as a byte"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefs {
    pub layout: Layout,
    pub horizontal: bool,
    pub absolute: bool,
    pub octave: u8,
    pub track_pads: TrackPads,
    pub step_kind: Kind,
    pub mix_view: View,
    pub follow: bool,
    pub fixed_vel: bool,
}

impl Default for Prefs {
    /// Diatonic, horizontal, relative, octave 3, no track pads, melodic,
    /// the mixer's overview, no FOLLOW, the pads' own velocity.
    fn default() -> Self {
        Self {
            layout: Layout::Diatonic,
            horizontal: true,
            absolute: false,
            octave: DEFAULT_OCTAVE,
            track_pads: TrackPads::Off,
            step_kind: Kind::Melodic,
            mix_view: View::Overview,
            follow: false,
            fixed_vel: false,
        }
    }
}

const LAYOUTS: [Layout; 3] = [Layout::Chromatic, Layout::Diatonic, Layout::Chords];
/// Stored as their place here: a new mode goes at the end, so an older
/// stored value keeps its meaning.
const TRACK_PADS: [TrackPads; 4] = [
    TrackPads::Off,
    TrackPads::Trigger,
    TrackPads::Select,
    TrackPads::Split,
];
const KINDS: [Kind; 2] = [Kind::Melodic, Kind::Drum];
const VIEWS: [View; 9] = [
    View::Vol,
    View::Pan,
    View::Del,
    View::Rev,
    View::Chr,
    View::Mute,
    View::Solo,
    View::Cue,
    View::Overview,
];

/// The byte of `v` in `table` (0 when absent: tables hold every value).
fn code<T: PartialEq>(table: &[T], v: &T) -> u8 {
    table
        .iter()
        .position(|t| t == v)
        .and_then(|i| u8::try_from(i).ok())
        .unwrap_or(0)
}

/// The value of byte `b` in `table`, `None` out of range.
fn decode<T: Copy>(table: &[T], b: u8) -> Option<T> {
    table.get(usize::from(b)).copied()
}

fn flag(b: u8) -> Option<bool> {
    match b {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn checksum(b: &[u8]) -> u8 {
    b.iter().fold(CHECK_SEED, |x, &v| x.rotate_left(1) ^ v)
}

impl Prefs {
    /// The bytes to store.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = vec![
            VERSION,
            code(&LAYOUTS, &self.layout),
            u8::from(self.horizontal),
            u8::from(self.absolute),
            self.octave,
            code(&TRACK_PADS, &self.track_pads),
            code(&KINDS, &self.step_kind),
            code(&VIEWS, &self.mix_view),
            u8::from(self.follow),
            u8::from(self.fixed_vel),
        ];
        b.push(checksum(&b));
        b
    }

    /// The settings stored in `bytes`: any version from 1, field by field
    /// (see the module). Never fails.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let d = Self::default();
        let Some((&check, body)) = bytes.split_last() else {
            return d;
        };
        if body.first().is_none_or(|&v| v == 0) || checksum(body) != check {
            return d;
        }
        let field = |i: usize| body.get(i).copied();
        let octave = field(4).filter(|&o| o <= OCTAVE_MAX);
        Self {
            layout: field(1)
                .and_then(|b| decode(&LAYOUTS, b))
                .unwrap_or(d.layout),
            horizontal: field(2).and_then(flag).unwrap_or(d.horizontal),
            absolute: field(3).and_then(flag).unwrap_or(d.absolute),
            octave: octave.unwrap_or(d.octave),
            track_pads: field(5)
                .and_then(|b| decode(&TRACK_PADS, b))
                .unwrap_or(d.track_pads),
            step_kind: field(6)
                .and_then(|b| decode(&KINDS, b))
                .unwrap_or(d.step_kind),
            mix_view: field(7)
                .and_then(|b| decode(&VIEWS, b))
                .unwrap_or(d.mix_view),
            follow: field(8).and_then(flag).unwrap_or(d.follow),
            fixed_vel: field(9).and_then(flag).unwrap_or(d.fixed_vel),
        }
    }
}

#[cfg(test)]
mod tests;
