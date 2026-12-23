//! The two step modes: MELODIC (one track, a keyboard) and DRUM (the 16
//! tracks to pick from). One layout for both:
//!
//! - Rows 8..5 (the top 4): 32 steps of the ACTIVE SECTION (the loop, or
//!   the whole pattern when there is none), 8 to a row; the top left pad
//!   is the section's first step, aligned down to a block of 8. A press
//!   toggles the step's trig: GREEN with a trig, dark grey without, dark
//!   outside the section. While a clock runs the playhead shows on them
//!   (BLUE on an empty step, RED on one that plays); without one the step
//!   that just played is WHITE for 150 ms.
//! - Rows 4..1, the left 4x4: DRUM, the 16 tracks in reading order (track
//!   1 top left), a press selects the track the steps show; MELODIC, a 4x4
//!   keyboard of 16 different notes, a press picks the note a step press
//!   places. Either way the pad also plays while the transport is stopped.
//! - Rows 4..1, the right 4x4: the loop selector, a pad = a block of 8
//!   steps (16 pads = 128 steps). One pad held and a second pressed loops
//!   the blocks between them; the same pad twice within `TAP_MS` loops that
//!   block alone; the whole pattern clears the loop. A unit that lengthens
//!   its pattern takes the pads past it too (a range ending there extends
//!   the pattern). A unit that carries out no loop keeps page pads (the
//!   paged view).
//!
//! The chord gesture (melodic): a step pad held writes nothing; the keys
//! of the notes it holds light PINK and a key toggles its note; let go
//! with no key pressed, it was a plain press. Mute held + a step pad mutes
//! the step; Delete held + a step pad clears it.
//!
//! Pure: the time comes in `Ctx::now_ms` (wrapping).

mod chord;
mod frame;
mod loops;
mod pad_colour;
mod pages;
mod playhead;
mod press;
mod view;

#[cfg(test)]
mod tests;

use crate::act::{PUSH_LIGHT_MS, Recent};
use crate::live::types::{CHORD_NOTES, PAGE_STEPS, Page, Step};
use crate::note::{Notes, Scale};

pub use pad_colour::{
    Mark, PAD_CUED, PAD_CUED_PLAYED, PAD_CUED_SELECTED, PAD_MUTED, PAD_MUTED_PLAYED,
    PAD_MUTED_SELECTED, PAD_PLAIN, PAD_PLAIN_TRIG, PAD_PLAYED, PAD_SELECTED, PadState,
    track_pad_colour,
};
pub use view::loop_valid;

/// The steps the 4 top rows show.
pub const VIEW_STEPS: usize = 32;
/// Read pages kept: a window of 32 steps from a multiple of 8 spans up to
/// 3 pages of 16.
pub const SLOTS: usize = 3;
/// What `wanted` names at most.
pub const WANT_MAX: usize = SLOTS;
/// Pages of 16 steps: the longest pattern shown, 128 steps.
pub const PAGES: u8 = 8;
/// Steps of a loop pad.
pub const BLOCK: usize = 8;
/// The loop pads: 16 x 8 = 128 steps.
pub const BLOCKS: usize = 16;
/// The step that just played is lit this long (as a pushed note).
pub const HEAD_MS: u32 = PUSH_LIGHT_MS;
/// After a track change the old track's steps stay drawn this long, until
/// the new track's pages come (no dark flash).
pub const STALE_MS: u32 = 600;
/// A page read does not overwrite what a press just changed for this long.
pub const EDIT_HOLD_MS: u32 = 300;
/// The keys of the left quadrant.
pub const KEYS: usize = 16;
/// The Digitone's clock counts as running this long after its last tick.
pub const RT_ALIVE_MS: u32 = 500;
/// MIDI clock: 24 a beat, a step is a sixteenth.
pub const TICKS_PER_STEP: u32 = 6;
/// A step pad let go within this with no key pressed is the plain press;
/// held longer it only showed the notes and changes nothing.
pub const HOLD_TAP_MS: u32 = 400;
/// The same loop pad pressed twice within this (press to press): that
/// block alone is the loop.
pub const TAP_MS: u32 = 400;
/// A loop just asked for is not overwritten by a read of the old one for
/// this long (the unit's write is queued).
pub const LOOP_HOLD_MS: u32 = 600;
/// A refused loop range: its two pads flash RED this long.
pub const REFUSE_MS: u32 = 400;
/// A key's write is read back (STEP NOTES) this long after it: the
/// Digitone applies a write at its next UI pass.
pub const NOTES_AFTER_MS: u32 = 80;
/// The notes a step's chord takes.
pub const CHORD_MAX: u8 = 8;
const _: () = assert!(CHORD_MAX as usize <= CHORD_NOTES);

