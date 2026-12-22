//! The lights: the 64 pads by mode, the arrows and mode buttons, the
//! scene buttons.

use super::note_mode::{TRACKS, no_track, track_of_pad};
use super::{
    COLOR_ARROW_OFF, COLOR_ARROW_ON, COLOR_CUE, COLOR_CUE_DIM, COLOR_CUSTOM_DRUM,
    COLOR_CUSTOM_DRUM_DIM, COLOR_CUSTOM_MELODIC, COLOR_CUSTOM_MELODIC_DIM, COLOR_FOLLOW_OFF,
    COLOR_FOLLOW_ON, COLOR_GRID, COLOR_GRID_DIM, COLOR_MODE, COLOR_MODE_DIM, COLOR_MUTE,
    COLOR_MUTE_DIM, COLOR_MUTED_CURRENT, COLOR_MUTED_PAD, COLOR_PALETTE_OFF, COLOR_PALETTE_ON,
    COLOR_SOLO, COLOR_SOLO_DIM, COLOR_TRACK_CURRENT, COLOR_TRACK_IDLE, COLOR_TRACK_PLAYING,
    COLOR_TRIG_CURRENT, COLOR_TRIG_IDLE, GREEN, GREEN_THIRD, GRID_FLASH_MS, Mode, PADS, PINK,
    PINK_THIRD, RED, RED_THIRD, SELECT_MS, SIDE_DELETE, SIDE_GRID, SIDE_MUTE, SIDE_RECORD,
    SIDE_SOLO, SIDE_START_STOP, Surface, TOP_CAPTURE, TOP_CUSTOM, TOP_DOWN, TOP_LEFT, TOP_NOTE,
    TOP_RIGHT, TOP_SESSION, TOP_UP, TRACK_ROWS, TrackPads, within,
};
use crate::act::played;
use crate::lpx::frame::{Frame, SIDE0, TOP0};
use crate::mixer::{BANKS, COLOR_BUTTON, COLOR_BUTTON_DIM};
use crate::note;
use crate::step::Kind;

fn on_off(on: bool, on_colour: u8, off_colour: u8) -> u8 {
    if on { on_colour } else { off_colour }
}

/// An arrow: green, dim at the end of what it does; left and right amber
/// while FOLLOW is on.
fn arrow(can: bool, follow: bool) -> u8 {
    if follow {
        on_off(can, COLOR_FOLLOW_ON, COLOR_FOLLOW_OFF)
    } else {
        on_off(can, COLOR_ARROW_ON, COLOR_ARROW_OFF)
    }
}

fn set(f: &mut Frame, at: usize, colour: u8) {
    f.led[at].color = colour;
}

impl Surface {
    /// The lights now (call after `tick`). No Digitone: all dark.
    pub fn frame(&self) -> Frame {
        let mut f = Frame::default();
        if !self.dn2_present {
            return f;
        }
        match self.mode {
            _ if self.page => self.pads_frame(&mut f),
            Mode::Note | Mode::Palette => self.pads_frame(&mut f),
            Mode::Step => {
                let recent = self.recent;
                self.step.frame(&self.step_ctx(&recent), &mut f);
            }
            Mode::Mixer => self.mix.frame(self.now_ms, &mut f),
            Mode::Session => self.sess.frame(&mut f),
        }
        self.top_frame(&mut f);
        self.side_frame(&mut f);
        f
    }

    /// A pushed note sounded lately on `track` (with this pitch, unless
    /// `None`), while live control is on.
    fn pushed(&self, track: u8, note: Option<u8>) -> bool {
        self.push && played(&self.recent, self.now_ms, track, note)
    }

    /// A track pad: muted dim red; sounding (or down) red; the current one
    /// amber (`trig`: the drum quadrant's colours); the rest white.
    pub(super) fn track_colour(&self, t: u8, trig: bool) -> u8 {
        if no_track(t) {
            return 0;
        }
        if self.cue_shown() >> t & 1 != 0 {
            return COLOR_CUE; // scene 7 (cue) held: the cued tracks
        }
        if self.mix.muted(t) {
            return if t == self.notes.track {
                COLOR_MUTED_CURRENT
            } else {
                COLOR_MUTED_PAD
            };
        }
        if self.track_held >> t & 1 != 0 || self.pushed(t, None) {
            return COLOR_TRACK_PLAYING;
        }
        match (t == self.notes.track, trig) {
            (true, true) => COLOR_TRIG_CURRENT,
            (true, false) => COLOR_TRACK_CURRENT,
            (false, true) => COLOR_TRIG_IDLE,
            (false, false) => COLOR_TRACK_IDLE,
        }
    }

