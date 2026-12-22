//! The Digitone's pages (STEPS): which to read, and what a read changes.

use super::{EDIT_HOLD_MS, LOOP_HOLD_MS, PAGES, Steps, VIEW_STEPS, WANT_MAX, byte};
use crate::live::types::{CHORD_NOTES, PAGE_STEPS, Page};

impl Steps {
    /// The pages of the current track to read now (1..=`WANT_MAX`): the
    /// ones the lit pads need; page 0 until the length is known.
    pub fn wanted(&self) -> Vec<u8> {
        let known = usize::from(self.pages_known);
        if known == 0 {
            return vec![0];
        }
        let v = self.view();
        let (_, to) = self.section();
        let mut last = v + VIEW_STEPS - 1;
        if to > 0 && last > to - 1 {
            last = to - 1;
        }
        let first = v / PAGE_STEPS;
        let mut pages: Vec<u8> = (first..=last / PAGE_STEPS)
            .take_while(|&p| p < known)
            .take(WANT_MAX)
            .map(byte)
            .collect();
        if pages.is_empty() {
            pages.push(byte(first.min(known - 1)));
        }
        pages
    }

    /// A page to show is missing or is another track's (just switched):
    /// read at once.
    pub fn urgent(&self, track: u8) -> bool {
        self.wanted()
            .iter()
            .any(|&p| self.page_of(usize::from(p), track).is_none())
    }

    /// True once after a pushed note showed the page held is old.
    pub fn take_stale(&mut self) -> bool {
        std::mem::take(&mut self.stale)
    }

    /// A page the Digitone answered; `track` is the current track (a page
    /// of another is dropped). The previous track's steps stay drawn for
    /// `STALE_MS` until the new ones come.
    pub fn on_page(&mut self, track: u8, pg: &Page, now_ms: u32) {
        if pg.track != track || pg.page >= PAGES || pg.pages == 0 || pg.pages > PAGES {
            return;
        }
        if self
            .ext
            .is_some_and(|e| pg.length >= e.len || now_ms.wrapping_sub(e.ms) >= LOOP_HOLD_MS)
        {
            self.ext = None;
        }
        self.pages_known = pg.pages;
        self.length = pg.length;
        if let Some(e) = self.ext {
            let need = byte(usize::from(e.len).div_ceil(PAGE_STEPS));
            self.pages_known = self.pages_known.max(need);
        }
        if self.paged && self.first_page >= self.pages_known {
            self.first_page = self.pages_known - 1;
            self.drop_pages();
        }
        self.set_loop(pg.loop_start, pg.loop_len, now_ms);
        let v = self.view();
        let page = usize::from(pg.page);
        if page < v / PAGE_STEPS || page > (v + VIEW_STEPS - 1) / PAGE_STEPS {
            return;
        }
        let ours = self.page_of(page, track).is_some();
        if ours
            && self
                .edit_ms
                .is_some_and(|ms| now_ms.wrapping_sub(ms) < EDIT_HOLD_MS)
        {
            return;
        }
        let list = if ours { self.kept_list(pg) } else { None };
        let slot = page % super::SLOTS;
        let mut new = *pg;
        if let (Some(list), Some(h)) = (list, self.hold) {
            let st = &mut new.step[usize::from(h.step) % PAGE_STEPS];
            st.listed = 1;
            st.chord = list;
        }
        self.pg[slot] = Some(new);
        self.pages_ms = now_ms;
        self.stale = false;
        self.edit_ms = None;
    }

    /// The held step's notes came from STEP NOTES (listed); a page lists
    /// only the main note: keep the list while the count agrees.
    fn kept_list(&self, pg: &Page) -> Option<[u8; CHORD_NOTES]> {
        let h = self.hold?;
        let step = usize::from(h.step);
        if step / PAGE_STEPS != usize::from(pg.page) {
            return None;
        }
        let old = &self.pg[step / PAGE_STEPS % super::SLOTS].as_ref()?.step[step % PAGE_STEPS];
        let now = &pg.step[step % PAGE_STEPS];
        (old.listed != 0 && now.listed == 0 && now.trig == old.trig && now.notes == old.notes)
            .then_some(old.chord)
    }
}
