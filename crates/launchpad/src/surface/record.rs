//! Delete (scene 4) and Record (scene 8). A Record tap arms the
//! Digitone's live record; held, the tap is undone, a bar fills on the
//! screen, and at its end every step of the track that holds a trig is
//! cleared, a few at a time.

use super::{
    RECHOLD_ARM_MS, RECHOLD_BARS, RECHOLD_CHUNK, RECHOLD_CLEAR_MS, RECHOLD_GAP_MS, RECHOLD_SCAN_MS,
    RECORD_HOLD_MS, Surface, TXT_DELETE, within,
};
use crate::act::{Act, ActKind};
use crate::live::types::{PAGE_STEPS, Page, REC_ARMED, REC_RECORDING, StepOp};
use crate::mixer::Write;
use crate::step::{PAGES, WANT_MAX};

/// The steps a clear goes through: 8 pages of 16.
const CLEAR_STEPS: usize = PAGES as usize * PAGE_STEPS;

/// The Digitone's live record as the button shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rec {
    /// The Digitone has RECORD.
    pub ok: bool,
    /// Armed or recording.
    pub on: bool,
    /// A press set `on` at this time: an older status does not undo it.
    hold: Option<u32>,
    /// The Digitone's count of arms it refused (grid / step recording).
    busy_seen: u32,
}

impl Rec {
    pub fn new() -> Self {
        Self {
            ok: true,
            on: false,
            hold: None,
            busy_seen: 0,
        }
    }
}

/// Where a Record hold stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Stage {
    #[default]
    None,
    /// Down, not yet long enough.
    Down,
    /// The bar fills.
    Ring,
    /// The steps are being cleared.
    Clearing,
    Done,
}

/// A Record hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct RecHold {
    pub(super) stage: Stage,
    /// When it went down, and the record state before the press.
    down_ms: u32,
    prev: bool,
    /// When the bar (then the clear) started.
    t1: u32,
    track: u8,
    /// The bar's steps said last.
    bar: u32,
    /// The next step the clear looks at.
    cursor: usize,
    /// The last chunk of clears.
    chunk_ms: u32,
    /// Bit s: step s holds a trig (from the pages read).
    trig: u128,
    /// The track's pages, and bit p: page p read.
    pages: u8,
    seen: u8,
    /// The Digitone's count of STEP writes it refused.
    busy_seen: u8,
}

impl RecHold {
    fn scanning(&self) -> bool {
        matches!(self.stage, Stage::Ring | Stage::Clearing)
    }

    fn scanned(&self) -> bool {
        self.pages > 0 && u16::from(self.seen) == (1u16 << self.pages) - 1
    }

    fn trig(&self, step: usize) -> bool {
        self.trig >> step & 1 != 0
    }
}

impl Surface {
    /// Delete held: the Digitone erases the track's steps as its playhead
    /// passes; let go, it stops (in any mode).
    pub(super) fn delete_button(&mut self, press: bool, out: &mut Vec<Act>) {
        if !press {
            if let Some(t) = self.erase.take() {
                out.push(Act::new(ActKind::Erase, t, 0));
            }
            return;
        }
        if self.erase.is_some() {
            return;
        }
        if !self.is_live() {
            self.say_why_not();
            return;
        }
        let t = self.notes.track;
        self.erase = Some(t);
        self.say(TXT_DELETE);
        let mut a = Act::new(ActKind::Erase, t, 0);
        a.vel = 1;
        out.push(a);
    }

    /// Record: arm / disarm; the light follows at once, then the
    /// Digitone's own state.
    pub(super) fn record_button(&mut self, out: &mut Vec<Act>) {
        if !self.rec.ok {
            self.say("RECORD: DN2 TOO OLD");
            return;
        }
        if !self.is_live() {
            self.say_why_not();
            return;
        }
        if self.rh.stage != Stage::Clearing {
            self.rh.stage = Stage::Down;
            self.rh.prev = self.rec.on;
            self.rh.down_ms = self.now_ms;
        }
        self.rec.on = !self.rec.on;
        self.rec.hold = Some(self.now_ms);
        self.say_on("RECORD", self.rec.on);
        let mut a = Act::new(ActKind::Record, self.notes.track, 0);
        a.vel = u8::from(self.rec.on);
        out.push(a);
    }

