//! Tracks played lately show their text dimmed in the track list: those
//! played in this session, or, as the User picks, within the last 24
//! hours from the play history.

use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32, Shape};
use egui::epaint::ClippedShape;
use fades_library::clock::LocalTime;

use super::Harness;
use super::cues::frame_with;
use crate::played_lately::PlayedWindow;
use crate::toolkit::ink::{Ink, ratio};

/// The colour each painted text whose whole text is `text` is drawn in.
fn inks(shapes: &[ClippedShape], text: &str) -> Vec<Color32> {
    fn walk(shape: &Shape, text: &str, out: &mut Vec<Color32>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, text, out)),
            Shape::Text(t) if t.galley.text() == text => {
                let ink = t.galley.job.sections.first().map_or(t.fallback_color, |s| {
                    if s.format.color == Color32::PLACEHOLDER {
                        t.fallback_color
                    } else {
                        s.format.color
                    }
                });
                out.push(t.override_text_color.unwrap_or(ink));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, text, &mut out);
    }
    out
}

/// The one colour `title` is drawn in, in the list.
fn ink_of(h: &mut Harness, title: &str) -> Color32 {
    h.frame();
    let found = inks(&frame_with(h, Vec::new()), title);
    assert!(!found.is_empty(), "{title} drawn");
    found[0]
}

/// Two tracks in the collection, the list showing them.
fn two_tracks(h: &mut Harness) -> (i64, i64) {
    let first = super::silent_wav(&h.dir, "first");
    let second = super::silent_wav(&h.dir, "second");
    let ids = h.app.browser.add_files(&[first, second]);
    if h.app.browser.matching() {
        h.app.browser.toggle_matching();
    }
    (ids[0], ids[1])
}

/// Deck A plays `id` long enough to count as played.
fn play(h: &mut Harness, id: i64) {
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| app.decks[0].track_id() == Some(id));
    h.app.settings.played_state_delay = 0.0;
    let mut state = fades_engine::EngineState::default();
    state.decks[0].playing = true;
    state.mixer.channels[0].fader = 1.0;
    h.app.track_played_state(&state);
}

#[test]
fn a_track_played_in_this_session_shows_dimmed() {
    let mut h = Harness::new("played-dim-session");
    let (first, _) = two_tracks(&mut h);
    let t = crate::theme::DARK;
    assert_eq!(ink_of(&mut h, "first"), t.text, "not played yet");
    play(&mut h, first);
    let lib = h.app.browser.library().unwrap();
    assert_eq!(lib.history_sessions().unwrap().len(), 1, "in the history");
    assert_eq!(ink_of(&mut h, "first"), Ink::Dim.resolve(&t));
    assert_eq!(ink_of(&mut h, "second"), t.text, "not played");
    let on_selection = ratio(Ink::Dim.resolve(&t), t.selection);
    assert!(
        on_selection >= crate::contrast_audit::MIN_RATIO,
        "a selected played track still reads: {on_selection}"
    );
}

#[test]
fn the_last_24_hours_come_from_the_play_history() {
    let mut h = Harness::new("played-dim-day");
    let (first, second) = two_tracks(&mut h);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let lib = h.app.browser.library().unwrap();
    // An earlier run of Fades: one play two hours ago, one 30 hours ago.
    let session = lib
        .start_history_session(LocalTime::from_unix(now - 30 * 3600))
        .unwrap();
    lib.add_history_entry(session, first, 0, LocalTime::from_unix(now - 2 * 3600))
        .unwrap();
    lib.add_history_entry(session, second, 1, LocalTime::from_unix(now - 30 * 3600))
        .unwrap();
    h.app.browser.refresh();
    let t = crate::theme::DARK;

    assert_eq!(h.app.settings.played_window, PlayedWindow::Session);
    assert_eq!(
        ink_of(&mut h, "first"),
        t.text,
        "played before Fades started"
    );

    h.app.settings.played_window = PlayedWindow::Day;
    assert_eq!(
        ink_of(&mut h, "first"),
        Ink::Dim.resolve(&t),
        "two hours ago"
    );
    assert_eq!(ink_of(&mut h, "second"), t.text, "too long ago");
}

#[test]
fn settings_without_the_choice_dim_this_session() {
    let (s, rejected) = crate::prefs::Settings::from_json(r#"{"row_height": 30.0}"#);
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(s.played_window, PlayedWindow::Session);
    let text = serde_json::to_string(&crate::prefs::Settings {
        played_window: PlayedWindow::Day,
        ..crate::prefs::Settings::default()
    })
    .unwrap();
    let (back, _) = crate::prefs::Settings::from_json(&text);
    assert_eq!(back.played_window, PlayedWindow::Day);
}
