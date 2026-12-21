//! The automatic transition wired: Auto DJ starts it on the planned bar, a
//! load by hand stops it, the section maps (the user's edits included)
//! place it, a track without a map falls back to the fade, and older
//! settings still read.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fades_analysis::section_map::PartKind;
use fades_control::{Action, Trigger};
use fades_engine::{Command, DeckCommand, SyncCommand};
use fades_library::automatic_cues::{AutomaticCue, AutomaticCues};

use super::{Harness, RATE, write_wav};
use crate::automation::span::MixMark;
use crate::automation::{Mode, Style};
use crate::browser::auto_button::AutoRequest;
use crate::collections::CollectionAction;
use crate::cue_list::CueEdit;

/// 40 s of steady sound: 20 bars at 120 BPM.
const LENGTH_S: u32 = 40;

/// Tracks of steady sound at 120 BPM from 0 s, analysed, with a found
/// section map: the kind starting at each of the given seconds.
fn tracks(h: &mut Harness, names: &[(&str, &[(f64, PartKind)])]) -> Vec<i64> {
    let samples = vec![6000i16; 2 * (RATE * LENGTH_S) as usize];
    let files: Vec<_> = names
        .iter()
        .map(|(n, _)| write_wav(&h.dir, n, &samples))
        .collect();
    let ids = h.app.browser.add_files(&files);
    let lib = h.app.browser.library().unwrap();
    for (&id, (_, cues)) in ids.iter().zip(names) {
        lib.save_analysis(
            id,
            &fades_library::AnalysisUpdate {
                bpm: Some(120.0),
                grid_anchor_s: Some(0.0),
                musical_key: Some(1),
                key_text: Some("8A".into()),
                lufs: Some(-8.0),
                ..fades_library::AnalysisUpdate::default()
            },
        )
        .unwrap();
        if cues.is_empty() {
            continue;
        }
        let found = AutomaticCues {
            grid: Some((120.0, 0.0)),
            map: None,
            cues: cues
                .iter()
                .map(|&(start_s, kind)| AutomaticCue {
                    start_s,
                    kind: crate::track_sections::SECTION.into(),
                    name: Some(kind.key().into()),
                    strength: 0.0,
                })
                .collect(),
        };
        lib.save_automatic_cues(id, &found).unwrap();
    }
    ids
}

/// Deck A plays `id` from `from_s`, the master.
fn play_on_a(h: &mut Harness, id: i64, from_s: f64) {
    h.app.settings.fill_hotcues = false;
    h.frame();
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(id) && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has it", |s| s.decks[0].loaded);
    h.app.outbox.extend([
        Command::Deck(0, DeckCommand::Seek { seconds: from_s }),
        Command::Sync(SyncCommand::SetMaster(Some(0))),
        Command::Deck(0, DeckCommand::Play),
    ]);
    h.app.flush();
    h.until_engine("deck A plays", |s| s.decks[0].playing);
}

/// Deck A's bar now (120 BPM from 0 s: 2 s a bar).
fn bar_of_a(h: &mut Harness) -> f64 {
    h.app.engine_state().decks[0].position_s / 2.0
}

/// An intro, then a drop at bar 4 (8 s).
const DROP_AT_4: &[(f64, PartKind)] = &[(0.0, PartKind::Intro), (8.0, PartKind::Drop)];

/// A's outro starts at bar 12 (24 s) after a drop at bar 4; B and C drop
/// at bar 4.
fn auto_dj_waiting(name: &str) -> (Harness, Vec<i64>) {
    auto_dj_out_of(
        name,
        &[
            (0.0, PartKind::Intro),
            (8.0, PartKind::Drop),
            (24.0, PartKind::Outro),
        ],
        10.0,
    )
}

/// Auto DJ waiting to mix B or C (both [`DROP_AT_4`]) out of A, with the
/// map `a`, playing from `from_s`.
fn auto_dj_out_of(name: &str, a: &[(f64, PartKind)], from_s: f64) -> (Harness, Vec<i64>) {
    let (mut h, ids) = a_playing(name, a, from_s);
    start_auto_dj(&mut h);
    (h, ids)
}

