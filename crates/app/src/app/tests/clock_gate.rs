//! The MIDI clock out follows the decks the app counts playing: the
//! engine's play flag alone (a timecode deck whose record stands still, or
//! the Track Editor's deck) does not start it.

use fades_engine::{Command, MidiClockCommand};

use super::Harness;
use crate::App;

fn sends(app: &App) -> Vec<bool> {
    app.outbox
        .iter()
        .filter_map(|c| match c {
            Command::MidiClock(MidiClockCommand::Send(on)) => Some(*on),
            _ => None,
        })
        .collect()
}

#[test]
fn the_midi_clock_starts_only_with_a_deck_the_app_counts_playing() {
    let mut h = Harness::new("clock-gate");
    h.app.settings.midi_clock_send = true;
    h.app.settings.midi_clock_all_ports = false;
    h.app.settings.midi_clock_outputs.clear();
    let mut state = h.app.engine_state();
    state.decks[0].playing = true;
    h.app.playing.fill(false);
    h.app.outbox.clear();
    h.app.background_work(&h.ctx, &state);
    assert_eq!(
        sends(&h.app),
        [false; 0],
        "a still record does not start it"
    );

    h.app.playing[0] = true;
    h.app.outbox.clear();
    h.app.background_work(&h.ctx, &state);
    assert_eq!(sends(&h.app), [true], "a deck playing starts it");
}

/// A stab over before the app looked: the engine's count still switches the
/// clock on, so the wait to stop it runs.
#[test]
fn a_start_the_app_missed_still_reaches_the_gate() {
    let mut h = Harness::new("clock-gate-stab");
    h.app.settings.midi_clock_send = true;
    h.app.settings.midi_clock_all_ports = false;
    h.app.settings.midi_clock_outputs.clear();
    h.app.settings.midi_clock_stop_after_s = 0;
    let mut state = h.app.engine_state();
    state.silent_start.count = 1;
    h.app.playing.fill(false);
    h.app.outbox.clear();
    h.app.background_work(&h.ctx, &state);
    assert_eq!(sends(&h.app), [true]);
    h.app.outbox.clear();
    h.app.background_work(&h.ctx, &state);
    assert_eq!(sends(&h.app), [false], "stopped after the wait");
}

/// Link is never switched on here: nothing reaches a network.
#[test]
fn only_a_leading_fades_moves_the_sessions_bar() {
    let mut h = Harness::new("link-bar");
    let mut state = h.app.engine_state();
    let time = fades_link::host_micros();
    state.link_clock_us = Some(time);
    state.sync.leading = true;
    state.sync.clock_beat = 8.0;
    state.silent_start.bar_shift = 1.0;
    h.app.settings.link_lead = false;
    let before = h.app.link.capture().0;
    assert!(!h.app.lead_link_bar(&state), "following");
    assert_eq!(h.app.link.capture().0, before);
    h.app.settings.link_lead = true;
    assert!(h.app.lead_link_bar(&state));
    let phase = h.app.link.phase_at_time(time, 4.0);
    assert!((phase - 1.0).abs() < 1e-4, "{phase}");
    state.sync.leading = false;
    assert!(!h.app.lead_link_bar(&state), "no master deck plays");
}
