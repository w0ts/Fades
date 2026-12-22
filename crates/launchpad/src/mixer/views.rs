//! The mixer's views as tables: which value each fader view shows, its
//! steps, its colours, and how a value lights a column.

use crate::live::types::{MixParam, MixTrack};

use super::{
    COLOR_CUE, COLOR_MUTED, COLOR_NOCUE, COLOR_NOSOLO, COLOR_PAN, COLOR_PAN_DIM, COLOR_SEND,
    COLOR_SEND_DIM, COLOR_SEND_ON, COLOR_SOLO, COLOR_SOLO_CUE, COLOR_SOLO_NOCUE, COLOR_UNMUTED,
    COLOR_VOL, COLOR_VOL_DIM,
};

/// What the mixer shows. The first eight are the scene buttons' (top to
/// bottom); mute, solo and cue are one screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    /// The track LEVEL, the Digitone's mixer fader (not the sound's VOL).
    Vol,
    Pan,
    /// The delay send.
    Del,
    /// The reverb send.
    Rev,
    /// The chorus send.
    Chr,
    Mute,
    Solo,
    Cue,
    /// The page the mixer opens on: no scene button's.
    #[default]
    Overview,
}

/// The scene buttons' views, index 0 the top one.
const SCENES: [View; 8] = [
    View::Vol,
    View::Pan,
    View::Del,
    View::Rev,
    View::Chr,
    View::Mute,
    View::Solo,
    View::Cue,
];

impl View {
    /// The view of scene button `idx` (0 the top one).
    pub fn from_scene(idx: u8) -> Option<Self> {
        SCENES.get(usize::from(idx)).copied()
    }

    /// The scene button index of this view, `None` for the overview.
    pub fn scene(self) -> Option<u8> {
        SCENES.iter().position(|&v| v == self).map(|i| i as u8)
    }

    /// Volume, pan or a send: an 8-pad fader.
    pub fn is_fader(self) -> bool {
        self.param().is_some()
    }

    /// The mute / solo / cue screen (scene buttons 6, 7 and 8).
    pub fn is_mute_solo(self) -> bool {
        matches!(self, Self::Mute | Self::Solo | Self::Cue)
    }

    /// A fader view's MIXER SET parameter.
    pub fn param(self) -> Option<MixParam> {
        match self {
            Self::Vol => Some(MixParam::Level),
            Self::Pan => Some(MixParam::Pan),
            Self::Del => Some(MixParam::Del),
            Self::Rev => Some(MixParam::Rev),
            Self::Chr => Some(MixParam::Chr),
            _ => None,
        }
    }

    /// What the view is called on a screen.
    pub fn name(self) -> &'static str {
        match self {
            Self::Vol => "VOLUME",
            Self::Pan => "PAN",
            Self::Del => "DELAY SEND",
            Self::Rev => "REVERB SEND",
            Self::Chr => "CHORUS SEND",
            Self::Mute | Self::Solo | Self::Cue => "MUTE SOLO CUE",
            Self::Overview => "MIXER",
        }
    }

    /// A fader view's own colour (0 for the others).
    pub(super) fn colour(self) -> u8 {
        match self {
            Self::Vol => COLOR_VOL,
            Self::Pan => COLOR_PAN,
            Self::Del | Self::Rev | Self::Chr => COLOR_SEND,
            _ => 0,
        }
    }

    /// ... its third: the fader's empty part, its scene button while the
    /// view is not shown.
    pub(super) fn colour_dim(self) -> u8 {
        match self {
            Self::Vol => COLOR_VOL_DIM,
            Self::Pan => COLOR_PAN_DIM,
            Self::Del | Self::Rev | Self::Chr => COLOR_SEND_DIM,
            _ => 0,
        }
    }
}

/// The value of a fader pad, from the bottom pad (0, which lights nothing)
/// to the top (full). Volume: 0 and steps that grow like decibels; pan:
/// the two middle pads the centre.
const VOL_STEPS: [u8; 8] = [0, 18, 39, 51, 70, 89, 108, 127];
const PAN_STEPS: [u8; 8] = [0, 23, 43, 64, 64, 84, 104, 127];
const SEND_STEPS: [u8; 8] = [0, 13, 21, 30, 44, 70, 98, 127];

