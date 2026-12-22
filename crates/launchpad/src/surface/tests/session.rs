//! The Session page: the patterns, their cue and the chain.

use super::*;
use crate::live::types::{
    BANK_PLAYING, CHAIN_CLEAR, CHAIN_MAX, CHAIN_SET, Live7, NO_PATTERN, PATTERN_CUE,
    Patterns as Bank,
};
use crate::lpx::frame::{Led, LedMode, PAD0};
use crate::patterns::{
    CLEAR_HOLD_MS, COLOR_CHAIN, COLOR_FILLED, CUE_HOLD_MS, OPEN_GAP_MS, POLL_MS, Req,
};

/// Live at 1 s.
fn live() -> Surface {
    let mut s = fresh();
    s.tick(1000);
    s
}

/// Session pressed and let go after `ms`.
fn session_press(s: &mut Surface, ms: u32) {
    acts(s, top(TOP_SESSION, 127));
    s.tick(s.now_ms + ms);
    acts(s, top(TOP_SESSION, 0));
}

fn led(s: &Surface, x: usize, y: usize) -> Led {
    frame(s).led[PAD0 + y * 8 + x]
}

fn bank(bank: u8, playing: u8, mask: u16) -> Bank {
    Bank {
        bank,
        playing,
        mask,
    }
}

fn drain(s: &mut Surface) -> Vec<Req> {
    std::iter::from_fn(|| s.session_due()).collect()
}

#[test]
fn a_short_press_is_the_page_a_hold_the_chart() {
    let mut s = live();
    msg(&mut s);
    acts(&mut s, top(TOP_SESSION, 127));
    assert_eq!(s.mode, Mode::Note);
    s.tick(s.now_ms + SESSION_HOLD_MS - 1);
    empty(&acts(&mut s, top(TOP_SESSION, 0)));
    assert_eq!(s.mode, Mode::Session);
    assert_eq!(msg(&mut s), "SESSION BANKS A-D");
    assert_eq!(top_colour(&s, TOP_SESSION), COLOR_PALETTE_ON);
    session_press(&mut s, 100);
    assert_eq!(s.mode, Mode::Note);
    assert_eq!(msg(&mut s), "SESSION OFF");
    assert_eq!(top_colour(&s, TOP_SESSION), COLOR_PALETTE_OFF);
    acts(&mut s, top(TOP_SESSION, 127));
    s.tick(s.now_ms + SESSION_HOLD_MS);
    assert_eq!((s.mode, s.palette_page), (Mode::Palette, 0));
    assert_eq!(msg(&mut s), "COLOURS 0-63");
    empty(&acts(&mut s, top(TOP_SESSION, 0)));
    assert_eq!((s.mode, msg(&mut s)), (Mode::Palette, String::new()));
    empty(&acts(&mut s, pad(3, 6, 100)));
    assert_eq!(msg(&mut s), "COLOUR 11");
    acts(&mut s, top(TOP_SESSION, 127));
    assert_eq!(s.palette_page, 1);
    assert_eq!(msg(&mut s), "COLOURS 64-127");
    acts(&mut s, top(TOP_SESSION, 0));
    acts(&mut s, top(TOP_SESSION, 127));
    assert_eq!(s.mode, Mode::Note);
    assert_eq!(msg(&mut s), "COLOURS OFF");
    acts(&mut s, top(TOP_SESSION, 0));
    assert_eq!(s.mode, Mode::Note);
    acts(&mut s, top(TOP_CUSTOM, 127));
    session_press(&mut s, 50);
    assert_eq!(s.mode, Mode::Session);
    acts(&mut s, top(TOP_SESSION, 127));
    s.tick(s.now_ms + SESSION_HOLD_MS + 5);
    acts(&mut s, top(TOP_SESSION, 0));
    assert_eq!(s.mode, Mode::Palette);
    acts(&mut s, top(TOP_SESSION, 127));
    acts(&mut s, top(TOP_SESSION, 127));
    assert_eq!(s.mode, Mode::Session);
    assert_eq!(s.session_due(), Some(Req::Bank(0)));
    session_press(&mut s, 50);
    assert_eq!(s.mode, Mode::Step);
}

#[test]
fn the_reads_run_only_while_the_page_is_shown_and_live() {
    let mut s = live();
    assert_eq!(s.session_due(), None);
    session_press(&mut s, 50);
    assert_eq!(s.session_due(), Some(Req::Bank(0)));
    s.on_patterns(&bank(0, 3, 0x000F));
    assert_eq!(led(&s, 3, 7).mode, LedMode::Pulse);
    assert_eq!(led(&s, 0, 7).color, COLOR_FILLED);
    s.tick(s.now_ms + OPEN_GAP_MS);
    s.set_live(State::Asking, true, true);
    assert_eq!(s.session_due(), None);
    assert_eq!(led(&s, 3, 7).color, 0);
    s.set_live(State::Live, true, true);
    assert_eq!(s.session_due(), Some(Req::Bank(0)));
    session_press(&mut s, 50);
    s.tick(s.now_ms + 10 * POLL_MS);
    assert_eq!(s.session_due(), None);
}