/// GREEN: a step with a trig.
pub const COLOR_ON: u8 = 21;
/// dark grey: a step without.
pub const COLOR_OFF: u8 = 1;
/// WHITE: the step that just played, the picked key, the step held.
pub const COLOR_HEAD: u8 = 3;
/// RED: a melodic key that is down or plays, a refused loop range. (The
/// drum quadrant's 16 tracks: `track_pad_colour`.)
pub const COLOR_TRACK_PLAYING: u8 = 5;
/// red at a third: a muted track pad, a muted step; the current track muted
/// red at half.
pub const COLOR_MUTED: u8 = 7;
pub const COLOR_MUTED_CURRENT: u8 = 6;
/// BLUE: the playhead on a step without a trig; RED on one that plays.
pub const COLOR_PLAYHEAD: u8 = 45;
pub const COLOR_PLAYHEAD_NOTE: u8 = 5;
/// WHITE: a loop pad of the active section.
pub const COLOR_SECTION: u8 = 3;
/// Paged view only: a page pad in the view GREEN, out of it green at a third,
/// the block with the playhead PURPLE.
pub const COLOR_PAGE_ON: u8 = 21;
pub const COLOR_PAGE_LOOP: u8 = 23;
pub const COLOR_PAGE_PLAY: u8 = 48;
/// PINK: a key whose note the held step holds.
pub const COLOR_CHORD: u8 = 53;

/// The track's own velocity and length (STEP).
const VEL_OWN: u8 = 255;
const LEN_OWN: u8 = 255;
/// The quadrants are 4 x 4.
const QUAD: usize = 4;
/// Pad rows 4..7 are the steps.
const STEP_ROWS_FROM: usize = 4;
/// The right quadrant starts at this column.
const LOOP_PAD_X: usize = 4;

/// Which step mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Melodic,
    Drum,
}

/// A message the app shows once (and clears with `take_say`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Say {
    #[default]
    None,
    /// A key pressed on a held step whose chord is full.
    ChordFull,
    /// A unit that cannot add or remove a note, on a step with a chord.
    NoChordEdit,
}

/// What the unit does with the loop pads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Loops {
    /// It carries out no loop: the pads are page pads (the paged view).
    #[default]
    ViewOnly,
    /// It loops, within the pattern's length.
    Fixed,
    /// It loops and lengthens the pattern up to `max` steps (128 at most).
    Extend { max: u8 },
}

/// What the unit can do (set once it is known).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Unit {
    pub loops: Loops,
    /// A loop plays right only when its length divides the pattern's (the
    /// Digitone's): else a range is refused (`loop_valid`).
    pub whole: bool,
    /// The unit adds and removes a note of a step's chord (STEP ops 3 and
    /// 4): else a held step's key sets or clears its one note.
    pub chord_add: bool,
    /// The unit mutes a step (STEP MUTE): else Mute held + a step pad does
    /// nothing.
    pub step_mute: bool,
}

/// A scene button held that changes what a step pad does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Button {
    #[default]
    None,
    /// A step pad mutes or unmutes that step.
    Mute,
    /// A step pad clears that step, whatever it held, and never sets one.
    Delete,
}

