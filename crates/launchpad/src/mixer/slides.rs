//! Slow faders: a held fader pad let go starts a slide to its step, whose
//! speed the time held picks.

use crate::live::types::MixParam;

use super::views::{SWEEP_QS, set_value, steps, value};
use super::{
    COLUMNS, HOLD_STEP_MS, HOLD_STEPS, Mixer, SLIDE_FIRST_MS, SLIDE_TICK_MS, SLIDES, Slide, View,
    Write,
};

/// A slide moves this much per sweep.
const FULL_RANGE: u64 = 127;

impl Slide {
    /// Where it is at `now_ms`: 127 every `sweep_ms` from `start_ms`,
    /// never past its target.
    fn at(&self, now_ms: u32) -> u8 {
        let moved =
            u64::from(now_ms.wrapping_sub(self.start_ms)) * FULL_RANGE / u64::from(self.sweep_ms);
        if self.from < self.target {
            let span = u64::from(self.target - self.from);
            if moved >= span {
                self.target
            } else {
                self.from + moved as u8
            }
        } else {
            let span = u64::from(self.from - self.target);
            if moved >= span {
                self.target
            } else {
                self.from - moved as u8
            }
        }
    }
}

/// The sweep step a hold of `held_ms` picks (0 .. `HOLD_STEPS` - 1).
fn hold_step(held_ms: u32) -> usize {
    let all = HOLD_STEP_MS * HOLD_STEPS;
    if held_ms >= all {
        (HOLD_STEPS - 1) as usize
    } else {
        (held_ms * (HOLD_STEPS - 1) / all) as usize
    }
}

impl Mixer {
    /// The held fader pad (x, y) let go: the slide to its step starts (a
    /// tap lands at once) and its first step is due now: the write, the
    /// local copy moved. `None` for a pad that was not its column's held
    /// one.
    pub fn release(&mut self, x: u8, y: u8, now_ms: u32) -> Option<Write> {
        if x >= COLUMNS {
            return None;
        }
        let h = self.hold[usize::from(x)].filter(|h| h.y == y)?;
        self.hold[usize::from(x)] = None;
        let step = hold_step(now_ms.wrapping_sub(h.ms));
        let target = steps(h.view)[usize::from(h.y)];
        let slot = self.slide_for(h.track, h.view);
        if self.slide[slot].is_some_and(|s| s.track == h.track && s.view == h.view) {
            self.slide[slot] = None; // a new release on the same fader replaces its slide
        }
        if SWEEP_QS[step] == 0 {
            self.held = Some(now_ms);
            return Some(self.value_write(h.track, h.view, target));
        }
        let param = h.view.param()?;
        self.slide_serial = self.slide_serial.wrapping_add(1);
        let mut sl = Slide {
            track: h.track,
            view: h.view,
            from: value(self.m.t[usize::from(h.track)], param),
            target,
            sent: 0,
            start_ms: now_ms.wrapping_sub(SLIDE_FIRST_MS),
            sweep_ms: SWEEP_QS[step] * 250,
            serial: self.slide_serial,
        };
        sl.sent = sl.at(now_ms);
        let w = self.value_write(h.track, h.view, sl.sent);
        if sl.sent == target {
            self.slide[slot] = None;
            self.held = Some(now_ms);
        } else {
            self.slide[slot] = Some(sl);
        }
        Some(w)
    }

    /// The slides' writes due now (at most one per slide, every
    /// `SLIDE_TICK_MS`), pushed to `out`; the local copy moves with them.
    pub fn slides(&mut self, now_ms: u32, out: &mut Vec<Write>) {
        if now_ms.wrapping_sub(self.tick_ms) < SLIDE_TICK_MS {
            return;
        }
        self.tick_ms = now_ms;
        for i in 0..SLIDES {
            let Some(mut sl) = self.slide[i] else {
                continue;
            };
            let v = sl.at(now_ms);
            if v == sl.sent {
                continue; // a slow slide: not a whole step yet
            }
            sl.sent = v;
            out.push(self.value_write(sl.track, sl.view, v));
            if v == sl.target {
                self.slide[i] = None;
                self.held = Some(now_ms); // older readings kept off a moment
            } else {
                self.slide[i] = Some(sl);
            }
        }
    }

    /// Every slide and held pad ends (live control or the mixer writes
    /// are gone).
    pub fn stop_slides(&mut self) {
        self.slide = [None; SLIDES];
        self.drop_holds();
    }

    /// The slot of this track and fader's slide (it is replaced), else a
    /// free one, else the oldest.
    fn slide_for(&self, track: u8, view: View) -> usize {
        if let Some(i) = self
            .slide
            .iter()
            .position(|s| s.is_some_and(|s| s.track == track && s.view == view))
        {
            return i;
        }
        if let Some(i) = self.slide.iter().position(Option::is_none) {
            return i;
        }
        self.slide
            .iter()
            .enumerate()
            .min_by_key(|(_, s)| s.map_or(0, |s| s.serial))
            .map_or(0, |(i, _)| i)
    }

    /// A fader's value set locally, and its write.
    /// (Only fader views are held or slide; another view writes LEVEL.)
    fn value_write(&mut self, track: u8, view: View, v: u8) -> Write {
        let param = view.param().unwrap_or(MixParam::Level);
        set_value(&mut self.m.t[usize::from(track)], param, v);
        Write::Value {
            track,
            param,
            value: v,
        }
    }
}