#[test]
fn a_press_cues_the_pattern() {
    let mut s = live();
    session_press(&mut s, 50);
    msg(&mut s);
    let a = act(&mut s, pad(1, 4, 100)).unwrap();
    assert_eq!((a.kind, a.note, a.vel), (ActKind::Pattern, 25, PATTERN_CUE));
    assert_eq!(msg(&mut s), "CUE B10");
    assert_eq!(led(&s, 1, 4).mode, LedMode::Flash);
    empty(&acts(&mut s, pad(1, 4, 0)));
    acts(&mut s, top(TOP_DOWN, 127));
    assert_eq!(act(&mut s, pad(7, 0, 100)).unwrap().note, 127);
    assert_eq!(msg(&mut s), "CUE H16");

    let mut b = live();
    session_press(&mut b, 50);
    b.set_live(State::RemoteOff, true, true);
    msg(&mut b);
    empty(&acts(&mut b, pad(0, 7, 100)));
    assert_eq!(msg(&mut b), "REMOTE CONTROL OFF");
}

#[test]
fn a_digitone_without_pattern_says_so_and_sends_nothing() {
    let mut s = live();
    session_press(&mut s, 50);
    acts(&mut s, pad(0, 7, 100));
    acts(&mut s, pad(0, 7, 0));
    msg(&mut s);
    s.set_patterns(true, false);
    assert_eq!(msg(&mut s), "PATTERN: DN2 TOO OLD");
    assert_eq!(s.sess.cued(), None);
    assert_eq!(led(&s, 0, 7).color, 0);
    s.set_patterns(true, false);
    assert_eq!(msg(&mut s), "");
    empty(&acts(&mut s, pad(2, 7, 100)));
    assert_eq!(msg(&mut s), "PATTERN: DN2 TOO OLD");
    acts(&mut s, pad(2, 7, 0));
    assert!(drain(&mut s).iter().all(|r| matches!(r, Req::Bank(_))));
    s.set_patterns(true, true);
    assert_eq!(act(&mut s, pad(2, 7, 100)).unwrap().kind, ActKind::Pattern);
}

#[test]
fn the_arrows_and_the_scene_buttons_on_the_page() {
    let mut s = live();
    session_press(&mut s, 50);
    msg(&mut s);
    assert_eq!(top_colour(&s, TOP_UP), COLOR_ARROW_OFF);
    assert_eq!(top_colour(&s, TOP_DOWN), COLOR_ARROW_ON);
    empty(&acts(&mut s, top(TOP_UP, 127)));
    assert_eq!((msg(&mut s), s.notes.octave), (String::new(), 3));
    empty(&acts(&mut s, top(TOP_DOWN, 127)));
    assert_eq!((s.sess.half(), msg(&mut s)), (1, "BANKS E-H".to_owned()));
    assert_eq!(top_colour(&s, TOP_UP), COLOR_ARROW_ON);
    assert_eq!(top_colour(&s, TOP_DOWN), COLOR_ARROW_OFF);
    empty(&acts(&mut s, top(TOP_UP, 127)));
    assert_eq!((s.sess.half(), msg(&mut s)), (0, "BANKS A-D".to_owned()));
    assert_eq!(side_colour(&s, SIDE_START_STOP), GREEN_THIRD);
    for i in [0, 1, 2, SIDE_DELETE, 6, SIDE_RECORD] {
        assert_eq!(side_colour(&s, i), 0);
    }
    assert_eq!(
        act(&mut s, side(SIDE_START_STOP, 127)).unwrap().kind,
        ActKind::Transport
    );
    empty(&acts(&mut s, side(SIDE_DELETE, 127)));
    assert!(s.erase.is_none());
    empty(&acts(&mut s, side(SIDE_DELETE, 0)));
    empty(&acts(&mut s, side(SIDE_RECORD, 127)));
    empty(&acts(&mut s, side(0, 127)));
    assert_eq!(s.mode, Mode::Session);
}

#[test]
fn a_note_down_when_the_page_opens_still_ends() {
    let mut s = live();
    assert_eq!(act(&mut s, pad(0, 0, 100)).unwrap().kind, ActKind::NoteOn);
    session_press(&mut s, 50);
    assert_eq!(act(&mut s, pad(0, 0, 0)).unwrap().kind, ActKind::NoteOff);
}

