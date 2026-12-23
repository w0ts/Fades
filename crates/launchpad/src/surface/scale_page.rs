//! The scale page (Note held). Rows from the top:
//!
//! - 0: absolute root, horizontal, fixed velocity, -, the layouts chords /
//!   diatonic / chromatic, the track pads (off, trigger, select).
//! - 1: the black keys; pad 3 the relative scale, pad 7 a fifth down.
//! - 2: the white keys C..B; pad 8 a fifth up.
//! - 3: the scale pages (browsing only).
//! - 4, 5: the scales of the page shown.
//! - 6, 7: the tracks (a press makes one the current track).

use super::messages::NOTE_NAME;
use super::{
    AMBER, AMBER_THIRD, BLUE, BLUE_THIRD, COLOR_FIXED_VEL, COLOR_FIXED_VEL_OFF, COLOR_MODE,
    COLOR_TRACK_IDLE, COLOR_TRACKS_SPLIT, COLOR_TRIG_IDLE, GREEN, GREEN_THIRD, RED, RED_THIRD,
    SCALES_PER_PAGE, Surface, TRACK_ROWS, TrackPads, byte,
};
use crate::act::{Act, ActKind};
use crate::lpx::frame::Ev;
use crate::note::Layout;
use crate::scales;

/// C D E F G A B.
const WHITE_KEY: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
/// Row 0's pads 5, 6, 7.
const LAYOUTS: [(Layout, &str); 3] = [
    (Layout::Chords, "CHORDS"),
    (Layout::Diatonic, "DIATONIC"),
    (Layout::Chromatic, "CHROMATIC"),
];
/// The row of the scale page pads, and the first row of scales.
const SCALE_PAGE_ROW: u8 = 3;
const FIRST_SCALE_ROW: u8 = 4;
const FIRST_TRACK_ROW: u8 = 8 - TRACK_ROWS;
/// The circle of fifths, in semitones.
const FIFTH_UP: u8 = 7;
const FIFTH_DOWN: u8 = 5;
/// A minor key's relative major is a minor third up; a major key's
/// relative minor a major sixth up.
const MINOR_THIRD_UP: u8 = 3;
const MAJOR_SIXTH_UP: u8 = 9;

fn on_off(on: bool, on_colour: u8, off_colour: u8) -> u8 {
    if on { on_colour } else { off_colour }
}

fn is_black_key_pad(x: u8) -> bool {
    matches!(x, 0 | 1 | 3 | 4 | 5)
}

/// The scale pages: one pad each.
fn scale_pages() -> u8 {
    byte(scales::COUNT.div_ceil(SCALES_PER_PAGE))
}

impl Surface {
    fn scale_idx(&self) -> Option<usize> {
        scales::index_of(self.scale)
    }

    fn set_scale(&mut self, idx: usize) {
        if let Some(s) = scales::get(idx) {
            self.scale = s;
            self.scale_page = byte(idx / SCALES_PER_PAGE);
            self.say(&format!("SCALE {}", s.name));
        }
    }

    /// The page opens on the page that holds the scale in use.
    pub(super) fn show_scale_page_of_scale(&mut self) {
        if let Some(idx) = self.scale_idx() {
            self.scale_page = byte(idx / SCALES_PER_PAGE);
        }
    }

    /// Major and the minor last used, minor and major pentatonic; another
    /// scale has none.
    fn relative_scale(&mut self) {
        let idx = self.scale_idx();
        let (to, up) = match idx {
            Some(scales::MAJOR) => (self.minor_idx, MAJOR_SIXTH_UP),
            Some(i @ (scales::MINOR | scales::HARMONIC_MINOR | scales::MELODIC_MINOR)) => {
                self.minor_idx = i;
                (scales::MAJOR, MINOR_THIRD_UP)
            }
            Some(scales::MINOR_PENTATONIC) => (scales::MAJOR_PENTATONIC, MINOR_THIRD_UP),
            Some(scales::MAJOR_PENTATONIC) => (scales::MINOR_PENTATONIC, MAJOR_SIXTH_UP),
            _ => {
                self.say("NO RELATIVE SCALE");
                return;
            }
        };
        self.set_scale(to);
        self.notes.key = (self.notes.key + up) % 12;
        let key = NOTE_NAME[usize::from(self.notes.key)];
        self.say(&format!("{key} {}", self.scale.name));
    }

    /// A press on the scale page: the bottom rows choose a track; another
    /// pad edits the page, and a new scale or key goes to the Digitone.
    pub(super) fn page_press(&mut self, ev: Ev, out: &mut Vec<Act>) {
        let (idx0, key0, before) = (self.scale_idx(), self.notes.key, self.notes.track);
        self.note_used = true;
        if ev.row < TRACK_ROWS {
            let t = super::note_mode::track_of_pad(ev.row, ev.col);
            if super::note_mode::no_track(t) {
                return;
            }
            self.notes.track = t;
            self.chose_track(before, true, out);
            return;
        }
        self.page_pad_press(ev.col, ev.row);
        let Some(idx1) = self.scale_idx() else {
            return;
        };
        if Some(idx1) != idx0 || self.notes.key != key0 {
            let mut a = Act::new(ActKind::Scale, self.notes.track, byte(idx1));
            a.vel = self.notes.key;
            out.push(a);
        }
    }