/// A playing from `from_s` with the map `a` shown on its deck; B and C
/// ([`DROP_AT_4`]) in the library.
fn a_playing(name: &str, a: &[(f64, PartKind)], from_s: f64) -> (Harness, Vec<i64>) {
    let mut h = Harness::new(name);
    let ids = tracks(&mut h, &[("A", a), ("B", DROP_AT_4), ("C", DROP_AT_4)]);
    play_on_a(&mut h, ids[0], from_s);
    let parts = a.len();
    h.until("deck A shows its map", move |app| {
        app.decks[0].section_starts().len() == parts
    });
    (h, ids)
}

/// Auto DJ on, until it has planned the transition and B's map is read.
fn start_auto_dj(h: &mut Harness) {
    h.app.automation_request(AutoRequest::Choose(Mode::AutoDj));
    h.until("Auto DJ plans the transition", |app| {
        app.automix_plan().is_some() && app.decks[1].section_starts().len() == DROP_AT_4.len()
    });
    h.frame();
}

/// The user moves the found section shown at `index` on deck A to `to_s`,
/// through its menu.
fn move_found(h: &mut Harness, index: usize, to_s: f64) {
    h.app.edit_found_section(0, index);
    let id = h.app.decks[0].section_starts()[index]
        .cue
        .expect("a cue for its menu");
    h.app.edit_cue(0, id, &CueEdit::MoveTo(to_s));
    h.frame();
}

#[test]
fn the_section_map_with_the_users_moved_down_decides_where_the_drop_lands() {
    // A's found down at bar 16 (32 s); the user moves it to bar 12.
    let (mut h, _) = a_playing(
        "automix-moved-down",
        &[
            (0.0, PartKind::Intro),
            (8.0, PartKind::Drop),
            (32.0, PartKind::Down),
        ],
        2.0,
    );
    move_found(&mut h, 2, 24.0);
    start_auto_dj(&mut h);
    let plan = h.app.automix_plan().unwrap();
    // B's 4 bars of intro, 8 of room after A's drop: the drop swap.
    assert_eq!((plan.style, plan.bars), (Style::DropSwap, 4), "{plan:?}");
    assert!((plan.swap - 12.0).abs() < 1e-9, "{plan:?}");
    assert!((plan.start - 8.0).abs() < 1e-9, "{plan:?}");
    assert_eq!(plan.why, "lands where its bass goes out");
}

#[test]
fn moving_the_outgoing_tracks_outro_while_waiting_plans_again() {
    let (mut h, _) = auto_dj_out_of(
        "automix-edit-outro",
        &[
            (0.0, PartKind::Intro),
            (8.0, PartKind::Drop),
            (32.0, PartKind::Outro),
        ],
        2.0,
    );
    let was = h.app.automix_plan().unwrap();
    assert!(
        (was.swap - 16.0).abs() < 1e-9,
        "on the found outro: {was:?}"
    );
    assert_eq!(was.why, "lands on its outro");
    move_found(&mut h, 2, 24.0);
    h.until("planned again on the moved outro", |app| {
        app.automix_plan()
            .is_some_and(|p| (p.swap - 12.0).abs() < 1e-9)
    });
    let plan = h.app.automix_plan().unwrap();
    assert!((plan.start - 8.0).abs() < 1e-9, "{plan:?}");
    assert!(!h.app.engine_state().decks[1].playing, "still waiting");
}

#[test]
fn auto_dj_starts_the_transition_on_the_planned_bar() {
    let (mut h, _) = auto_dj_waiting("automix-planned");
    let plan = h.app.automix_plan().unwrap();
    // 4 bars of intro, 8 of room: the drop swap, B's drop on A's outro.
    assert_eq!((plan.style, plan.bars), (Style::DropSwap, 4), "{plan:?}");
    assert!((plan.swap - 12.0).abs() < 1e-9, "{plan:?}");
    assert!((plan.start - 8.0).abs() < 1e-9, "{plan:?}");
    assert_eq!(plan.cue_bar, Some(0.0));
    let start = Instant::now();
    while !h.app.engine_state().decks[1].playing {
        assert!(
            bar_of_a(&mut h) < 8.5,
            "B is late: A at bar {}",
            bar_of_a(&mut h)
        );
        assert!(start.elapsed() < super::WAIT, "timed out");
        h.frame();
    }
    let at = bar_of_a(&mut h);
    assert!((7.95..8.5).contains(&at), "B started at A's bar {at}");
    assert!(h.app.engine_state().sync.synced[1], "in sync");
}

