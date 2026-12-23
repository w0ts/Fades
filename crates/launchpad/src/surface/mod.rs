//! The Launchpad as a whole: what a press does, what the pads and buttons
//! show, and what the Digitone's answers change. Pure: the host gives the
//! Launchpad's events (`on_lpx`), the time (`tick`) and what the Digitone
//! said; it takes the acts to carry out, the lights (`frame`) and the
//! messages to show (`take_message`).
//!
//! The modes:
//!
//! - **Note**: the pads are a keyboard in the chosen scale and layout.
//!   Holding Note shows the scale page (key, scale, layout, the track
//!   pads); a short tap from another mode comes back to Note mode.
//! - **Step** (Custom): the step modes, melodic and drum (`crate::step`).
//! - **Mixer** (Capture): the Digitone's mixer (`crate::mixer`).
//! - **Session** (a short press on Session): the patterns
//!   (`crate::patterns`); held, Session opens the colour chart.
//!
//! The scene buttons: 3 grid speed, 4 Delete (held: the Digitone erases
//! as its playhead passes), 5 start / stop, 6 Mute (held: a track pad
//! mutes), 7 Cue (held, a track pad cues; a tap alone does nothing: solo
//! is dropped from the Digitone's live control), 8 Record (a tap arms; held, it clears the track).

mod consts;
mod cue;
mod dn2;
mod frame;
mod input;
mod messages;
mod mixer_page;
mod note_mode;
mod record;
mod scale_page;
mod session;
mod settings;
mod step_mode;
mod transport;

#[cfg(test)]
mod tests;

pub use consts::*;

use crate::act::{RECENT, Recent};
use crate::live::types::State;
use crate::mixer::Mixer;
use crate::note::{Notes, Scale};
use crate::patterns::Patterns;
use crate::scales;
use crate::step::{Kind, Steps};
use crate::transport::Transport;

use record::{Rec, RecHold};

/// What the pads are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// A keyboard.
    #[default]
    Note,
    /// The step modes.
    Step,
    /// The Digitone's mixer.
    Mixer,
    /// The colour chart: a pad shows its palette index.
    Palette,
    /// The patterns.
    Session,
}

/// The two bottom rows in Note mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrackPads {
    /// The keyboard takes every row.
    #[default]
    Off,
    /// A pad plays its track's own note.
    Trigger,
    /// A pad makes its track the current one; nothing sounds.
    Select,
    /// The upper row (tracks 1-8) as `Trigger`, the bottom row (9-16) as
    /// `Select`: drums on the first tracks, synths on the others.
    Split,
}

impl TrackPads {
    /// OFF, TRIGGER, SELECT, SPLIT, OFF ...
    fn next(self) -> Self {
        match self {
            Self::Off => Self::Trigger,
            Self::Trigger => Self::Select,
            Self::Select => Self::Split,
            Self::Split => Self::Off,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Trigger => "TRIGGER",
            Self::Select => "SELECT",
            Self::Split => "SPLIT",
        }
    }

    /// Track `t`'s pad plays the track (else it selects it, or with the
    /// pads off only shows it).
    fn triggers(self, t: u8) -> bool {
        self == Self::Trigger || (self == Self::Split && t < SPLIT_TRIGGERS)
    }
}

/// A pad that plays a note: the note and its track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    note: u8,
    track: u8,
}

/// The grid speed (scene 3) of the current track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Grid {
    /// `GRID_4` .. `GRID_32`, or `GRID_OTHER`.
    value: u8,
    /// The Digitone has the command.
    ok: bool,
    /// An answer has come since live control came up.
    have: bool,
    /// One speed for the whole pattern.
    all: bool,
    /// The track `value` is for.
    track: u8,
    /// The track last asked for (once each).
    req: u8,
    /// A press flashes the button from this time.
    flash: Option<u32>,
}

/// The Digitone's scale as last read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dn2Scale {
    idx: usize,
    root: Option<u8>,
}

/// The Launchpad's state.
#[allow(
    clippy::struct_excessive_bools,
    reason = "the surface's own switches and the Digitone's abilities, each read on its own"
)]
#[derive(Debug, Clone)]
pub struct Surface {
    now_ms: u32,
    notes: Notes,
    scale: &'static Scale,
    /// The minor scale the relative pad goes back to.
    minor_idx: usize,
    mode: Mode,
    /// Note held: the scale page shows.
    page: bool,
    /// The scale page's page of scales.
    scale_page: u8,
    /// A pad was pressed while Note was held (no tap).
    note_used: bool,
    note_down_ms: u32,
    live: State,
    play_ok: bool,
    /// Live control is on (the Digitone pushes what it plays).
    push: bool,
    can_play: bool,
    /// The Digitone's active track can be read (FOLLOW).
    read_ok: bool,
    follow: bool,
    track_pads: TrackPads,
    fixed_vel: bool,
    /// The Launchpad's pads send no velocity.
    no_vel: bool,
    held: [Option<Held>; PADS],
    /// Bit t: a track pad plays track t.
    track_held: u16,
    /// Left (bit 0) and right (bit 1) held.
    buttons: u8,
    /// The track before each arrow's press.
    before: [u8; 2],
    /// The bottom rows show the tracks from this time.
    select_ms: Option<u32>,
    /// The Launchpad chose a track at this time (FOLLOW waits).
    hold_ms: Option<u32>,
    /// The last "why not" message.
    why_ms: Option<u32>,
    message: Option<String>,
    step: Steps,
    step_kind: Kind,
    chord_add: bool,
    step_notes: bool,
    step_mute_ok: bool,
    chord_full_seen: u32,
    loop_ok: bool,
    loop_whole: bool,
    loop_extend: bool,
    loop_max: u8,
    /// The host's transport plays.
    transport: bool,
    beat_ok: bool,
    tick16: u32,
    recent: [Recent; RECENT],
    recent_head: usize,
    mix: Mixer,
    mix_writes: bool,
    /// The masks come from `set_masks`, not from MIXER reads.
    masks_own: bool,
    mute_on: bool,
    /// Scene 7 held: the track pads cue.
    cue_on: bool,
    /// The Digitone's solo mask as last reported: a new bit says SOLO ON
    /// THE DN2 once.
    solo_seen: u32,
    grid: Grid,
    /// Delete held: the track the Digitone erases.
    erase: Option<u8>,
    rec: Rec,
    rh: RecHold,
    sess: Patterns,
    sess_prev: Mode,
    /// Session went down at this time (a hold opens the chart).
    sess_down: Option<u32>,
    palette_prev: Mode,
    palette_page: u8,
    pat_reads_ok: bool,
    pat_cue_ok: bool,
    chain_ok: bool,
    /// The Digitone sends the protocol-7 status.
    live7: bool,
    tr: Transport,
    dn2_present: bool,
    dn2_scale: Option<Dn2Scale>,
}