#[test]
fn a_chain_built_on_a_held_pad() {
    let mut s = live();
    session_press(&mut s, 50);
    let t0 = s.now_ms;
    for t in (t0..t0 + 1000).step_by(50) {
        s.tick(t);
        drain(&mut s);
    }
    msg(&mut s);
    let a = act(&mut s, pad(0, 7, 100)).unwrap();
    assert_eq!((a.kind, a.note), (ActKind::Pattern, 0));
    empty(&acts(&mut s, pad(2, 5, 100)));
    assert_eq!(msg(&mut s), "CHAIN 2: B03");
    empty(&acts(&mut s, pad(2, 5, 0)));
    assert_eq!((led(&s, 2, 5).color, COLOR_CHAIN), (COLOR_CHAIN, 23));
    acts(&mut s, top(TOP_DOWN, 127));
    empty(&acts(&mut s, pad(7, 0, 100)));
    assert_eq!(msg(&mut s), "CHAIN 3: H16");
    let a = act(&mut s, pad(0, 7, 0)).unwrap();
    assert_eq!((a.kind, a.vel), (ActKind::Chain, CHAIN_SET));
    assert_eq!(msg(&mut s), "CHAIN OF 3");
    assert_eq!(s.chain_list(), [0, 18, 127]);
    assert_eq!(led(&s, 7, 0).color, COLOR_CHAIN);
    s.tick(s.now_ms + 1000);
    assert!(drain(&mut s).contains(&Req::ChainRead(0)));
    assert_eq!(act(&mut s, pad(1, 1, 100)).unwrap().kind, ActKind::Pattern);
    empty(&acts(&mut s, pad(1, 1, 0)));
}

#[test]
fn clearing_the_chain_and_its_refusals() {
    let mut s = live();
    session_press(&mut s, 50);
    s.on_patterns(&bank(0, 3, 0));
    acts(&mut s, pad(3, 7, 100));
    s.tick(s.now_ms + CLEAR_HOLD_MS - 1);
    empty(&acts(&mut s, pad(3, 7, 0)));
    msg(&mut s);
    acts(&mut s, pad(3, 7, 100));
    s.tick(s.now_ms + CLEAR_HOLD_MS);
    let a = act(&mut s, pad(3, 7, 0)).unwrap();
    assert_eq!((a.kind, a.vel), (ActKind::Chain, CHAIN_CLEAR));
    assert_eq!(msg(&mut s), "CHAIN CLEARED");
    acts(&mut s, pad(5, 7, 100));
    s.tick(s.now_ms + 2 * CLEAR_HOLD_MS);
    empty(&acts(&mut s, pad(5, 7, 0)));
    acts(&mut s, pad(0, 7, 100));
    for i in 1..CHAIN_MAX {
        acts(&mut s, pad(byte(i % 8), byte(i % 7), 100));
    }
    msg(&mut s);
    empty(&acts(&mut s, pad(1, 1, 100)));
    assert_eq!(msg(&mut s), "CHAIN FULL (64)");
    s.set_stage8(true, false);
    assert_eq!(msg(&mut s), "");
    empty(&acts(&mut s, pad(0, 7, 0)));
    assert_eq!(msg(&mut s), "CHAIN: DN2 TOO OLD");
}

#[test]
fn the_page_with_the_status_reads_less() {
    let mut s = live();
    let mut st = Live7 {
        playing: 18,
        next: 19,
        ..Live7::default()
    };
    session_press(&mut s, 50);
    s.on_live7(&st);
    assert_eq!(led(&s, 2, 5).mode, LedMode::Pulse);
    assert_eq!(led(&s, 3, 5).mode, LedMode::Flash);
    let t0 = s.now_ms;
    let mut cue_reads = 0;
    let mut polls = 0;
    for t in (t0..t0 + 9000).step_by(50) {
        s.tick(t);
        for r in drain(&mut s) {
            cue_reads += usize::from(r == Req::CueRead);
            polls += usize::from(r == Req::Bank(BANK_PLAYING));
        }
    }
    assert_eq!((cue_reads, polls), (0, 4));
    st.next = NO_PATTERN;
    st.playing = 19;
    s.on_live7(&st);
    assert_eq!(led(&s, 3, 5).mode, LedMode::Pulse);
    assert_eq!(led(&s, 2, 5).mode, LedMode::Static);
    acts(&mut s, pad(0, 7, 100));
    acts(&mut s, pad(0, 7, 0));
    s.on_live7(&st);
    assert_eq!(led(&s, 0, 7).mode, LedMode::Flash);
    s.tick(s.now_ms + CUE_HOLD_MS);
    s.on_live7(&st);
    assert_eq!(led(&s, 0, 7).color, 0);
}