/// The window is covered or minimized from the moment Auto DJ is switched on:
/// no frame is drawn, and the next track is still loaded, planned and
/// started. The hidden window asks for its next turn after a while, never at
/// once (nothing would slow that loop down).
#[test]
fn auto_dj_goes_on_while_the_window_is_hidden() {
    let (mut h, _) = a_playing(
        "automix-hidden",
        &[
            (0.0, PartKind::Intro),
            (8.0, PartKind::Drop),
            (24.0, PartKind::Outro),
        ],
        10.0,
    );
    let at_once = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&at_once);
    h.ctx.set_request_repaint_callback(move |info| {
        if info.delay.is_zero() {
            seen.fetch_add(1, Ordering::Relaxed);
        }
    });
    h.app.automation_request(AutoRequest::Choose(Mode::AutoDj));
    let start = Instant::now();
    let mut turns = 0;
    while !h.app.engine_state().decks[1].playing {
        assert!(start.elapsed() < super::WAIT, "timed out");
        h.hidden_frame();
        turns += 1;
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(h.app.engine_state().sync.synced[1], "in sync");
    let at_once = at_once.load(Ordering::Relaxed);
    assert!(
        at_once * 4 < turns,
        "{at_once} of {turns} turns asked at once"
    );
}

/// The one of B and C that Auto DJ did not pick.
fn other_than_picked(h: &Harness, ids: &[i64]) -> i64 {
    if h.app.decks[1].track_id() == Some(ids[1]) {
        ids[2]
    } else {
        ids[1]
    }
}

/// Frames for a few of Auto DJ's ticks.
fn some_ticks(h: &mut Harness) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        h.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Auto DJ has deck `d` waiting with `track`.
fn waits_with(h: &mut Harness, d: usize, track: i64) {
    h.until("Auto DJ plans onto it", move |app| {
        app.decks[d].track_id() == Some(track) && app.automix_plan().is_some()
    });
}

#[test]
fn a_track_loaded_by_hand_on_the_waiting_deck_is_the_next_one() {
    let (mut h, ids) = auto_dj_waiting("automix-hand-next");
    let other = other_than_picked(&h, &ids);
    h.app.load_from_library(1, other);
    waits_with(&mut h, 1, other);
    some_ticks(&mut h);
    assert_eq!(h.app.settings.automation.mode, Mode::AutoDj);
    assert_eq!(h.app.decks[1].track_id(), Some(other), "not loaded over");
    assert!(h.app.automix_plan().is_some());
    assert!(h.app.mixer.status().fader[1].abs() < 1e-6, "not on air yet");
    // The same with a load from Next.
    let third = if other == ids[1] { ids[2] } else { ids[1] };
    h.app.load_match(1, third, crate::stems::LoadAs::Primary);
    waits_with(&mut h, 1, third);
    assert_eq!(h.app.settings.automation.mode, Mode::AutoDj);
}

#[test]
fn a_track_loaded_by_hand_on_the_playing_deck_stops_auto_dj_and_puts_the_mixer_back() {
    let (mut h, ids) = auto_dj_waiting("automix-hand-load");
    h.app.settings.load_only_stopped = false;
    let other = other_than_picked(&h, &ids);
    h.app.load_from_library(0, other);
    h.frame();
    assert_eq!(h.app.settings.automation.mode, Mode::PlayCue);
    assert!(h.app.automix_plan().is_none(), "the transition is off");
    let mixer = h.app.mixer.status();
    assert!((mixer.eq[1][0] - 0.5).abs() < 1e-6, "B's bass back");
    assert!(mixer.fader[1].abs() < 1e-6, "B not on air");
    assert!((mixer.fader[0] - 1.0).abs() < 1e-6, "A as it was");
    h.frame();
    assert!(h.app.decks.iter().all(|d| d.automatic.mix.is_none()));
}

