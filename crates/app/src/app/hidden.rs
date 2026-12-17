//! What a frame does besides drawing, in steps shared with the window that
//! is covered or minimized: no frame is drawn then, but the set goes on. The
//! controllers play the decks, tracks load, the automation mixes, a
//! recording is written and the audio device is watched.

use std::time::Duration;

use eframe::egui;
use fades_engine::{DECKS, EngineState};

use crate::deck_view::DeckView;
use crate::{App, sample_view, timecode};

/// How often a hidden window runs while something plays or loads.
const BUSY: Duration = Duration::from_millis(50);
/// And while nothing does.
const QUIET: Duration = Duration::from_secs(1);

impl App {
    /// Runs the set while the window is hidden. Without the keyboard: its
    /// events go to the window, and the context still holds the last frame's.
    pub(crate) fn run_while_hidden(&mut self, ctx: &egui::Context) {
        let hidden = ctx.input(|i| i.viewport().visible() == Some(false));
        if !hidden || self.idle.asleep() {
            return;
        }
        self.poll_decks();
        self.flush();
        self.serve_engine();
        let state = self.engine_state();
        self.note_playing(&state);
        if let Some(controls) = &mut self.controls {
            let events = controls.take_device_events();
            if !events.is_empty() {
                self.idle.touch();
            }
            self.carry_out_events(ctx, &events, &state);
            // At once, as in a drawn frame: what follows can take longer.
            self.flush_with_controls();
        }
        if let Some(controls) = &mut self.controls {
            controls.watch_ports(ctx);
        }
        self.poll_takes(ctx, &state);
        self.background_work(ctx, &state);
        self.track_played_state(&state);
        self.list_recorded_tracks(&state);
        self.flush_with_controls();
        self.note_quit_question(&state);
        let busy =
            state.decks.iter().any(|d| d.playing) || self.decks.iter().any(DeckView::is_busy);
        ctx.request_repaint_after(if busy { BUSY } else { QUIET });
    }

    /// Takes what the decks' workers finished and what was dropped or edited
    /// on them.
    pub(crate) fn poll_decks(&mut self) {
        let mut events = Vec::new();
        for deck in 0..DECKS {
            events.extend(self.decks[deck].poll(&mut self.outbox));
            // What the User dropped or edited on the deck: gestures.
            self.gestures.begin(self.outbox.len());
            if let Some(path) = self.decks[deck].pending_open.take() {
                self.open_file(deck, path);
            }
            if let Some(track) = self.decks[deck].pending_track.take() {
                // A drop from the list: from Next while it shows, as a click.
                self.load_selected(deck, track, crate::stems::LoadAs::Primary);
            }
            if std::mem::take(&mut self.decks[deck].pending_save_loop) {
                self.save_loop_from(sample_view::LoopDrag::Deck(deck));
            }
            for (id, edit) in self.decks[deck].take_cue_edits() {
                self.edit_cue(deck, id, &edit);
            }
            self.gestures.end(self.outbox.len());
        }
        events.extend(self.editor.view.poll(&mut self.outbox));
        self.poll_sample_deck();
        self.handle_deck_events(events);
    }

    /// What the engine needs of the app each frame.
    pub(crate) fn serve_engine(&mut self) {
        let mut loop_copy = None;
        if let Ok(engine) = &mut self.engine {
            engine.serve_while_lost();
            engine.controller().collect_garbage();
            loop_copy = engine.controller().take_loop_copy();
        }
        if let Some(copy) = loop_copy {
            self.finish_loop_capture(&copy);
        }
    }

    /// Which decks play, and what follows from it: the screen stays on, the
    /// background work slows down.
    pub(crate) fn note_playing(&mut self, state: &EngineState) {
        self.playing = std::array::from_fn(|d| {
            timecode::counts_as_playing(state.decks[d].playing, state.timecode[d].as_ref())
        });
        // A sync that is running keeps the screen on too: the iPad suspends
        // its network when it sleeps. So does a Performance test: its decks
        // are not the player's, and a locked screen stops the frames it
        // needs and changes what it measures.
        let syncing = self.wifi.borrow().pulling()
            || self.sync.borrow().keeps_awake(&self.settings.fades_sync);
        let busy = syncing || self.device_test.running() || !self.moving.at_rest();
        self.keep_awake.update(
            self.settings.keep_screen_awake || busy,
            self.playing.contains(&true) || busy,
        );
        self.pace_background(state);
    }

    /// The recordings, the saved loops, the set played back and the timecode
    /// records.
    pub(crate) fn poll_takes(&mut self, ctx: &egui::Context, state: &EngineState) {
        self.poll_recorder();
        self.poll_loop_saves(ctx);
        self.poll_set_recording();
        self.poll_set_playback();
        self.follow_live_key();
        self.poll_timecode(state);
    }
}
