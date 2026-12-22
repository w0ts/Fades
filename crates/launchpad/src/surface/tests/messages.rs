//! The messages: short, upper case, the newest wins.

use super::*;
use crate::live::types::MSG_MAX;
use crate::scales;
use crate::surface::messages::screen_text;

#[test]
fn messages_are_short_upper_case_and_the_newest_wins() {
    let mut s = fresh();
    assert_eq!(s.take_message(), None);
    acts(&mut s, top(TOP_NOTE, 127));
    let i = scales::MINOR_PENTATONIC;
    tap(&mut s, byte(i % 8), 3 - byte(i / 8));
    let m = s.take_message().unwrap();
    assert!(m.len() <= MSG_MAX && m.starts_with("SCALE "));
    assert!(
        m.chars()
            .all(|c| (' '..='~').contains(&c) && !c.is_ascii_lowercase())
    );
    assert_eq!(s.take_message(), None);
    tap(&mut s, 0, 7);
    tap(&mut s, 7, 7);
    assert_eq!(s.take_message().as_deref(), Some("TRACK PADS TRIGGER"));
}

#[test]
fn a_screen_text_is_cut_and_shows_what_it_cannot_as_a_question_mark() {
    assert_eq!(screen_text("abc é\t"), "ABC ??");
    assert_eq!(screen_text(&"x".repeat(30)).len(), MSG_MAX);
}