#[test]
fn a_track_waiting_on_a_deck_before_auto_dj_is_not_loaded_over() {
    let mut h = Harness::new("automix-prepared");
    let ids = tracks(&mut h, &[("A", &[]), ("B", &[]), ("C", &[])]);
    play_on_a(&mut h, ids[0], 2.0);
    h.app.load_from_library(1, ids[2]);
    h.until_engine("deck B has it", |s| s.decks[1].loaded);
    h.app.automation_request(AutoRequest::Choose(Mode::AutoDj));
    waits_with(&mut h, 1, ids[2]);
    some_ticks(&mut h);
    assert_eq!(h.app.decks[1].track_id(), Some(ids[2]));
}

#[test]
fn the_transition_shows_on_both_decks_from_the_start_of_the_track() {
    let mut h = Harness::new("automix-marks");
    let ids = tracks(&mut h, &[("A", &[]), ("B", &[])]);
    // 20 bars: the 4 bar fade starts at bar 12.
    play_on_a(&mut h, ids[0], 0.0);
    h.app.automation_request(AutoRequest::Choose(Mode::AutoDj));
    h.until("both marks show", |app| {
        app.decks[0].automatic.mix.is_some() && app.decks[1].automatic.mix.is_some()
    });
    assert!(bar_of_a(&mut h) < 7.0, "loaded at once");
    let plan = h.app.automix_plan().unwrap();
    let Some(MixMark::Out(span)) = h.app.decks[0].automatic.mix else {
        panic!("{:?}", h.app.decks[0].automatic.mix);
    };
    assert!((span.start - 2.0 * plan.start).abs() < 1e-6, "{span:?}");
    assert!((span.swap - 2.0 * plan.swap).abs() < 1e-6, "{span:?}");
    assert!(
        (span.end - 2.0 * (plan.swap + plan.tail)).abs() < 1e-6,
        "{span:?}"
    );
    assert!(matches!(h.app.decks[1].automatic.mix, Some(MixMark::In(_))));
    // Running: the span stays, the mark of where it comes in goes.
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::Seek { seconds: 22.0 }));
    h.app.flush();
    h.until_engine("B comes in", |s| s.decks[1].playing);
    h.frame();
    assert!(matches!(
        h.app.decks[0].automatic.mix,
        Some(MixMark::Out(_))
    ));
    assert!(h.app.decks[1].automatic.mix.is_none());
    // Over: the freed deck is loaded again at once, B the one mixed out.
    h.until("the next transition shows on B", |app| {
        matches!(app.decks[1].automatic.mix, Some(MixMark::Out(_)))
    });
    assert!(matches!(h.app.decks[0].automatic.mix, Some(MixMark::In(_))));
    h.app.automation_request(AutoRequest::Choose(Mode::Off));
    h.frame();
    assert!(h.app.decks.iter().all(|d| d.automatic.mix.is_none()), "off");
}

#[test]
fn moving_the_playing_track_past_the_start_plans_again_from_there() {
    let (mut h, _) = auto_dj_waiting("automix-seek");
    let was = h.app.automix_plan().unwrap();
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::Seek { seconds: 25.0 }));
    h.app.flush();
    h.until("planned again", move |app| {
        app.automix_plan().is_some_and(|p| p.start > was.start)
    });
    let plan = h.app.automix_plan().unwrap();
    assert!(plan.start >= bar_of_a(&mut h), "{plan:?}");
    assert!(!h.app.engine_state().decks[1].playing, "not at once");
}

#[test]
fn a_cancelled_pick_gives_way_to_another() {
    let (mut h, ids) = auto_dj_waiting("automix-cancel");
    let other = other_than_picked(&h, &ids);
    h.app.automation_request(AutoRequest::CancelTransition);
    h.frame();
    waits_with(&mut h, 1, other);
}