    /// Record let go: a hold not yet clearing ends, nothing done.
    pub(super) fn rec_release(&mut self) {
        if self.rh.stage != Stage::Clearing {
            self.rh.stage = Stage::None;
        }
    }

    /// The Launchpad went away: no hold.
    pub(super) fn rh_cancel(&mut self) {
        self.rh.stage = Stage::None;
    }

    /// The Digitone's RECORD: `ok` it has it; `bits` its record state
    /// (`REC_ARMED`, `REC_RECORDING`) when known; `busy` its count of arms
    /// refused because grid or step recording is on.
    pub fn set_record(&mut self, ok: bool, bits: Option<u8>, busy: u32) {
        if self.rec.ok && !ok {
            self.rec.on = false;
            self.say("RECORD: DN2 TOO OLD");
        }
        self.rec.ok = ok;
        if busy < self.rec.busy_seen {
            self.rec.busy_seen = busy;
        }
        if busy != self.rec.busy_seen {
            self.rec.busy_seen = busy;
            self.rec.on = false;
            self.rec.hold = None;
            self.say("GRID/STEP REC IS ON");
        }
        if let Some(b) = bits
            && !within(self.now_ms, self.rec.hold, RECORD_HOLD_MS)
        {
            self.rec.on = b & (REC_ARMED | REC_RECORDING) != 0;
        }
    }

    /// The Digitone's count of STEP writes it refused (queue full): the
    /// clear goes back over that many trigs.
    pub fn set_step_busy(&mut self, busy: u32) {
        let busy = u8::try_from(busy & 0xFF).unwrap_or(0);
        let mut d = busy.wrapping_sub(self.rh.busy_seen);
        self.rh.busy_seen = busy;
        while d > 0 && self.rh.stage == Stage::Clearing && self.rh.cursor > 0 {
            self.rh.cursor -= 1;
            if self.rh.trig(self.rh.cursor) {
                d -= 1;
            }
        }
    }

    /// The acts that come with time: the Record hold's, else the mixer's
    /// slow faders. Call on every pass, after `tick`.
    pub fn pump_acts(&mut self, out: &mut Vec<Act>) {
        let n = out.len();
        self.rh_pump(out);
        if out.len() > n {
            return;
        }
        if !self.is_live() || !self.mix_writes {
            self.mix.stop_slides();
            return;
        }
        let mut w: Vec<Write> = Vec::new();
        self.mix.slides(self.now_ms, &mut w);
        out.extend(w.into_iter().map(Write::act));
    }

    fn rh_bar(&mut self, steps: u32) {
        let bar: String = (0..RECHOLD_BARS)
            .map(|i| if i < steps { '#' } else { '.' })
            .collect();
        self.rh.bar = steps;
        self.say(&format!("CLEAR T{} {bar}", u32::from(self.rh.track) + 1));
    }

    fn rh_pump(&mut self, out: &mut Vec<Act>) {
        if matches!(self.rh.stage, Stage::None | Stage::Done) {
            return;
        }
        if !self.is_live() {
            self.rh.stage = Stage::None;
            return;
        }
        match self.rh.stage {
            Stage::Clearing => self.rh_clear(out),
            Stage::Down => self.rh_arm(out),
            _ => self.rh_ring(out),
        }
    }

    /// Down long enough: the tap's arm is undone, the bar starts.
    fn rh_arm(&mut self, out: &mut Vec<Act>) {
        if self.now_ms.wrapping_sub(self.rh.down_ms) < RECHOLD_ARM_MS {
            return;
        }
        self.rh.stage = Stage::Ring;
        self.rh.t1 = self.now_ms;
        self.rh.track = self.notes.track;
        self.rec.on = self.rh.prev;
        self.rec.hold = Some(self.now_ms);
        self.rh.trig = 0;
        self.rh.pages = 0;
        self.rh.seen = 0;
        self.rh_bar(0);
        let mut a = Act::new(ActKind::Record, self.rh.track, 0);
        a.vel = u8::from(self.rh.prev);
        out.push(a);
    }

