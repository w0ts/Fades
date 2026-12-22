//! A Launchpad event: which mode takes it; the top buttons.

use super::{
    Mode, PALETTE_PAGES, SIDE_DELETE, SIDE_GRID, SIDE_MUTE, SIDE_RECORD, SIDE_SOLO,
    SIDE_START_STOP, Surface, TOP_CAPTURE, TOP_CUSTOM, TOP_DOWN, TOP_LEFT, TOP_NOTE, TOP_RIGHT,
    TOP_SESSION, TRACK_ROWS, TrackPads,
};
use super::{TAP_MS, note_mode::TRACKS};
use crate::act::{Act, ActKind};
use crate::lpx::frame::{Ev, EvKind};
use crate::mixer::COLUMNS;
use crate::step::Kind;

/// The step modes' lower quadrants are 4 x 4.
pub(super) const QUADRANT: u8 = 4;

impl Surface {
    /// A Launchpad event (`tick` first): pushes the acts for the Digitone.
    pub fn on_lpx(&mut self, ev: Ev, out: &mut Vec<Act>) {
        let from = out.len();
        self.lpx_acts(ev, out);
        if self.fixed_velocity() {
            for a in &mut out[from..] {
                if a.kind == ActKind::NoteOn {
                    a.vel = 0;
                }
            }
        }
    }

    fn lpx_acts(&mut self, ev: Ev, out: &mut Vec<Act>) {
        match ev.kind {
            EvKind::Side => self.side_event(ev, out),
            EvKind::Pad if ev.row < 8 && ev.col < 8 => self.pad_acts(ev, out),
            EvKind::Top => self.button_event(ev, out),
            _ => {}
        }
    }

    fn pad_acts(&mut self, ev: Ev, out: &mut Vec<Act>) {
        let press = ev.value != 0;
        if self.page && press {
            self.page_press(ev, out);
            return;
        }
        if press && self.cue_on && self.mode == Mode::Note && ev.row < TRACK_ROWS {
            let t = super::note_mode::track_of_pad(ev.row, ev.col);
            if !super::note_mode::no_track(t) {
                self.cue_toggle(t, out);
            }
            return;
        }
        if press && self.mute_on && self.mode == Mode::Note && ev.row < TRACK_ROWS {
            let t = super::note_mode::track_of_pad(ev.row, ev.col);
            if !super::note_mode::no_track(t) {
                self.mask_toggle(t, false, out);
            }
            return;
        }
        if self.mode == Mode::Palette && press {
            let i = self.palette_index(ev.col, ev.row);
            self.say(&format!("COLOUR {i}"));
            return;
        }
        if self.mode == Mode::Session {
            let n = out.len();
            self.session_pad(ev, out);
            if out.len() > n || press {
                return;
            }
        }
        let in_quadrant = ev.row < QUADRANT && ev.col < QUADRANT;
        let step_release = !press && self.step.holds_any() && in_quadrant;
        if self.mode == Mode::Mixer && !step_release {
            self.mixer_pad(ev, out);
            return;
        }
        if self.mode == Mode::Step || step_release {
            self.step_pad(ev, out);
            return;
        }
        let track_pad = self.track_pads != TrackPads::Off && ev.row < TRACK_ROWS;
        let t = super::note_mode::track_of_pad(ev.row, ev.col);
        if track_pad && (press || (t < TRACKS && self.track_held & (1 << t) != 0)) {
            self.track_pad_event(ev, out);
            return;
        }
        self.pad_event(ev, out);
    }

    /// The colour chart's index on a pad: reading order from the top
    /// left.
    pub(super) fn palette_index(&self, x: u8, y: u8) -> u8 {
        self.palette_page * 64 + (7 - y.min(7)) * 8 + x.min(7)
    }

    /// A track the Launchpad chose: shown, said (`announce`), and the
    /// Digitone's active track too (not trusted back from it for a
    /// moment).
    pub(super) fn chose_track(&mut self, before: u8, announce: bool, out: &mut Vec<Act>) {
        self.show_track();
        self.hold_ms = Some(self.now_ms);
        if announce {
            self.say_track();
        }
        if self.notes.track != before {
            out.push(Act::new(ActKind::Select, self.notes.track, 0));
        }
    }

    /// Left and right together: FOLLOW on / off (the first press already
    /// stepped the track: it is put back).
    fn follow_pair(&mut self, other: usize, out: &mut Vec<Act>) {
        let stepped_to = self.notes.track;
        self.notes.track = self.before[other];
        let can_follow = self.is_live() && self.read_ok;
        if !self.follow && !can_follow {
            self.say(if self.is_live() {
                "DN2 CANNOT FOLLOW"
            } else {
                "DN2 NOT READY"
            });
        } else {
            self.follow = !self.follow;
            self.say_on("FOLLOW", self.follow);
        }
        self.chose_track(stepped_to, false, out);
    }

    /// Left (0) / right (1): the previous / next track.
    fn track_button(&mut self, idx: usize, pressed: bool, out: &mut Vec<Act>) {
        let bit = 1u8 << idx;
        let other = 1u8 << (1 - idx);
        if !pressed {
            self.buttons &= !bit;
            return;
        }
        let before = self.notes.track;
        self.before[idx] = before;
        self.notes.track_step(if idx == 0 { -1 } else { 1 });
        self.buttons |= bit;
        if self.buttons & other != 0 {
            self.notes.track = before;
            self.follow_pair(1 - idx, out);
            return;
        }
        self.chose_track(before, true, out);
    }