#[test]
fn the_next_track_brought_in_by_hand_is_left_to_the_user() {
    let (mut h, _) = auto_dj_waiting("automix-by-hand");
    h.app.mixer.apply(
        Action::Volume { channel: 1 },
        Trigger::Set(0.7),
        &mut h.app.outbox,
    );
    h.app.outbox.push(Command::Deck(1, DeckCommand::Play));
    h.app.flush();
    h.until("the transition is dropped", |app| {
        app.automix_plan().is_none()
    });
    some_ticks(&mut h);
    assert!((h.app.mixer.status().fader[1] - 0.7).abs() < 1e-6);
    assert!(h.app.decks.iter().all(|d| d.automatic.mix.is_none()));
}

#[test]
fn a_pick_that_leaves_the_active_collections_is_replaced() {
    let mut h = Harness::new("automix-collection");
    let ids = tracks(&mut h, &[("A", &[]), ("B", &[])]);
    // C in a collection of its own; A and B in the first.
    let gig = h.dir.join("Gig");
    std::fs::create_dir_all(&gig).unwrap();
    let samples = vec![6000i16; 2 * (RATE * LENGTH_S) as usize];
    let c = h.app.browser.add_files(&[write_wav(&gig, "C", &samples)])[0];
    h.app
        .apply_collection_action(CollectionAction::Create("Gig".into()));
    h.app
        .apply_collection_action(CollectionAction::AddFolder(1, gig));
    play_on_a(&mut h, ids[0], 0.0);
    h.app.automation_request(AutoRequest::Choose(Mode::AutoDj));
    h.until("Auto DJ plans", |app| app.automix_plan().is_some());
    let picked = h.app.decks[1].track_id().unwrap();
    // The pick's collection goes off.
    let (off, other) = if picked == c { (1, ids[1]) } else { (0, c) };
    h.app.apply_collection_action(CollectionAction::Toggle(off));
    waits_with(&mut h, 1, other);
}

#[test]
fn auto_dj_does_not_mix_into_a_paused_track() {
    let (mut h, _) = auto_dj_waiting("automix-paused");
    h.app.outbox.push(Command::Deck(0, DeckCommand::Pause));
    h.app.flush();
    h.until_engine("A pauses", |s| !s.decks[0].playing);
    // Longer than the 3 bars that were left before the start.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(7) {
        h.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!h.app.engine_state().decks[1].playing);
}

#[test]
fn a_track_without_sections_falls_back_to_the_fade_on_the_phrase() {
    let mut h = Harness::new("automix-fallback");
    let ids = tracks(&mut h, &[("A", &[]), ("B", &[])]);
    play_on_a(&mut h, ids[0], 10.0);
    h.app.settings.automation.mode = Mode::AutoMix;
    h.app.settings.automation.ramp_bars = 2;
    h.app.load_match(1, ids[1], crate::stems::LoadAs::Primary);
    h.until("AutoMix plans", |app| app.automix_plan().is_some());
    let plan = h.app.automix_plan().unwrap();
    assert_eq!((plan.style, plan.bars), (Style::Fade, 2), "{plan:?}");
    assert!(
        (plan.start / 8.0).fract().abs() < 1e-9,
        "on a phrase: {plan:?}"
    );
    assert!(plan.start >= bar_of_a(&mut h), "{plan:?}");
    assert!(h.app.sections_asked(ids[0]), "A's section map looked for");
    h.until("B's section map looked for once it has loaded", |app| {
        app.sections_asked(ids[1])
    });
}

#[test]
fn settings_saved_before_the_automatic_transition_still_read() {
    let text = r#"{"automation": {"mode": "auto", "ramp_bars": 8}}"#;
    let (settings, rejected) = crate::prefs::Settings::from_json(text);
    assert!(rejected.is_empty(), "{rejected:?}");
    let a = settings.automation;
    assert_eq!(
        (a.mode, a.ramp_bars),
        (Mode::Off, 8),
        "a saved mode is not kept"
    );
    assert!(a.auto_length, "the length is automatic");
    assert_eq!(a.style, None, "the style too");
}
