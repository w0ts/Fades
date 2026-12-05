//! The automatic transition wired: Auto DJ starts it on the planned bar, a
//! load by hand stops it, a track without drops or breaks falls back to
//! the fade, and older settings still read.

use std::time::{Duration, Instant};

use fades_engine::{Command, DeckCommand, SyncCommand};
use fades_library::automatic_cues::{AutomaticCue, AutomaticCues};

use super::{Harness, RATE, write_wav};
use crate::automation::{Mode, Style};
use crate::browser::auto_button::AutoRequest;

/// 40 s of steady sound: 20 bars at 120 BPM.
const LENGTH_S: u32 = 40;

/// Tracks of steady sound at 120 BPM from 0 s, analysed, with drops (and
/// breaks) at the given seconds.
fn tracks(h: &mut Harness, names: &[(&str, &[(f64, &str)])]) -> Vec<i64> {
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
                    kind: kind.into(),
                    name: None,
                    strength: 1.0,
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

/// A ends on a break at bar 12 (24 s) after a drop at bar 4; B and C drop
/// at bar 4 (8 s).
fn auto_dj_waiting(name: &str) -> (Harness, Vec<i64>) {
    let mut h = Harness::new(name);
    let ids = tracks(
        &mut h,
        &[
            ("A", &[(8.0, "drop"), (24.0, "break")]),
            ("B", &[(8.0, "drop")]),
            ("C", &[(8.0, "drop")]),
        ],
    );
    play_on_a(&mut h, ids[0], 10.0);
    h.app.automation_request(AutoRequest::Choose(Mode::AutoDj));
    h.until("Auto DJ plans the transition", |app| {
        app.automix_plan().is_some()
    });
    (h, ids)
}

#[test]
fn auto_dj_starts_the_transition_on_the_planned_bar() {
    let (mut h, _) = auto_dj_waiting("automix-planned");
    let plan = h.app.automix_plan().unwrap();
    // 4 bars of intro, 8 of room: the drop swap, B's drop on A's break.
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
        assert!(start.elapsed() < Duration::from_secs(30), "timed out");
        h.frame();
    }
    let at = bar_of_a(&mut h);
    assert!((7.95..8.5).contains(&at), "B started at A's bar {at}");
    assert!(h.app.engine_state().sync.synced[1], "in sync");
}

#[test]
fn a_track_loaded_by_hand_stops_auto_dj_and_puts_the_mixer_back() {
    let (mut h, ids) = auto_dj_waiting("automix-hand-load");
    let other = if h.app.decks[1].track_id() == Some(ids[1]) {
        ids[2]
    } else {
        ids[1]
    };
    h.app.load_from_library(1, other);
    h.frame();
    assert_eq!(h.app.settings.automation.mode, Mode::PlayCue);
    assert!(h.app.automix_plan().is_none(), "the transition is off");
    let mixer = h.app.mixer.status();
    assert!((mixer.eq[1][0] - 0.5).abs() < 1e-6, "B's bass back");
    assert!(mixer.fader[1].abs() < 1e-6, "B not on air");
    assert!((mixer.fader[0] - 1.0).abs() < 1e-6, "A as it was");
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
    assert!(
        h.app.sections_asked(ids[0]),
        "A's drops and breaks looked for"
    );
    h.until(
        "B's drops and breaks looked for once it has loaded",
        |app| app.sections_asked(ids[1]),
    );
}

#[test]
fn settings_saved_before_the_automatic_transition_still_read() {
    let text = r#"{"automation": {"mode": "auto", "ramp_bars": 8}}"#;
    let (settings, rejected) = crate::prefs::Settings::from_json(text);
    assert!(rejected.is_empty(), "{rejected:?}");
    let a = settings.automation;
    assert_eq!((a.mode, a.ramp_bars), (Mode::AutoDj, 8));
    assert!(a.auto_length, "the length is automatic");
    assert_eq!(a.style, None, "the style too");
}
