//! An Overbridge box as a lead: the auto master takes it only when no
//! other deck can lead (and only when it may), by hand it leads like any
//! deck, the sample decks' setting leaves it alone, and a track deck
//! syncs to it on its bars.

use std::sync::Arc;

use fades_deck::{Command as DeckCommand, Deck, Grid, Track};

use super::*;

const RATE: u32 = 1_000;
const BLOCK: usize = 64;

fn track(bpm: f64) -> Deck {
    let mut d = Deck::new(RATE);
    let samples = vec![0.25f32; 2 * RATE as usize * 600];
    d.handle(DeckCommand::Load(Arc::new(Track::from_stereo(
        RATE, samples,
    ))));
    d.handle(DeckCommand::SetGrid(Some(Grid::new(bpm, 0.0))));
    d
}

fn boxed(auto: bool, playing: bool) -> Lead {
    Lead {
        loaded: true,
        playing,
        bpm: 126.0,
        beat: 8.0,
        kind: LeadKind::Box { auto },
    }
}

fn step(sync: &mut Sync, decks: &mut [Deck], leads: &[Option<Lead>]) {
    sync.update_with(decks, leads, &[true; MAX_DECKS], BLOCK, RATE);
    let mut out = vec![0.0f32; 2 * BLOCK];
    for d in decks.iter_mut() {
        d.process(&mut out);
    }
}

#[test]
fn the_auto_master_takes_a_box_only_when_no_other_deck_can_lead() {
    let mut decks = [track(124.0), Deck::new(RATE)];
    let mut sync = Sync::default();
    let leads = [None, Some(boxed(true, true))];
    decks[0].handle(DeckCommand::Play);
    step(&mut sync, &mut decks, &leads);
    assert_eq!(sync.state().master, Some(0), "the track deck first");
    decks[0].handle(DeckCommand::Pause);
    step(&mut sync, &mut decks, &leads);
    assert_eq!(sync.state().master, Some(1), "stopped: the box leads");
    assert!((sync.state().clock_bpm - 126.0).abs() < 1e-9);
    decks[0].handle(DeckCommand::Play);
    step(&mut sync, &mut decks, &leads);
    assert_eq!(sync.state().master, Some(1), "and keeps the lead");
}

#[test]
fn a_box_that_may_not_lead_by_itself_leads_only_when_made_master() {
    let mut decks = [track(124.0), Deck::new(RATE)];
    let mut sync = Sync::default();
    let leads = [None, Some(boxed(false, true))];
    decks[0].handle(DeckCommand::Play);
    step(&mut sync, &mut decks, &leads);
    decks[0].handle(DeckCommand::Pause);
    step(&mut sync, &mut decks, &leads);
    assert_eq!(
        sync.state().master,
        Some(0),
        "the stopped deck stays master"
    );
    sync.handle(Command::SetMaster(Some(1)));
    step(&mut sync, &mut decks, &leads);
    assert_eq!(sync.state().master, Some(1), "by hand");
    assert!((sync.state().clock_bpm - 126.0).abs() < 1e-9);
}

#[test]
fn the_sample_decks_setting_leaves_a_box_alone() {
    let mut decks = [Deck::new(RATE), Deck::new(RATE)];
    let mut sync = Sync::default();
    sync.handle(Command::SetSampleDecksLead(false));
    step(&mut sync, &mut decks, &[None, Some(boxed(true, true))]);
    assert_eq!(sync.state().master, Some(1));
}

#[test]
fn a_track_deck_syncs_to_a_box_on_its_bars() {
    let mut decks = [track(120.0), Deck::new(RATE)];
    let mut sync = Sync::default();
    sync.handle(Command::SetMaster(Some(1)));
    let mut lead = Lead {
        beat: 9.0,
        ..boxed(true, true)
    };
    step(&mut sync, &mut decks, &[None, Some(lead)]);
    decks[0].handle(DeckCommand::Play);
    for _ in 0..40 {
        lead.beat = sync.state().clock_beat + BLOCK as f64 / f64::from(RATE) * lead.bpm / 60.0;
        step(&mut sync, &mut decks, &[None, Some(lead)]);
    }
    let state = decks[0].state();
    let bpm = state.effective_bpm().unwrap();
    assert!((bpm - 126.0).abs() < 0.5, "the box's tempo: {bpm}");
    // The deck has played the block since the clock's step.
    let block = BLOCK as f64 / f64::from(RATE) * bpm / 60.0;
    let beat = decks[0].beat_position().unwrap() - block;
    let bar = (beat - sync.state().clock_beat).rem_euclid(4.0);
    assert!(
        bar < 0.05 || bar > 3.95,
        "on the box's bar: {beat} vs {}",
        sync.state().clock_beat
    );
}
