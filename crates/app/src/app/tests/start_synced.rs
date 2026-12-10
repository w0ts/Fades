//! Every deck starts with SYNC on: two tracks loaded and played, a deck
//! made master and then handed over, and a restart from settings saved
//! with SYNC off.

use fades_engine::{Command, DeckCommand, EngineState, SyncCommand};

use super::{Harness, RATE, write_wav};
use crate::status::Status;

/// Tracks of steady sound, analysed at the given tempos (grid from 0 s).
fn tracks(h: &mut Harness, tempos: &[f64]) -> Vec<i64> {
    let samples = vec![6000i16; 2 * (RATE * 30) as usize];
    let files: Vec<_> = (0..tempos.len())
        .map(|i| write_wav(&h.dir, &format!("t{i}"), &samples))
        .collect();
    let ids = h.app.browser.add_files(&files);
    let lib = h.app.browser.library().unwrap();
    for (&id, &bpm) in ids.iter().zip(tempos) {
        let update = fades_library::AnalysisUpdate {
            bpm: Some(bpm),
            grid_anchor_s: Some(0.0),
            musical_key: Some(1),
            key_text: Some("8A".into()),
            lufs: Some(-8.0),
            ..fades_library::AnalysisUpdate::default()
        };
        lib.save_analysis(id, &update).unwrap();
    }
    ids
}

fn load(h: &mut Harness, deck: usize, id: i64) {
    h.app.load_from_library(deck, id);
    h.until("the deck loads", |app| {
        app.decks[deck].track_id() == Some(id) && !app.decks[deck].is_busy()
    });
    h.until_grid(deck, "the grid is set", |_| true);
}

fn play(h: &mut Harness, deck: usize) {
    h.app.outbox.push(Command::Deck(deck, DeckCommand::Play));
    h.until_engine("the deck plays", |s| s.decks[deck].playing);
    for _ in 0..20 {
        h.frame();
    }
}

fn follows(state: &EngineState, deck: usize) -> bool {
    let sync = state.sync;
    sync.synced[deck]
        && sync.master != Some(deck)
        && sync.phase_locked[deck]
        && sync.phase[deck].abs() < 0.01
}

#[test]
fn two_tracks_loaded_and_played_start_synced_the_first_one_leading() {
    let mut h = Harness::new("start-synced-two");
    let ids = tracks(&mut h, &[120.0, 124.0]);
    load(&mut h, 0, ids[0]);
    load(&mut h, 1, ids[1]);
    let state = h.app.engine_state();
    assert!(
        state.sync.synced[0] && state.sync.synced[1],
        "{:?}",
        state.sync
    );
    play(&mut h, 0);
    play(&mut h, 1);
    let state = h.app.engine_state();
    assert_eq!(state.sync.master, Some(0), "the first deck played leads");
    assert!(state.sync.synced[0], "the master keeps SYNC on");
    assert!(follows(&state, 1), "{:?}", state.sync);
    let bpm = state.decks[1].effective_bpm().unwrap_or(0.0);
    assert!(
        (bpm - 120.0).abs() < 1.3,
        "deck B at the master's tempo: {bpm}"
    );
}

#[test]
fn a_deck_made_master_follows_again_once_another_leads() {
    let mut h = Harness::new("start-synced-master");
    let ids = tracks(&mut h, &[120.0, 124.0]);
    load(&mut h, 0, ids[0]);
    load(&mut h, 1, ids[1]);
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetMaster(Some(1))));
    play(&mut h, 1);
    play(&mut h, 0);
    assert_eq!(h.app.engine_state().sync.master, Some(1));
    h.app.outbox.push(Command::Deck(1, DeckCommand::Pause));
    h.until_engine("deck A leads", |s| s.sync.master == Some(0));
    play(&mut h, 1);
    let state = h.app.engine_state();
    assert!(follows(&state, 1), "{:?}", state.sync);
}

#[test]
fn a_sample_deck_starts_synced() {
    let mut h = Harness::new("start-synced-sample");
    h.app
        .set_deck_kind(2, crate::sample_view::DeckKind::SampleDeck);
    for _ in 0..5 {
        h.frame();
    }
    assert!(h.app.engine_state().sync.synced[2]);
    let view = h.app.decks[2].sample_deck.as_ref().expect("a sample deck");
    assert!(view.is_synced, "its SYNC button is lit");
}

#[test]
fn settings_saved_with_sync_off_start_with_sync_on() {
    let old = r#"{"decks": [{"synced": false}, {"synced": false}, {"synced": false}, {"synced": false}], "clock_bpm": 124.0}"#;
    let status: Status = serde_json::from_str(old).unwrap();
    assert!(status.decks.iter().all(|d| !d.synced));
    let mut h = Harness::new("start-synced-restart");
    h.app.settings.status = status;
    h.app.restore_status();
    h.frame();
    h.frame();
    let sync = h.app.engine_state().sync;
    assert!(
        sync.synced[..fades_engine::DECKS].iter().all(|&s| s),
        "{sync:?}"
    );
}
