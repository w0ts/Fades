//! Playing over a set: what the User plays while it plays is kept as a
//! take, and the set then plays with the take merged, sounding as the
//! overdub sounded, bit for bit.

use fades_control::Action;
use fades_engine::takeover::Key;

use super::Harness;
use super::set_playback::{BLOCK, difference_but_the_limiter_offset, gesture, play_with, record};
use crate::features::Feature;
use crate::set_file;

/// The blocks of the playback the User's moves come at.
const TAKE_AT: usize = 20;
const MOVE_AT: usize = 35;
const GIVE_BACK_AT: usize = 60;
const FX_AT: usize = 70;

#[test]
fn an_overdub_replays_as_it_was_played_with_its_take_merged() {
    let mut h = Harness::new("set-overdub-bits");
    h.app.settings.features = h.app.settings.features.with(Feature::SetRecorder, true);
    h.ui_frame();
    let (set, heard) = record(&mut h);
    let length = heard.len();
    // The overdub: channel 0's fader taken, moved, given back; the
    // crossfader taken until the end.
    let mut block = 0;
    let overdub = play_with(&mut h, &set, length, |h| {
        match block {
            TAKE_AT => gesture(h, Action::Volume { channel: 0 }, 0.25),
            MOVE_AT => gesture(h, Action::Volume { channel: 0 }, 0.9),
            GIVE_BACK_AT => h.app.give_back(Key::Fader(0)),
            FX_AT => gesture(h, Action::Crossfader, 0.8),
            _ => {}
        }
        block += 1;
    });
    assert!(
        difference_but_the_limiter_offset(&heard, &overdub).is_some(),
        "the overdub changed the sound"
    );
    h.until("the playback ends", |app| !app.set_playing());
    h.until("the take is written", |app| !app.take_closing());
    let takes = set_file::read(&set).expect("the set reads").takes;
    assert_eq!(takes.len(), 1, "one take");
    assert_eq!(takes[0].keys(), [Key::Fader(0), Key::Crossfader]);
    let fader = takes[0]
        .ranges
        .iter()
        .find(|r| r.key == Key::Fader(0))
        .unwrap();
    assert_eq!(
        (fader.from, fader.to),
        ((TAKE_AT * BLOCK) as u64, (GIVE_BACK_AT * BLOCK) as u64),
        "the take holds the fader from the move to the give back"
    );
    // Played again, the set sounds as the overdub sounded.
    for run in 0..2 {
        let played = play_with(&mut h, &set, length, |_| {});
        assert_eq!(
            difference_but_the_limiter_offset(&overdub, &played),
            None,
            "run {run}: the first frame that differs (frame, overdub, played)"
        );
        h.until("the playback ends", |app| !app.set_playing());
        h.until("nothing more is kept", |app| !app.take_closing());
    }
    assert_eq!(
        set_file::read(&set).unwrap().takes.len(),
        1,
        "playing alone takes nothing"
    );
    // Muted, the take is not heard: the set plays as recorded.
    h.app.mute_take(&set, takes[0].id, true);
    let played = play_with(&mut h, &set, length, |_| {});
    assert_eq!(difference_but_the_limiter_offset(&heard, &played), None);
}
