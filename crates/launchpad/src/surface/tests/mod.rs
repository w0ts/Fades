//! The surface's tests, by topic, and their helpers. Pads are (x, y) with
//! y 0 the bottom row; the scale page's rows count from the top.

mod buttons;
mod chords;
mod cue;
mod digitone;
mod masks;
mod messages;
mod mixer;
mod note_mode;
mod pad_states;
mod record;
mod scale_page;
mod session;
mod settings;
mod steps;
mod transport;

use super::*;
use crate::act::{Act, ActKind};
use crate::live::types::State;
use crate::lpx::frame::{Ev, EvKind, Frame, SIDE0, TOP0};

/// A surface whose Digitone is live, with PLAY and the active-track read.
fn fresh() -> Surface {
    fresh_in(State::Live)
}

fn fresh_in(state: State) -> Surface {
    let mut s = Surface::new();
    s.set_live(state, true, true);
    s
}

fn pad(x: u8, y: u8, value: u8) -> Ev {
    Ev {
        kind: EvKind::Pad,
        row: y,
        col: x,
        idx: 0,
        value,
    }
}

fn top(idx: u8, value: u8) -> Ev {
    Ev {
        kind: EvKind::Top,
        idx,
        value,
        ..Ev::default()
    }
}

fn side(idx: u8, value: u8) -> Ev {
    Ev {
        kind: EvKind::Side,
        idx,
        value,
        ..Ev::default()
    }
}

/// Every act of one event.
fn acts(s: &mut Surface, ev: Ev) -> Vec<Act> {
    let mut out = Vec::new();
    s.on_lpx(ev, &mut out);
    out
}

/// The first act of one event.
fn act(s: &mut Surface, ev: Ev) -> Option<Act> {
    acts(s, ev).first().copied()
}

/// A press and its release.
fn press_release(s: &mut Surface, ev: Ev) -> Vec<Act> {
    let mut out = acts(s, ev);
    out.extend(acts(s, Ev { value: 0, ..ev }));
    out
}

/// A pad pressed and let go on the scale page: it never plays.
fn tap(s: &mut Surface, x: u8, y: u8) {
    let out = press_release(s, pad(x, y, 100));
    assert!(
        out.iter().all(|a| a.kind != ActKind::NoteOn),
        "a page pad played"
    );
}

/// The message the last events left, "" if none.
/// `v` holds nothing (shown when it does).
fn empty<T: std::fmt::Debug>(v: &[T]) {
    assert_eq!(v.len(), 0, "not empty: {v:?}");
}

fn msg(s: &mut Surface) -> String {
    s.take_message().unwrap_or_default()
}

fn colour(s: &Surface, x: u8, y: u8) -> u8 {
    s.frame().led[usize::from(y) * 8 + usize::from(x)].color
}

fn top_colour(s: &Surface, idx: u8) -> u8 {
    s.frame().led[TOP0 + usize::from(idx)].color
}

fn side_colour(s: &Surface, idx: u8) -> u8 {
    s.frame().led[SIDE0 + usize::from(idx)].color
}

fn frame(s: &Surface) -> Frame {
    s.frame()
}

/// Note held, the track pads' switch pressed once, Note let go.
fn switch_track_pads(s: &mut Surface) {
    acts(s, top(TOP_NOTE, 127));
    press_release(s, pad(7, 7, 127));
    acts(s, top(TOP_NOTE, 0));
    msg(s);
}

/// The index of the scale in use.
fn scale_idx(s: &Surface) -> Option<usize> {
    crate::scales::index_of(s.scale)
}