    /// The bar fills; at its end the clear starts. Another track chosen
    /// meanwhile: nothing is cleared.
    fn rh_ring(&mut self, out: &mut Vec<Act>) {
        let el = self.now_ms.wrapping_sub(self.rh.t1);
        if self.notes.track != self.rh.track {
            self.rh.stage = Stage::Done;
            return;
        }
        if el >= RECHOLD_CLEAR_MS {
            self.rh.stage = Stage::Clearing;
            self.rh.t1 = self.now_ms;
            self.rh.cursor = 0;
            self.rh.chunk_ms = self.now_ms.wrapping_sub(RECHOLD_GAP_MS);
            self.say(&format!("T{} CLEARED", u32::from(self.rh.track) + 1));
            self.rh_clear(out);
            return;
        }
        let steps = el * RECHOLD_BARS / RECHOLD_CLEAR_MS;
        if steps != self.rh.bar {
            self.rh_bar(steps);
        }
    }

    /// Every step that holds a trig, `RECHOLD_CHUNK` a pass,
    /// `RECHOLD_GAP_MS` apart; it waits for the track's pages.
    fn rh_clear(&mut self, out: &mut Vec<Act>) {
        let now = self.now_ms;
        if !self.rh.scanned() && now.wrapping_sub(self.rh.t1) < RECHOLD_SCAN_MS {
            return;
        }
        if now.wrapping_sub(self.rh.chunk_ms) < RECHOLD_GAP_MS {
            return;
        }
        let mut n = 0;
        while self.rh.cursor < CLEAR_STEPS && n < RECHOLD_CHUNK {
            if self.rh.trig(self.rh.cursor) {
                let mut a = Act::new(ActKind::Step, self.rh.track, 0);
                a.vel = 255;
                a.step = super::byte(self.rh.cursor);
                a.op = StepOp::Clear as u8;
                a.len = 255;
                out.push(a);
                n += 1;
            }
            self.rh.cursor += 1;
        }
        if n > 0 {
            self.rh.chunk_ms = now;
        }
        if self.rh.cursor >= CLEAR_STEPS && now.wrapping_sub(self.rh.chunk_ms) >= 3 * RECHOLD_GAP_MS
        {
            self.rh.stage = Stage::Done;
        }
    }

    /// A Record hold reads every page of its track: the ones still to
    /// read (`None`: no hold reading).
    pub(super) fn rh_pages_wanted(&self) -> Option<Vec<u8>> {
        if !self.rh.scanning() || !self.is_live() || self.rh.scanned() {
            return None;
        }
        let pages = self.rh.pages.max(1);
        Some(
            (0..pages)
                .filter(|p| self.rh.seen >> p & 1 == 0)
                .take(WANT_MAX)
                .collect(),
        )
    }

    /// A page of the held track: which of its steps hold a trig.
    pub(super) fn rh_on_page(&mut self, pg: &Page) {
        let fits = pg.pages > 0 && pg.pages <= PAGES && pg.page < pg.pages;
        if !self.rh.scanning() || pg.track != self.rh.track || !fits {
            return;
        }
        let first = usize::from(pg.page) * PAGE_STEPS;
        let mut bits = 0u128;
        for (i, st) in pg.step.iter().enumerate().take(PAGE_STEPS) {
            if st.trig != 0 {
                bits |= 1 << (first + i);
            }
        }
        let page_mask = 0xFFFFu128 << first;
        self.rh.trig = (self.rh.trig & !page_mask) | bits;
        self.rh.pages = pg.pages;
        self.rh.seen |= 1 << pg.page;
    }

    /// A Record hold reads its track's pages now.
    pub fn record_hold_reads(&self) -> bool {
        self.rh.scanning()
    }
}
