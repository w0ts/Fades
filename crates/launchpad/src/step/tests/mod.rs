//! The step modes, driven as the app does: presses, the Digitone's pages,
//! the clock, and the frame read back.

mod chord;
mod loops;
mod pages;
mod playhead;
mod quadrant;
mod section;
mod steps;

use super::{Button, Ctx, Kind, Loops, Steps, Unit};
use crate::act::{Act, Recent};
use crate::live::types::Page;
use crate::lpx::frame::Frame;
use crate::note::{Notes, Scale};
use crate::scales;

/// No act.
const NONE: [Act; 0] = [];

fn major() -> &'static Scale {
    scales::get(scales::MAJOR).expect("major")
}

/// The app around the step modes.
struct Rig {
    s: Steps,
    n: Notes,
    unit: Unit,
    can_play: bool,
    transport_playing: bool,
    now: u32,
    recent: [Recent; 8],
    held: Button,
    mute: u32,
}

impl Rig {
    fn new(kind: Kind) -> Self {
        Self {
            s: Steps::new(kind),
            n: Notes::default(),
            unit: Unit {
                loops: Loops::ViewOnly,
                whole: false,
                chord_add: true,
                step_mute: true,
            },
            can_play: true,
            transport_playing: false,
            now: 1000,
            recent: [Recent::default(); 8],
            held: Button::None,
            mute: 0,
        }
    }

    /// A unit that loops (within the pattern), fed a pattern of 4 pages.
    fn looping(kind: Kind) -> Self {
        let mut r = Self::new(kind);
        r.unit.loops = Loops::Fixed;
        r.feed(0, 4, false);
        r
    }

    /// A unit that loops and lengthens its pattern up to `max` steps, fed
    /// a pattern of `pages` pages.
    fn extending(pages: u8, max: u8) -> Self {
        let mut r = Self::new(Kind::Drum);
        r.unit.loops = Loops::Extend { max };
        r.feed(0, pages, false);
        r
    }

    /// The app tells the steps what the unit can do.
    fn sync(&mut self) {
        self.s.set_paged(self.unit.loops == Loops::ViewOnly);
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            notes: self.n,
            scale: major(),
            can_play: self.can_play,
            transport_playing: self.transport_playing,
            now_ms: self.now,
            recent: &self.recent,
            unit: self.unit,
            held: self.held,
            mute: self.mute,
            cue: 0,
        }
    }

    /// The Digitone played `note` on `track` at `at`.
    fn played(&mut self, slot: usize, track: u8, note: u8, at: u32) {
        self.recent[slot] = Recent {
            at_ms: at,
            track,
            note,
            used: true,
        };
    }

    /// The unit's page answer for the current track; it agrees with the
    /// loop shown.
    fn feed(&mut self, page: u8, pages: u8, every4: bool) {
        let mut pg = page_of(self.n.track, page, pages, every4);
        self.sync();
        (pg.loop_start, pg.loop_len) = self.s.loop_steps();
        self.s.on_page(self.n.track, &pg, self.now);
    }

    fn on_page(&mut self, pg: &Page) {
        self.sync();
        self.s.on_page(self.n.track, pg, self.now);
    }

    fn press(&mut self, x: u8, y: u8, v: u8) -> Vec<Act> {
        self.sync();
        let mut out = Vec::new();
        let mut c = Ctx {
            notes: self.n,
            scale: major(),
            can_play: self.can_play,
            transport_playing: self.transport_playing,
            now_ms: self.now,
            recent: &self.recent,
            unit: self.unit,
            held: self.held,
            mute: self.mute,
            cue: 0,
        };
        self.s.pad(&mut c, x, y, v, &mut out);
        self.n = c.notes;
        out
    }

    /// A melodic step pad pressed and let go: the acts of both.
    fn tap(&mut self, x: u8, y: u8) -> Vec<Act> {
        let mut out = self.press(x, y, 100);
        out.extend(self.press(x, y, 0));
        out
    }

    fn colour(&mut self, x: u8, y: u8) -> u8 {
        self.sync();
        let mut f = Frame::default();
        self.s.frame(&self.ctx(), &mut f);
        f.pad(usize::from(x), usize::from(y)).color
    }

    /// Loop pad `i` (x 4..7, y 3..0 in reading order).
    fn lp(&mut self, i: u8, v: u8) -> Vec<Act> {
        self.press(4 + i % 4, 3 - i / 4, v)
    }

    fn lcol(&mut self, i: u8) -> u8 {
        self.colour(4 + i % 4, 3 - i / 4)
    }

    /// Block `a` held, block `b` pressed, both let go: the second press's
    /// acts.
    fn range(&mut self, a: u8, b: u8) -> Vec<Act> {
        self.lp(a, 100);
        let out = self.lp(b, 100);
        self.lp(b, 0);
        self.lp(a, 0);
        out
    }

    /// Pad `i` twice, 100 ms apart, held 100 ms: the second press's acts.
    fn double_tap(&mut self, i: u8) -> Vec<Act> {
        self.lp(i, 100);
        self.now += 100;
        self.lp(i, 0);
        self.now += 100;
        let out = self.lp(i, 100);
        self.lp(i, 0);
        out
    }

    /// The firmware's read: the pages the steps ask for, the unit's
    /// pattern `pages` long.
    fn refresh(&mut self, pages: u8) {
        self.sync();
        for p in self.s.wanted() {
            self.feed(p, pages, false);
        }
    }

    /// The step a press on step pad (x, y) names, `None` when it does
    /// nothing (the press is undone by a second one).
    fn step_at(&mut self, x: u8, y: u8) -> Option<u8> {
        let out = self.press(x, y, 100);
        if out.len() != 1 {
            return None;
        }
        self.press(x, y, 100);
        Some(out[0].step)
    }

    /// The 32 step pads, row by row from the top left: '.' dark, '#' lit.
    fn smap(&mut self) -> String {
        let rows: Vec<String> = (4..8u8)
            .rev()
            .map(|y| {
                (0..8)
                    .map(|x| if self.colour(x, y) == 0 { '.' } else { '#' })
                    .collect()
            })
            .collect();
        rows.join("/")
    }

    /// The loop pads `0..n`: '.' dark, 'W' white, 'R' red, '?' else.
    fn lmap(&mut self, n: u8) -> String {
        (0..n)
            .map(|i| match self.lcol(i) {
                0 => '.',
                super::COLOR_SECTION => 'W',
                super::COLOR_TRACK_PLAYING => 'R',
                _ => '?',
            })
            .collect()
    }
}

/// The unit's page `page` of `track`, a pattern `pages` long: a trig on
/// every 4th step when `every4`, note 40 + step.
fn page_of(track: u8, page: u8, pages: u8, every4: bool) -> Page {
    let mut pg = Page {
        track,
        page,
        pages,
        length: pages * 16,
        ..Page::default()
    };
    for (i, st) in (0u8..).zip(pg.step.iter_mut()) {
        st.trig = u8::from(every4 && i % 4 == 0);
        st.note = 40 + i;
        st.vel = 100;
        st.len = 14;
    }
    pg
}
