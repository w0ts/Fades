use super::*;
use crate::live::types::{BANK_PLAYING, Chain};
use crate::lpx::frame::{Frame, LedMode, PAD0};

/// PATTERNS and PATTERN, no CHAIN, no protocol 7.
const RC: u8 = OK_READS | OK_CUE;

fn bank(bank: u8, playing: u8, mask: u16) -> types::Patterns {
    types::Patterns {
        bank,
        playing,
        mask,
    }
}

fn led(s: &Patterns, x: usize, y: usize) -> crate::lpx::frame::Led {
    let mut f = Frame::default();
    s.frame(&mut f);
    f.led[PAD0 + y * 8 + x]
}

#[test]
fn the_layout_on_both_pages() {
    let mut s = Patterns::new();
    let at = |s: &Patterns, x, y| s.pattern_of_pad(x, y);
    assert_eq!((at(&s, 0, 7), at(&s, 7, 7)), (0, 7), "top row: A01 .. A08");
    assert_eq!((at(&s, 0, 6), at(&s, 7, 6)), (8, 15));
    assert_eq!((at(&s, 0, 5), at(&s, 3, 4)), (16, 27), "B01, B12");
    assert_eq!((at(&s, 0, 3), at(&s, 7, 0)), (32, 63), "C01, D16");
    assert!(!s.half_step(-1) && s.half() == 0);
    assert!(s.half_step(1) && s.half() == 1);
    assert_eq!((at(&s, 0, 7), at(&s, 7, 6)), (64, 79), "E01, E16");
    assert_eq!((at(&s, 0, 1), at(&s, 7, 0)), (112, 127), "H01, H16");
    assert!(!s.half_step(1) && s.half() == 1);
    assert!(s.half_step(-1) && s.half() == 0);
    assert_eq!(
        (name(0), name(37), name(127)),
        ("A01".into(), "C06".into(), "H16".into())
    );
}

#[test]
fn the_lights_for_every_state() {
    let mut s = Patterns::new();
    let mut f = Frame::default();
    s.frame(&mut f);
    assert!(
        f.led[PAD0..PAD0 + 64].iter().all(|l| l.color == 0),
        "nothing read"
    );
    s.on_patterns(&bank(1, 20, 0x0011)); // B01 and B05 hold trigs, B05 plays
    s.cue(2, 0); // A03 cued by a press
    let b05 = led(&s, 4, 5);
    assert_eq!((b05.color, b05.mode), (COLOR_PLAYING, LedMode::Pulse));
    let b01 = led(&s, 0, 5);
    assert_eq!((b01.color, b01.mode), (COLOR_FILLED, LedMode::Static));
    assert_eq!((COLOR_FILLED, COLOR_PLAYING, COLOR_CUED), (7, 21, 21));
    assert_eq!(led(&s, 1, 5).color, 0, "B02: empty");
    let a03 = led(&s, 2, 7);
    assert_eq!(
        (a03.color, a03.mode, a03.alt),
        (COLOR_CUED, LedMode::Flash, 0)
    );
    assert_eq!(led(&s, 0, 7).color, 0, "bank A not read");
    s.on_next(20, 66, 10000); // E03 cued on the Digitone
    assert_eq!(s.cued(), Some(66));
    assert_eq!(led(&s, 2, 7).color, 0);
    s.half_step(1);
    assert_eq!(led(&s, 2, 7).mode, LedMode::Flash, "E03 here");
    assert_eq!(led(&s, 4, 5).color, 0);
    s.on_patterns(&bank(4, 66, 0x0004)); // E03 plays now
    assert_eq!(s.cued(), None);
    assert_eq!(led(&s, 2, 7).mode, LedMode::Pulse);
    s.on_next(66, 66, 10000);
    assert_eq!(s.cued(), None, "the playing one is not a cue");
    s.on_patterns(&bank(9, 1, 0xFFFF));
    assert_eq!(s.playing(), Some(66), "a bank that does not exist");
    s.forget();
    assert_eq!(led(&s, 2, 7).color, 0);
    assert_eq!((s.half(), s.playing()), (1, None), "the page shown stays");
}

#[test]
fn the_reads_schedule() {
    let mut s = Patterns::new();
    let mut t = 5000;
    assert_eq!(s.due(t, RC), None, "not open");
    s.open();
    for b in 0..BANKS as u8 {
        assert_eq!(s.due(t, RC), Some(Req::Bank(b)));
        if usize::from(b) + 1 < BANKS {
            assert_eq!(s.due(t + OPEN_GAP_MS - 1, RC), None, "one per gap");
        }
        if b != 3 {
            s.on_patterns(&bank(b, 0, 1)); // bank D's answer is lost
        }
        t += OPEN_GAP_MS;
    }
    t -= OPEN_GAP_MS;
    assert_eq!(s.due(t, RC), Some(Req::CueRead), "then PATTERN, once");
    assert_eq!(s.due(t + POLL_MS - 1, RC), None);
    assert_eq!(s.due(t + POLL_MS, RC), Some(Req::Bank(BANK_PLAYING)));
    assert_eq!(s.due(t + POLL_MS, RC), Some(Req::CueRead));
    assert_eq!(s.due(t + POLL_MS, RC), Some(Req::Bank(3)), "the lost one");
    assert_eq!(s.due(t + POLL_MS, RC), None);
    s.on_patterns(&bank(3, 0, 1));
    t += 2 * POLL_MS;
    let reads = OK_READS;
    assert_eq!(s.due(t, reads), Some(Req::Bank(BANK_PLAYING)));
    assert_eq!(s.due(t, reads), None, "no PATTERN read, no retry");
    s.open(); // a Digitone without PATTERNS: only the cue
    let cue = OK_CUE;
    assert_eq!(s.due(t, cue), Some(Req::CueRead));
    assert_eq!(s.due(t + 10 * POLL_MS, cue), None);
}