    /// The scale page's pad (x, y from the bottom) pressed.
    fn page_pad_press(&mut self, x: u8, y: u8) {
        match 7 - y.min(7) {
            0 => self.toggle_press(x),
            r @ (1 | 2) => self.key_press(r, x),
            SCALE_PAGE_ROW => {
                if x < scale_pages() {
                    let first = usize::from(x) * SCALES_PER_PAGE;
                    let last = (first + SCALES_PER_PAGE).min(scales::COUNT);
                    self.scale_page = x;
                    self.say(&format!("SCALES {}-{last}", first + 1));
                }
            }
            r if r >= FIRST_TRACK_ROW => {}
            r => {
                if let Some(idx) = self.scale_of_pad(r, x) {
                    self.set_scale(idx);
                }
            }
        }
    }

    /// The scale page's pad (x, y from the bottom): its colour, 0 dark.
    pub(super) fn page_pad_colour(&self, x: u8, y: u8) -> u8 {
        match 7 - y.min(7) {
            0 => self.toggle_colour(x),
            r @ (1 | 2) => self.key_colour(r, x),
            SCALE_PAGE_ROW if x < scale_pages() => on_off(x == self.scale_page, AMBER, AMBER_THIRD),
            SCALE_PAGE_ROW => 0,
            r if r >= FIRST_TRACK_ROW => {
                self.track_colour(super::note_mode::track_of_pad(y, x), false)
            }
            r => self.scale_of_pad(r, x).map_or(0, |idx| {
                on_off(Some(idx) == self.scale_idx(), BLUE, BLUE_THIRD)
            }),
        }
    }

    /// Row 0: the switches.
    fn toggle_press(&mut self, x: u8) {
        match x {
            0 => {
                self.notes.absolute = !self.notes.absolute;
                self.say_on("ABSOLUTE ROOT", self.notes.absolute);
            }
            1 if self.notes.layout != Layout::Diatonic => self.say("DIATONIC ONLY"),
            1 => {
                self.notes.horizontal = !self.notes.horizontal;
                self.say_on("HORIZONTAL", self.notes.horizontal);
            }
            2 => {
                self.fixed_vel = !self.fixed_vel;
                self.say_on("FIXED VELOCITY", self.fixed_velocity());
            }
            4..=6 => {
                let (layout, name) = LAYOUTS[usize::from(x - 4)];
                self.notes.set_layout(layout);
                self.say(&format!("LAYOUT {name}"));
            }
            7 => {
                self.track_pads = self.track_pads.next();
                self.say(&format!("TRACK PADS {}", self.track_pads.name()));
            }
            _ => {}
        }
    }

    fn toggle_colour(&self, x: u8) -> u8 {
        match x {
            0 => on_off(self.notes.absolute, RED, RED_THIRD),
            1 => on_off(self.notes.horizontal, GREEN, GREEN_THIRD),
            2 => on_off(self.fixed_velocity(), COLOR_FIXED_VEL, COLOR_FIXED_VEL_OFF),
            4..=6 => on_off(
                self.notes.layout == LAYOUTS[usize::from(x - 4)].0,
                RED,
                RED_THIRD,
            ),
            7 => match self.track_pads {
                TrackPads::Off => COLOR_MODE,
                TrackPads::Trigger => COLOR_TRIG_IDLE,
                TrackPads::Select => COLOR_TRACK_IDLE,
                TrackPads::Split => COLOR_TRACKS_SPLIT,
            },
            _ => 0,
        }
    }

    /// Rows 1 and 2: a key, or the relative scale and the fifths.
    fn key_press(&mut self, r: u8, x: u8) {
        if let Some(k) = key_of_pad(r, x) {
            self.notes.key = k;
            self.say_key();
        } else if r == 1 && x == 2 {
            self.relative_scale();
        } else if r == 2 || x == 6 {
            let step = if r == 1 { FIFTH_DOWN } else { FIFTH_UP };
            self.notes.key = (self.notes.key + step) % 12;
            self.say_key();
        }
    }

    fn key_colour(&self, r: u8, x: u8) -> u8 {
        match key_of_pad(r, x) {
            Some(k) => on_off(self.notes.key == k, GREEN, GREEN_THIRD),
            None if r == 1 && x != 2 && x != 6 => 0,
            None => BLUE,
        }
    }

    /// Rows 4 and 5: the scale of a pad on the page shown.
    fn scale_of_pad(&self, r: u8, x: u8) -> Option<usize> {
        let idx = usize::from(self.scale_page) * SCALES_PER_PAGE
            + usize::from(r - FIRST_SCALE_ROW) * 8
            + usize::from(x);
        (idx < scales::COUNT).then_some(idx)
    }
}

/// The key of a pad of rows 1 (black keys) and 2 (white keys).
fn key_of_pad(r: u8, x: u8) -> Option<u8> {
    if r == 2 {
        WHITE_KEY.get(usize::from(x)).copied()
    } else if is_black_key_pad(x) {
        Some(WHITE_KEY[usize::from(x)] + 1)
    } else {
        None
    }
}