/// What the pad logic needs from the rest of the app.
#[derive(Debug, Clone, Copy)]
pub struct Ctx<'a> {
    /// The layout, octave and the CURRENT TRACK: a drum track pad changes
    /// `notes.track` (and makes a `Select` act); the caller keeps it.
    pub notes: Notes,
    pub scale: &'a Scale,
    /// Live control with PLAY: a quadrant pad may play.
    pub can_play: bool,
    /// The clock runs: the quadrant pads only select.
    pub transport_playing: bool,
    pub now_ms: u32,
    /// What the Digitone played lately: the quadrant flashes it.
    pub recent: &'a [Recent],
    pub unit: Unit,
    pub held: Button,
    /// Bit t: track t is muted (its pad red: `track_pad_colour`).
    pub mute: u32,
    /// Bit t: track t is cued, as the Digitone reports its cue (its pad
    /// purple: `track_pad_colour`, held or not); 0 without its cue.
    pub cue: u32,
}

impl<'a> Ctx<'a> {
    /// Nothing held, nothing played, stopped, no PLAY, a unit that only
    /// shows.
    pub fn new(notes: Notes, scale: &'a Scale, now_ms: u32) -> Self {
        Self {
            notes,
            scale,
            can_play: false,
            transport_playing: false,
            now_ms,
            recent: &[],
            unit: Unit::default(),
            held: Button::None,
            mute: 0,
            cue: 0,
        }
    }
}

/// A step pad held (the chord gesture).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hold {
    /// Its pad, 0..31.
    k: usize,
    /// Its step (absolute).
    step: u8,
    ms: u32,
    /// The keys that edited the step in this hold.
    keys: u8,
    /// The held step's notes are to be read (STEP NOTES) from this time.
    notes_at: Option<u32>,
}

/// A pattern extension just asked for: the new length in steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ext {
    len: u8,
    ms: u32,
}

/// A refused loop range: its two pads flash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Refuse {
    ms: u32,
    a: usize,
    b: usize,
}

/// The step that played last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Head {
    track: u8,
    step: u8,
    ms: u32,
}

/// The clock the playhead goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clock {
    /// The host's beat (`set_clock`).
    Session,
    /// The Digitone's own MIDI clock (`on_rt`).
    Unit,
}

/// The Digitone's own MIDI real-time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Rt {
    /// Start (or Continue) and no Stop since.
    run: bool,
    /// Clock ticks since its Start.
    ticks: u32,
    last_ms: u32,
    clocks: u32,
    starts: u32,
    stops: u32,
}

/// The step modes' state.
#[derive(Debug, Clone)]
pub struct Steps {
    pub kind: Kind,
    /// The section's window the pads show, in `VIEW_STEPS` from the
    /// section's first block (a block pad moves it).
    win: usize,
    /// Paged view only: the top rows show pages `first_page` and the next.
    first_page: u8,
    /// The unit carries out no loop: page pads.
    paged: bool,
    /// Melodic: the note a step press places.
    note: Option<u8>,
    /// The pattern's length in steps as the last page said (0: not said:
    /// `pages_known` x 16).
    length: u8,
    /// The pattern's pages, 0 until a read says.
    pages_known: u8,
    /// The loop in steps (`loop_len` 0: none).
    loop_start: u8,
    loop_len: u8,
    ext: Option<Ext>,
    /// The read pages, in slot `page % SLOTS`.
    pg: [Option<Page>; SLOTS],
    /// The loop pads held (bit i = block i).
    loop_down: u16,
    /// The pad held first (valid while `loop_down` != 0).
    loop_anchor: usize,
    /// The loop pad last pressed alone and when (the double press).
    tap: Option<(usize, u32)>,
    /// A gesture set the loop at this time.
    loop_ms: Option<u32>,
    refuse: Option<Refuse>,
    /// The last page accepted.
    pages_ms: u32,
    /// A pushed note played on a step the page shows empty: read again.
    stale: bool,
    hold: Option<Hold>,
    say: Say,
    /// A press changed a page at this time.
    edit_ms: Option<u32>,
    /// Melodic keys held: the note they play and its track.
    key_note: [Option<u8>; KEYS],
    key_track: [u8; KEYS],
    /// Drum: a bit for each track pad that plays.
    track_held: u16,
    head: Option<Head>,
    /// The host's clock in sixteenths while it runs.
    clock: Option<u32>,
    /// The Digitone's step = (the clock + offset) mod the loop, learnt
    /// from a pushed note for `offset_src`.
    offset: u8,
    offset_src: Option<Clock>,
    rt: Rt,
}