    /// The 64 pads in Note mode, on the scale page and in the colour
    /// chart.
    fn pads_frame(&self, f: &mut Frame) {
        let shift = self.note_shift();
        let mute_rows = (self.mute_on || self.cue_on) && self.mode == Mode::Note && !self.page;
        let selecting = within(self.now_ms, self.select_ms, SELECT_MS);
        let track_rows = shift > 0 || mute_rows || selecting;
        let mut own = [false; 128];
        for h in self.held.iter().flatten() {
            if h.track == self.notes.track {
                own[usize::from(h.note & 127)] = true;
            }
        }
        for i in 0..PADS {
            let (x, y) = (super::byte(i % 8), super::byte(i / 8));
            let c = if self.page {
                self.page_pad_colour(x, y)
            } else if self.mode == Mode::Palette {
                self.palette_index(x, y)
            } else if y < TRACK_ROWS && track_rows {
                let trig = self.track_pads == TrackPads::Trigger;
                self.track_colour(track_of_pad(y, x), trig)
            } else {
                let p = self.notes.pad(self.scale, x, y - shift.min(y));
                let lit = p.note.is_some_and(|n| {
                    own[usize::from(n & 127)] || self.pushed(self.notes.track, Some(n))
                });
                note::color(&p, lit)
            };
            f.led[i].color = c;
        }
    }

    /// Up / down: the mixer's banks, the Session page's halves, else the
    /// octave (drum step has none). Left / right, Note, Custom, Capture,
    /// Session.
    fn top_frame(&self, f: &mut Frame) {
        let step = self.mode == Mode::Step;
        let up_down = match self.mode {
            Mode::Mixer => Some((self.mix.bank() > 0, self.mix.bank() + 1 < BANKS)),
            Mode::Session => Some((self.sess.half() != 0, self.sess.half() == 0)),
            Mode::Step if self.step_kind == Kind::Drum => None,
            _ => Some((
                self.notes.octave + 1 < self.notes.octaves(),
                self.notes.octave > 0,
            )),
        };
        if let Some((up, down)) = up_down {
            set(f, TOP0 + usize::from(TOP_UP), arrow(up, false));
            set(f, TOP0 + usize::from(TOP_DOWN), arrow(down, false));
        }
        let t = self.notes.track;
        set(f, TOP0 + usize::from(TOP_LEFT), arrow(t > 0, self.follow));
        let right = arrow(t + 1 < TRACKS, self.follow);
        set(f, TOP0 + usize::from(TOP_RIGHT), right);
        let note = on_off(self.mode == Mode::Note, COLOR_MODE, COLOR_MODE_DIM);
        set(f, TOP0 + usize::from(TOP_NOTE), note);
        let custom = match self.step_kind {
            Kind::Melodic => on_off(step, COLOR_CUSTOM_MELODIC, COLOR_CUSTOM_MELODIC_DIM),
            Kind::Drum => on_off(step, COLOR_CUSTOM_DRUM, COLOR_CUSTOM_DRUM_DIM),
        };
        set(f, TOP0 + usize::from(TOP_CUSTOM), custom);
        let mixer = on_off(self.mode == Mode::Mixer, COLOR_BUTTON, COLOR_BUTTON_DIM);
        set(f, TOP0 + usize::from(TOP_CAPTURE), mixer);
        let chart = matches!(self.mode, Mode::Palette | Mode::Session);
        let session = on_off(chart, COLOR_PALETTE_ON, COLOR_PALETTE_OFF);
        set(f, TOP0 + usize::from(TOP_SESSION), session);
    }

    /// The scene buttons: the mixer's views; else start / stop and, off
    /// the Session page, Delete, grid speed, Mute, Solo and Record.
    fn side_frame(&self, f: &mut Frame) {
        let side = |i: u8| SIDE0 + usize::from(i);
        if self.mode == Mode::Mixer {
            for i in 0..8 {
                set(f, side(i), self.mix.scene_colour(i));
            }
            return;
        }
        let lit = self.tr.lit(self.is_live());
        set(f, side(SIDE_START_STOP), on_off(lit, GREEN, GREEN_THIRD));
        if self.mode == Mode::Session {
            return;
        }
        let erasing = self.erase.is_some();
        set(f, side(SIDE_DELETE), on_off(erasing, PINK, PINK_THIRD));
        if self.grid.ok {
            let flash = within(self.now_ms, self.grid.flash, GRID_FLASH_MS);
            set(
                f,
                side(SIDE_GRID),
                on_off(flash, COLOR_GRID, COLOR_GRID_DIM),
            );
        }
        let mute = on_off(self.mute_on, COLOR_MUTE, COLOR_MUTE_DIM);
        set(f, side(SIDE_MUTE), mute);
        let solo = if self.cue_gesture() {
            on_off(self.mix.cue_mask() != 0, COLOR_CUE, COLOR_CUE_DIM)
        } else {
            on_off(
                self.mix.soloed(self.notes.track),
                COLOR_SOLO,
                COLOR_SOLO_DIM,
            )
        };
        set(f, side(SIDE_SOLO), solo);
        if self.rec.ok {
            let rec = on_off(self.rec.on, RED, RED_THIRD);
            set(f, side(SIDE_RECORD), rec);
        }
    }
}