/// Pan's centre values and the centre pair of its pads.
const PAN_CENTRE_A: u8 = 63;
const PAN_CENTRE_B: u8 = 64;
const PAN_CENTRE_LOW: u8 = 3;
const PAN_CENTRE_HIGH: u8 = 4;

/// A fader view's steps (the three sends share theirs).
pub(super) fn steps(view: View) -> [u8; 8] {
    match view {
        View::Vol => VOL_STEPS,
        View::Pan => PAN_STEPS,
        _ => SEND_STEPS,
    }
}

/// How long a sweep of the whole range takes, in quarter seconds, by the
/// time the pad was held (0 .. 2 s in ten steps): 0 lands at once.
pub(super) const SWEEP_QS: [u32; 10] = [0, 3, 6, 12, 20, 32, 48, 68, 100, 160];
/// A held fader pad's colours, one every `HOLD_STEP_MS`: red, amber,
/// yellow, green, mint, light blue, blue, pink, purple, white.
pub(super) const HOLD_COLOUR: [u8; 10] = [5, 9, 13, 21, 29, 37, 45, 53, 48, 3];

/// A track's value of one parameter.
pub(super) fn value(t: MixTrack, p: MixParam) -> u8 {
    match p {
        MixParam::Vol => t.vol,
        MixParam::Pan => t.pan,
        MixParam::Del => t.del,
        MixParam::Rev => t.rev,
        MixParam::Chr => t.chr,
        MixParam::Level => t.level,
    }
}

/// ... set.
pub(super) fn set_value(t: &mut MixTrack, p: MixParam, v: u8) {
    let field = match p {
        MixParam::Vol => &mut t.vol,
        MixParam::Pan => &mut t.pan,
        MixParam::Del => &mut t.del,
        MixParam::Rev => &mut t.rev,
        MixParam::Chr => &mut t.chr,
        MixParam::Level => &mut t.level,
    };
    *field = v;
}

/// A volume or send fader: nothing lit for 0, else the pads up to the
/// first step the value does not pass.
pub(super) fn volume_lit(steps: [u8; 8], v: u8, row: u8) -> bool {
    if v == 0 {
        return false;
    }
    steps
        .iter()
        .position(|&s| v <= s)
        .is_none_or(|i| usize::from(row) <= i)
}

/// Pan: the centre pair for 63 / 64, else a bar from the centre pair out
/// to the value.
pub(super) fn pan_lit(v: u8, row: u8) -> bool {
    if v == PAN_CENTRE_A || v == PAN_CENTRE_B {
        return row == PAN_CENTRE_LOW || row == PAN_CENTRE_HIGH;
    }
    let step = PAN_STEPS[usize::from(row)];
    if v < PAN_CENTRE_A {
        return row <= PAN_CENTRE_LOW && step >= v;
    }
    row >= PAN_CENTRE_HIGH && step <= v
}

/// A track's mute or solo pad: green unmuted, its third muted; blue
/// soloed, its third not.
pub(super) fn mute_solo_colour(on: bool, solo: bool) -> u8 {
    match (solo, on) {
        (true, true) => COLOR_SOLO,
        (true, false) => COLOR_NOSOLO,
        (false, true) => COLOR_MUTED,
        (false, false) => COLOR_UNMUTED,
    }
}

/// A track's cue pad.
pub(super) fn cue_colour(cued: bool) -> u8 {
    if cued { COLOR_CUE } else { COLOR_NOCUE }
}

/// A solo pad that cues (the Digitone's track cue): purple when cued.
pub(super) fn solo_cue_colour(cued: bool) -> u8 {
    if cued {
        COLOR_SOLO_CUE
    } else {
        COLOR_SOLO_NOCUE
    }
}

/// Scene button `idx`'s colour: a fader view's own while it is shown (the
/// sends their own pick), its third otherwise; mute, solo and cue bright
/// while their screen is shown; 0 for a button with no job.
pub(super) fn scene_colour(shown: View, idx: u8) -> u8 {
    let Some(view) = View::from_scene(idx) else {
        return 0;
    };
    if view.is_fader() {
        return match (shown == view, view) {
            (false, _) => view.colour_dim(),
            (true, View::Del | View::Rev | View::Chr) => COLOR_SEND_ON,
            (true, _) => view.colour(),
        };
    }
    let on = shown.is_mute_solo();
    match view {
        View::Cue => cue_colour(on),
        View::Mute => mute_solo_colour(!on, false),
        _ => mute_solo_colour(on, true),
    }
}