impl Steps {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            win: 0,
            first_page: 0,
            paged: true,
            note: None,
            length: 0,
            pages_known: 0,
            loop_start: 0,
            loop_len: 0,
            ext: None,
            pg: [None; SLOTS],
            loop_down: 0,
            loop_anchor: 0,
            tap: None,
            loop_ms: None,
            refuse: None,
            pages_ms: 0,
            stale: false,
            hold: None,
            say: Say::None,
            edit_ms: None,
            key_note: [None; KEYS],
            key_track: [0; KEYS],
            track_held: 0,
            head: None,
            clock: None,
            offset: 0,
            offset_src: None,
            rt: Rt::default(),
        }
    }

    /// The unit carries out no loop: the loop pads are page pads. A press
    /// sets it from its `Ctx`; the app tells it at once when it learns.
    pub fn set_paged(&mut self, paged: bool) {
        self.paged = paged;
    }

    /// Melodic: the note a step press places (`None`: no key picked).
    pub fn note(&self) -> Option<u8> {
        self.note
    }

    /// The message to show once, if any.
    pub fn take_say(&mut self) -> Say {
        std::mem::take(&mut self.say)
    }

    /// A key or a track pad is down.
    pub fn holds_any(&self) -> bool {
        self.track_held != 0 || self.key_note.iter().any(Option::is_some)
    }

    /// Ms until the step that just played goes dark (0: none lit).
    pub fn head_fade_ms(&self, now_ms: u32) -> u32 {
        self.head
            .map(|h| now_ms.wrapping_sub(h.ms))
            .filter(|&age| age < HEAD_MS)
            .map_or(0, |age| HEAD_MS - age)
    }

    /// The loop in steps (start, length; length 0: none).
    pub fn loop_steps(&self) -> (u8, u8) {
        (self.loop_start, self.loop_len)
    }

    /// When the last page was accepted (a host paces its reads by it).
    pub fn pages_ms(&self) -> u32 {
        self.pages_ms
    }

    /// The Digitone's real-time bytes counted: clock ticks, Starts, Stops.
    pub fn rt_counts(&self) -> (u32, u32, u32) {
        (self.rt.clocks, self.rt.starts, self.rt.stops)
    }

    /// The page `page` of `track`, when it is the one read.
    fn page_of(&self, page: usize, track: u8) -> Option<&Page> {
        self.pg[page % SLOTS]
            .as_ref()
            .filter(|p| usize::from(p.page) == page && p.track == track)
    }

    /// ... and inside the pattern as last read.
    fn known_page(&self, page: usize, track: u8) -> Option<&Page> {
        self.page_of(page, track)
            .filter(|_| page < usize::from(self.pages_known))
    }

    /// The step `step` (absolute) of `track`, when its page is read.
    fn known_step_mut(&mut self, step: usize, track: u8) -> Option<&mut Step> {
        let page = step / PAGE_STEPS;
        self.known_page(page, track)?;
        self.pg[page % SLOTS]
            .as_mut()
            .map(|p| &mut p.step[step % PAGE_STEPS])
    }

    /// Forgets every page read (the view moved).
    fn drop_pages(&mut self) {
        self.pg = [None; SLOTS];
    }

    /// The pattern's length in steps (0: not known); an extension just
    /// asked for counts until a read agrees.
    fn pattern_len(&self) -> usize {
        let len = if self.length == 0 {
            usize::from(self.pages_known) * PAGE_STEPS
        } else {
            usize::from(self.length)
        };
        match self.ext {
            Some(e) if len > 0 && usize::from(e.len) > len => usize::from(e.len),
            _ => len,
        }
    }
}

/// A step count or index as the byte the wire and the state carry (every
/// one fits: at most 128 steps).
fn byte(v: usize) -> u8 {
    u8::try_from(v).unwrap_or(u8::MAX)
}

/// `now` is `at` or later (wrapping).
fn reached(now: u32, at: u32) -> bool {
    now.wrapping_sub(at) < 1 << 31
}