#[test]
fn the_chain_is_read() {
    let mut s = Patterns::new();
    let ok = RC | OK_CHAIN;
    let mut t = 0;
    s.open();
    for _ in 0..BANKS {
        assert!(matches!(s.due(t, ok), Some(Req::Bank(_))));
        t += OPEN_GAP_MS;
    }
    assert_eq!(s.due(t, ok), Some(Req::ChainRead(0)));
    let mut c = Chain {
        count: 70,
        k: 40,
        ..Chain::default()
    };
    c.member[0] = 0x01;
    s.on_chain(&c);
    assert_eq!(s.due(t, ok), Some(Req::ChainRead(40)), "the rest");
    c.first = 40;
    c.k = 24;
    c.member[0] = 0x02;
    s.on_chain(&c);
    assert_eq!((s.chain, s.chain_count), (0x03, 70));
    assert_eq!(s.due(t, ok), Some(Req::CueRead), "40 + 24 = 64: no more");
    s.on_chain_count(70);
    assert_eq!(s.due(t, ok), None, "the same count");
    s.on_chain_count(0);
    assert_eq!(s.due(t, ok), Some(Req::ChainRead(0)));
    s.on_chain(&Chain::default());
    assert_eq!(s.chain, 0);
}

#[test]
fn the_protocol_7_status_polls_slowly_and_reads_no_pattern() {
    let mut s = Patterns::new();
    let ok = RC | OK_LIVE7;
    s.open();
    let (mut cue_reads, mut polls) = (0, 0);
    for t in (0..9000).step_by(50) {
        while let Some(r) = s.due(t, ok) {
            cue_reads += usize::from(r == Req::CueRead);
            polls += usize::from(r == Req::Bank(BANK_PLAYING));
        }
    }
    assert_eq!((cue_reads, polls), (0, 4), "four polls in 8 s, not sixteen");
}

#[test]
fn a_cue_survives_an_older_nothing_next() {
    let mut s = Patterns::new();
    s.on_next(19, NO_PATTERN, 0);
    s.cue(0, 1000);
    s.on_next(19, NO_PATTERN, 1000 + CUE_HOLD_MS - 1);
    assert_eq!(s.cued(), Some(0), "older than the press");
    s.on_next(19, NO_PATTERN, 1000 + CUE_HOLD_MS);
    assert_eq!(s.cued(), None, "later: the Digitone's word");
    s.cue(3, 2000);
    s.clear_cue();
    assert_eq!(s.cued(), None);
}

#[test]
fn a_chain_built_on_a_held_pad() {
    let mut s = Patterns::new();
    assert_eq!(s.press(56, 0, 0), Press::Cue, "A01 held: the chain's first");
    assert!(s.holds(56) && !s.holds(42));
    assert_eq!(s.press(42, 18, 10), Press::Added);
    assert_eq!(s.release(42, 20), None, "its release: nothing");
    assert_eq!(led(&s, 2, 5).color, COLOR_CHAIN, "lit while it is built");
    assert_eq!(COLOR_CHAIN, 23);
    s.half_step(1);
    assert_eq!(s.press(7, 127, 30), Press::Added);
    assert_eq!(s.release(56, 40), Some(Release::Set));
    assert_eq!(s.chain_list(), [0, 18, 127]);
    s.chain_sent();
    assert_eq!(led(&s, 7, 0).color, COLOR_CHAIN, "shown at once");
    assert_eq!(s.due(50, RC | OK_CHAIN), Some(Req::ChainRead(0)));
    assert_eq!(
        s.press(9, 1, 100),
        Press::Cue,
        "a new first pad: a cue again"
    );
    assert_eq!(s.release(9, 150), None, "let go alone, short: nothing");
}

#[test]
fn clearing_the_chain_and_a_full_one() {
    let mut s = Patterns::new();
    s.on_patterns(&bank(0, 3, 0)); // A04 plays
    s.press(59, 3, 0);
    assert_eq!(s.release(59, CLEAR_HOLD_MS - 1), None, "not long enough");
    s.press(59, 3, 5000);
    assert_eq!(s.release(59, 5000 + CLEAR_HOLD_MS), Some(Release::Clear));
    s.chain_cleared();
    assert_eq!(s.chain_list(), []);
    s.press(61, 5, 9000); // A06 (not playing) held long: nothing
    assert_eq!(s.release(61, 9000 + 2 * CLEAR_HOLD_MS), None);
    s.press(56, 0, 20000);
    for i in 1..CHAIN_MAX {
        assert_eq!(s.press(0, i as u8, 20000), Press::Added);
    }
    assert_eq!(s.press(9, 1, 20000), Press::Full);
    assert_eq!(s.chain_list().len(), CHAIN_MAX);
}