    /// Custom: from another mode into the step mode last used, in a step
    /// mode to the other one.
    fn custom_button(&mut self) {
        if self.mode == Mode::Step {
            self.step_kind = match self.step_kind {
                Kind::Melodic => Kind::Drum,
                Kind::Drum => Kind::Melodic,
            };
        }
        self.mode = Mode::Step;
        self.step.kind = self.step_kind;
        self.say(match self.step_kind {
            Kind::Melodic => "MELODIC STEP",
            Kind::Drum => "DRUM STEP",
        });
    }

    /// Note: held, the scale page; a tap (short, nothing pressed on the
    /// page) from another mode is Note mode.
    fn note_button(&mut self, down: bool) {
        if down {
            self.page = true;
            self.show_scale_page_of_scale();
            self.note_used = false;
            self.note_down_ms = self.now_ms;
            return;
        }
        self.page = false;
        let tap = self.now_ms.wrapping_sub(self.note_down_ms) < TAP_MS;
        if self.mode != Mode::Note && !self.note_used && tap {
            self.mode = Mode::Note;
            self.say("NOTE MODE");
        }
    }

    /// Session: in the chart a press turns its page, then leaves it.
    /// Elsewhere let go within `SESSION_HOLD_MS` it is the Session page
    /// (on it: back to where it came from); held, `tick` opens the chart.
    fn session_button(&mut self, down: bool) {
        if down {
            if self.mode != Mode::Palette {
                self.sess_down = Some(self.now_ms);
            } else if self.palette_page + 1 < PALETTE_PAGES {
                self.palette_page += 1;
                self.say_chart_page();
            } else {
                self.mode = self.palette_prev;
                if self.mode == Mode::Session {
                    self.sess.open();
                }
                self.say("COLOURS OFF");
            }
            return;
        }
        if self.sess_down.take().is_none() {
            return;
        }
        if self.mode != Mode::Session {
            self.sess_prev = self.mode;
            self.mode = Mode::Session;
            self.sess.open();
            let half = self.half_name();
            self.say(&format!("SESSION {half}"));
            return;
        }
        self.mode = self.sess_prev;
        self.say("SESSION OFF");
    }

    /// The Session button's press is dropped (another control took the
    /// gesture): its release does nothing, a chart it opened closes.
    pub fn session_cancel(&mut self) {
        self.sess_down = None;
        if self.mode != Mode::Palette {
            return;
        }
        self.mode = self.palette_prev;
        if self.mode == Mode::Session {
            self.sess.open();
        }
    }

    fn button_event(&mut self, ev: Ev, out: &mut Vec<Act>) {
        let down = ev.value != 0;
        match ev.idx {
            TOP_NOTE => self.note_button(down),
            TOP_LEFT | TOP_RIGHT => self.track_button(usize::from(ev.idx - TOP_LEFT), down, out),
            TOP_SESSION => self.session_button(down),
            _ if !down => {}
            TOP_CUSTOM => self.custom_button(),
            TOP_CAPTURE => {
                self.mode = Mode::Mixer;
                self.mix.overview();
                self.say("MIXER");
            }
            i if i <= TOP_DOWN => self.up_down(i == TOP_DOWN),
            _ => {}
        }
    }

    /// Up / down: the mixer's banks, the Session page's halves, else the
    /// octave (drum step has none).
    fn up_down(&mut self, down: bool) {
        match self.mode {
            Mode::Mixer => {
                if self.mix.bank_step(if down { 1 } else { -1 }) {
                    let first = u32::from(self.mix.bank() * COLUMNS) + 1;
                    let last = if self.mix.bank() > 0 {
                        u32::from(TRACKS)
                    } else {
                        u32::from(COLUMNS)
                    };
                    self.say(&format!("TRACKS {first}-{last}"));
                }
            }
            Mode::Session => {
                if (self.sess.half() != 0) != down {
                    self.sess.half_step(if down { 1 } else { -1 });
                    let half = self.half_name();
                    self.say(half);
                }
            }
            Mode::Step if self.step_kind == Kind::Drum => {}
            _ => {
                self.notes.octave_step(if down { -1 } else { 1 });
                self.say(&format!("OCTAVE {}", self.notes.octave));
            }
        }
    }

    /// The Session page's half shown.
    pub(super) fn half_name(&self) -> &'static str {
        if self.sess.half() != 0 {
            "BANKS E-H"
        } else {
            "BANKS A-D"
        }
    }

    /// The scene buttons; in the mixer they pick the view, the Session
    /// page has only start / stop.
    fn side_event(&mut self, ev: Ev, out: &mut Vec<Act>) {
        let press = ev.value != 0;
        let own_scene = matches!(self.mode, Mode::Mixer | Mode::Session);
        if ev.idx == SIDE_MUTE && !press && self.mute_on {
            self.mute_on = false;
            return;
        }
        if ev.idx == SIDE_SOLO && !press && self.cue_on {
            if own_scene {
                self.cue_on = false; // (switched to the mixer or Session while held: no solo)
            } else {
                self.cue_button(false, out);
            }
            return;
        }
        if ev.idx == SIDE_RECORD && !press {
            self.rec_release();
            return;
        }
        if ev.idx == SIDE_DELETE && (!own_scene || (!press && self.erase.is_some())) {
            self.delete_button(press, out);
            return;
        }
        if self.mode == Mode::Mixer {
            if press && self.mix.scene(ev.idx) {
                self.say(self.mix.view().name());
            }
            return;
        }
        let session = self.mode == Mode::Session;
        match ev.idx {
            SIDE_RECORD if press && !session => self.record_button(out),
            SIDE_GRID if press && !session && self.grid.ok => self.grid_button(out),
            SIDE_MUTE if !session => self.mute_on = press,
            SIDE_SOLO if press && !session && self.cue_gesture() => self.cue_button(true, out),
            SIDE_SOLO if press && !session => self.mask_toggle(self.notes.track, true, out),
            SIDE_START_STOP if press => self.start_stop(out),
            _ => {}
        }
    }
}
