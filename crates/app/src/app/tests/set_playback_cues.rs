//! Cue presses in a set land where they landed when recorded, whatever
//! cues the deck holds at playback (cues edited or deleted since, a set
//! played on another machine).

use fades_control::{Action, Trigger};
use fades_engine::journal::SetEvent;
use fades_engine::{Command, CueKind, CueMove, DeckCommand, HOTCUES, HotcuePoint};

use super::Harness;
use super::set_playback::{difference_but_the_limiter_offset, play_with, tick, ticks, tone};
use crate::features::Feature;
use crate::set_file;

fn point(start_s: f64) -> HotcuePoint {
    HotcuePoint {
        start_s,
        kind: CueKind::Cue,
        loop_s: None,
    }
}

fn act(h: &mut Harness, action: Action, trigger: Trigger) {
    let state = h.app.engine_state();
    h.app.execute(action, trigger, &state);
    h.app.flush();
}

/// A set with hotcue jumps (a point and a loop cue), an empty pad taking
/// a point and a jump back to it, CUE and CUP.
fn record(h: &mut Harness) -> (std::path::PathBuf, Vec<f32>) {
    let files = [tone(h, "A", 0.031)];
    let ids = h.app.browser.add_files(&files);
    h.app.toggle_set_recording();
    let mut heard = Vec::new();
    while h.app.set.recording.is_none() {
        tick(h, &mut heard);
    }
    h.app.load_from_library(0, ids[0]);
    while !h.app.engine_state().decks[0].loaded {
        tick(h, &mut heard);
    }
    ticks(h, &mut heard, 4);
    let mut hotcues = [None; HOTCUES];
    hotcues[0] = Some(point(1.25));
    hotcues[1] = Some(HotcuePoint {
        start_s: 0.5,
        kind: CueKind::Loop,
        loop_s: Some(0.2),
    });
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::SetHotcues(hotcues, 1_000)));
    h.app.flush();
    ticks(h, &mut heard, 2);
    h.press(Action::PlayPause { deck: 0 });
    ticks(h, &mut heard, 20);
    h.press(Action::Hotcue { deck: 0, slot: 0 });
    ticks(h, &mut heard, 20);
    // An empty pad takes the point where the deck is.
    h.press(Action::Hotcue { deck: 0, slot: 5 });
    ticks(h, &mut heard, 15);
    h.press(Action::Hotcue { deck: 0, slot: 1 });
    ticks(h, &mut heard, 25);
    h.press(Action::Hotcue { deck: 0, slot: 5 });
    ticks(h, &mut heard, 15);
    act(h, Action::Cue { deck: 0 }, Trigger::Press);
    ticks(h, &mut heard, 6);
    act(h, Action::Cup { deck: 0 }, Trigger::Press);
    ticks(h, &mut heard, 4);
    act(h, Action::Cup { deck: 0 }, Trigger::Release);
    ticks(h, &mut heard, 20);
    h.app.toggle_set_recording();
    h.until("the set is written", |app| !app.set_saving());
    let sets = set_file::sets_in(&h.dir.join("Recordings").join("Sets"));
    assert_eq!(sets.len(), 1);
    assert_eq!(presses(&sets[0]), PRESSES);
    (sets[0].clone(), heard)
}

/// The script's presses, as the set keeps them: where each landed.
const PRESSES: [CueMove; 7] = [
    CueMove::HotcueJump(0),
    CueMove::HotcueSet(5),
    CueMove::HotcueJump(1),
    CueMove::HotcueJump(5),
    CueMove::CueDown,
    CueMove::CupDown,
    CueMove::CupUp,
];

/// The cue presses a set keeps, in order; none by its pad's number.
fn presses(set: &std::path::Path) -> Vec<CueMove> {
    let file = set_file::read(set).expect("the set reads");
    file.moves
        .iter()
        .filter_map(|m| match &m.event {
            SetEvent::Deck(_, DeckCommand::Landed(l)) => Some(l.what),
            SetEvent::Deck(
                _,
                c @ (DeckCommand::Hotcue(_)
                | DeckCommand::CueDown
                | DeckCommand::CupDown
                | DeckCommand::CupUp),
            ) => panic!("a press kept by its number: {c:?}"),
            _ => None,
        })
        .collect()
}

/// The deck's cues in the set as `edit` makes them: the deck at playback
/// holds other cues than the presses found.
fn edit_cues(set: &std::path::Path, edit: impl Fn(Option<HotcuePoint>) -> Option<HotcuePoint>) {
    let mut file = set_file::read(set).expect("the set reads");
    let mut edited = 0;
    for m in &mut file.moves {
        if let SetEvent::Deck(
            _,
            DeckCommand::SetHotcues(hotcues, _) | DeckCommand::RestoreCues { hotcues, .. },
        ) = &mut m.event
        {
            *hotcues = hotcues.map(&edit);
            edited += 1;
        }
    }
    assert!(edited > 0, "the set gives the deck its cues");
    set_file::write(set, &file).expect("the set writes");
}

fn plays_as_recorded(name: &str, edit: impl Fn(Option<HotcuePoint>) -> Option<HotcuePoint>) {
    let mut h = Harness::new(name);
    h.app.settings.features = h.app.settings.features.with(Feature::SetRecorder, true);
    h.ui_frame();
    let (set, heard) = record(&mut h);
    assert!(heard.iter().any(|x| x.abs() > 0.05), "the set sounded");
    edit_cues(&set, edit);
    let played = play_with(&mut h, &set, heard.len(), |_| {});
    assert_eq!(
        difference_but_the_limiter_offset(&heard, &played),
        None,
        "the first frame that differs (frame, recorded, played)"
    );
}

#[test]
fn hotcue_presses_land_at_the_recorded_times_after_the_cues_moved() {
    plays_as_recorded("set-cues-moved", |h| {
        h.map(|h| HotcuePoint {
            start_s: h.start_s + 0.4,
            ..h
        })
    });
}

#[test]
fn hotcue_presses_land_at_the_recorded_times_after_the_cues_were_deleted() {
    plays_as_recorded("set-cues-deleted", |_| None);
}

#[test]
fn an_empty_pad_takes_its_recorded_point_even_if_the_deck_holds_one_there() {
    // Every pad full at playback: the press that set a point must not jump.
    plays_as_recorded("set-cues-filled", |h| h.or(Some(point(2.5))));
}

#[test]
fn the_cue_script_plays_back_bit_for_bit_with_its_cues_as_recorded() {
    plays_as_recorded("set-cues-same", |h| h);
}
