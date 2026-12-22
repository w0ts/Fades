//! The step modes in the surface: the pad logic's context, its pads, and
//! the Digitone's step answers.

use super::{Mode, Surface};
use crate::act::{Act, Recent};
use crate::live::types::{Page, StepNotes};
use crate::lpx::frame::Ev;
use crate::step::{Button, Ctx, Loops, Say, Unit};

/// Step pads are rows 4..7.
const STEP_ROWS_FROM: u8 = 4;

impl Surface {
    /// What the step pad logic needs; `recent` is a copy of the pushed
    /// notes (so the steps can be changed while it is held).
    pub(super) fn step_ctx<'a>(&self, recent: &'a [Recent]) -> Ctx<'a> {
        let loops = match (self.loop_ok, self.loop_extend) {
            (false, _) => Loops::ViewOnly,
            (true, false) => Loops::Fixed,
            (true, true) => Loops::Extend { max: self.loop_max },
        };
        let held = if self.mute_on {
            Button::Mute
        } else if self.erase.is_some() {
            Button::Delete
        } else {
            Button::None
        };
        Ctx {
            notes: self.notes,
            scale: self.scale,
            can_play: self.can_play,
            transport_playing: self.transport,
            now_ms: self.now_ms,
            recent,
            unit: Unit {
                loops,
                whole: self.loop_whole,
                chord_add: self.chord_add,
                step_mute: self.step_mute_ok,
            },
            held,
            mute: self.mute_mask(),
            cue: self.cue_shown(),
        }
    }

    /// The step logic's pad: its acts; a track it chose becomes the
    /// current one.
    fn step_logic_pad(&mut self, ev: Ev, out: &mut Vec<Act>) {
        let recent = self.recent;
        let mut c = self.step_ctx(&recent);
        self.step.pad(&mut c, ev.col, ev.row, ev.value, out);
        self.notes = c.notes;
    }

    /// Mute held: a drum quadrant pad mutes its track; a step pad mutes
    /// the step (or, a unit without it, says so). `true` when taken here.
    fn step_mute_pad(&mut self, ev: Ev, out: &mut Vec<Act>) -> bool {
        if ev.row >= STEP_ROWS_FROM {
            if self.step_mute_ok {
                return false;
            }
            if self.why_due() {
                self.say("NO STEP MUTE");
            }
            return true;
        }
        if ev.col >= super::input::QUADRANT {
            return false;
        }
        if let Some(t) = self.step.pad_track(ev.col, ev.row) {
            self.mask_toggle(t, false, out);
        }
        true
    }

    /// A pad in a step mode (or the release of one held into another
    /// mode).
    pub(super) fn step_pad(&mut self, ev: Ev, out: &mut Vec<Act>) {
        if self.cue_on
            && ev.value != 0
            && ev.row < STEP_ROWS_FROM
            && ev.col < super::input::QUADRANT
            && let Some(t) = self.step.pad_track(ev.col, ev.row)
        {
            self.cue_toggle(t, out); // a drum track pad: cued, neither selected nor played
            return;
        }
        if self.mute_on && ev.value != 0 {
            if !self.step_mute_pad(ev, out) {
                self.step_logic_pad(ev, out);
            }
            return;
        }
        let before = self.notes.track;
        let n = out.len();
        self.step_logic_pad(ev, out);
        match self.step.take_say() {
            Say::ChordFull => self.say("CHORD FULL"),
            Say::NoChordEdit => self.say("NO CHORD EDIT"),
            Say::None => {}
        }
        if self.notes.track != before {
            self.hold_ms = Some(self.now_ms);
            self.say_track();
        } else if ev.value != 0 && out.len() == n && !self.push && ev.row >= STEP_ROWS_FROM {
            self.say_why_not();
        }
    }

    /// The pages of the current track to read now (STEPS).
    pub fn step_wanted(&self) -> Vec<u8> {
        if let Some(pages) = self.rh_pages_wanted() {
            return pages;
        }
        if self.mode != Mode::Step || !self.is_live() {
            return Vec::new();
        }
        self.step.wanted()
    }

    /// A STEPS page the Digitone answered.
    pub fn on_page(&mut self, pg: &Page) {
        self.rh_on_page(pg);
        self.step.on_page(self.notes.track, pg, self.now_ms);
    }

    /// What the Digitone does with a loop: `loop_ok` it loops (else the
    /// loop pads are page pads), up to `max_len` steps, and `extend` it
    /// lengthens a pattern.
    pub fn set_loop_unit(&mut self, loop_ok: bool, max_len: u8, extend: bool) {
        self.loop_ok = loop_ok;
        self.step.set_paged(!loop_ok);
        self.loop_extend = extend;
        self.loop_max = max_len.min(128);
    }

    /// A loop plays right only when its length divides the pattern's.
    pub fn set_loop_whole(&mut self, whole: bool) {
        self.loop_whole = whole;
    }

    /// The Digitone adds and removes a note of a step's chord.
    pub fn set_chord_add(&mut self, ok: bool) {
        self.chord_add = ok;
    }

    /// The Digitone answers STEP NOTES.
    pub fn set_step_notes(&mut self, ok: bool) {
        self.step_notes = ok;
    }

    /// The Digitone mutes a step (STEP MUTE).
    pub fn set_step_mute(&mut self, ok: bool) {
        self.step_mute_ok = ok;
    }

    /// The held step's notes to read now: (track, step).
    pub fn step_notes_due(&mut self) -> Option<(u8, u8)> {
        if self.mode != Mode::Step {
            return None;
        }
        let step = self.step.take_notes_due(self.now_ms)?;
        (self.is_live() && self.chord_add && self.step_notes).then_some((self.notes.track, step))
    }

    /// The Digitone's STEP NOTES answer.
    pub fn on_step_notes(&mut self, sn: &StepNotes) {
        self.step.on_step_notes(self.notes.track, sn);
    }

    /// The Digitone's count of chord notes it refused as full: a change
    /// says CHORD FULL.
    pub fn set_chord_refused(&mut self, count: u32) {
        if count < self.chord_full_seen {
            self.chord_full_seen = count;
        }
        if count != self.chord_full_seen {
            self.chord_full_seen = count;
            self.say("CHORD FULL");
        }
    }

    /// The Digitone's loop, in steps (length 0: none).
    pub fn on_loop(&mut self, start: u8, len: u8) {
        self.step.set_loop(start, len, self.now_ms);
    }

    /// `true` once after a pushed note showed the page held is old.
    pub fn step_stale(&mut self) -> bool {
        self.mode == Mode::Step && self.step.take_stale()
    }

    /// A page to show is missing: read at once.
    pub fn step_urgent(&self) -> bool {
        self.mode == Mode::Step && self.is_live() && self.step.urgent(self.notes.track)
    }

    /// When a page last came (the host's read pacing).
    pub fn step_pages_ms(&self) -> u32 {
        self.step.pages_ms()
    }

    /// The notes the Digitone played (its push): they light their pads.
    pub fn on_push(&mut self, notes: &[crate::live::types::Note]) {
        for n in notes {
            if n.track >= super::note_mode::TRACKS || n.note > 127 {
                continue;
            }
            self.recent[self.recent_head] = Recent {
                at_ms: self.now_ms,
                track: n.track,
                note: n.note,
                used: true,
            };
            self.recent_head = (self.recent_head + 1) % self.recent.len();
            if n.track == self.notes.track {
                self.step.on_push(n.track, n.step, self.now_ms);
            }
        }
    }

    /// Forgets the notes the Digitone played and the track pads held (the
    /// Digitone went away: nothing it played still sounds).
    pub fn forget_played(&mut self) {
        self.recent = [Recent::default(); crate::act::RECENT];
        self.track_held = 0;
    }

    /// Ms until a light fades by itself (0: none): the host draws again
    /// then.
    pub fn next_light_ms(&self, now_ms: u32) -> u32 {
        let left = if self.push {
            crate::act::next_fade_ms(&self.recent, now_ms)
        } else {
            0
        };
        let h = self.step.head_fade_ms(now_ms);
        match (left, h) {
            (0, h) => h,
            (l, 0) => l,
            (l, h) => l.min(h),
        }
    }
}