impl Default for Surface {
    fn default() -> Self {
        Self::new()
    }
}

impl Surface {
    /// Note mode, the major scale in C, the Digitone there but not live.
    pub fn new() -> Self {
        let scale = scales::get(scales::MAJOR).expect("the scale list has a major scale");
        Self {
            now_ms: 0,
            notes: Notes::default(),
            scale,
            minor_idx: scales::MINOR,
            mode: Mode::Note,
            page: false,
            scale_page: 0,
            note_used: false,
            note_down_ms: 0,
            live: State::Down,
            play_ok: true,
            push: false,
            can_play: false,
            read_ok: false,
            follow: false,
            track_pads: TrackPads::Off,
            fixed_vel: false,
            no_vel: false,
            held: [None; PADS],
            track_held: 0,
            buttons: 0,
            before: [0; 2],
            select_ms: None,
            hold_ms: None,
            why_ms: None,
            message: None,
            step: Steps::new(Kind::Melodic),
            step_kind: Kind::Melodic,
            chord_add: true,
            step_notes: false,
            step_mute_ok: true,
            chord_full_seen: 0,
            loop_ok: false,
            loop_whole: false,
            loop_extend: false,
            loop_max: 0,
            transport: false,
            beat_ok: false,
            tick16: 0,
            recent: [Recent::default(); RECENT],
            recent_head: 0,
            mix: Mixer::new(),
            mix_writes: true,
            masks_own: false,
            mute_on: false,
            cue_on: false,
            solo_seen: 0,
            grid: Grid {
                value: GRID_OTHER,
                ok: true,
                have: false,
                all: false,
                track: 0,
                req: 0,
                flash: None,
            },
            erase: None,
            rec: Rec::new(),
            rh: RecHold::default(),
            sess: Patterns::new(),
            sess_prev: Mode::Note,
            sess_down: None,
            palette_prev: Mode::Note,
            palette_page: 0,
            pat_reads_ok: true,
            pat_cue_ok: true,
            chain_ok: true,
            live7: false,
            tr: Transport::new(),
            dn2_present: true,
            dn2_scale: None,
        }
    }

    /// The time goes on: Session held long enough opens the colour chart.
    /// Call before each event and on every pass.
    pub fn tick(&mut self, now_ms: u32) {
        self.now_ms = now_ms;
        let held_long = self
            .sess_down
            .is_some_and(|at| now_ms.wrapping_sub(at) >= SESSION_HOLD_MS);
        if held_long {
            self.sess_down = None;
            self.palette_prev = self.mode;
            self.palette_page = 0;
            self.mode = Mode::Palette;
            self.say_chart_page();
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The current track (0..15).
    pub fn track(&self) -> u8 {
        self.notes.track
    }

    /// The keyboard's layout, key, octave and current track.
    pub fn notes(&self) -> Notes {
        self.notes
    }

    pub fn scale(&self) -> &'static Scale {
        self.scale
    }

    /// The Launchpad's pads send velocity: `false` for a model whose pads
    /// always send full (every note then plays at the track's own
    /// velocity).
    pub fn set_pads_velocity(&mut self, velocity: bool) {
        self.no_vel = !velocity;
    }

    /// Every note the pads start plays at the track's own velocity.
    fn fixed_velocity(&self) -> bool {
        self.fixed_vel || self.no_vel
    }

    fn is_live(&self) -> bool {
        self.live == State::Live
    }

    /// The bottom rows show the tracks for a moment.
    fn show_track(&mut self) {
        self.select_ms = Some(self.now_ms);
    }

    /// Bit t: track t is muted, as the mixer last knew.
    fn mute_mask(&self) -> u32 {
        (0..16u8)
            .filter(|&t| self.mix.muted(t))
            .fold(0, |m, t| m | 1 << t)
    }
}

/// `true` while `since` is set and less than `ms` ago.
fn within(now_ms: u32, since: Option<u32>, ms: u32) -> bool {
    since.is_some_and(|at| now_ms.wrapping_sub(at) < ms)
}

/// A count or an index that fits a byte (the surface's are all small).
fn byte(v: usize) -> u8 {
    u8::try_from(v).unwrap_or(u8::MAX)
}
