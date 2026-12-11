//! The live separation of a realtime scenario: the app's own live worker
//! (`stem_jobs::live`: it follows each deck's playhead, serves the deck that
//! needs a window soonest, idles once every deck is ahead, and gives way to
//! the audio through its governor) driven on a thread of the test's own, with
//! the test's separator and a deck of the test's engine for each job. The
//! decks play the plain track and take the stems as they are published,
//! exactly as a deck in use does.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fades_engine::{Command, Controller, DeckCommand, EngineState, Track};
use fades_separate::Separator;

use super::buffer;
use crate::device_test::audio;
use crate::stem_jobs::Audio;
use crate::stem_jobs::live::{LiveRequest, LiveShared, LiveWorker, Step};
use crate::streaming;

/// How long the worker rests when no deck needs a window.
const IDLE: Duration = Duration::from_millis(20);

/// One window the worker ran: its whole turn (the cycle) and the time inside
/// the model's run call, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WindowTime {
    pub cycle_s: f32,
    pub model_s: f32,
}

/// The decks of the scenario and the jobs they share.
pub struct Jobs {
    shared: Mutex<LiveShared>,
    decks: usize,
}

/// Where the live stems of `mix` on `deck` go when they stream, by the
/// app's own rule (the test's separator is loaded already); `coming`: bytes
/// the other decks' stems still add in memory.
fn stream_file(deck: usize, mix: &Track, coming: u64) -> Option<PathBuf> {
    streaming::live_stems_target(
        &streaming::dir(),
        streaming::forced(),
        deck,
        mix.frames(),
        coming,
        false,
    )
}

impl Jobs {
    /// Loads a plain track on each of `decks` decks of `controller` and
    /// starts the live separation of each (one track a deck, the jobs sharing
    /// the one worker); nothing plays yet.
    pub fn start(
        controller: &mut Controller,
        decks: usize,
        fine: bool,
        mixes: &[Arc<Track>],
    ) -> Self {
        let mut shared = LiveShared::default();
        // The stems the decks before still add: what a deck deciding now
        // cannot count on.
        let mut coming = 0;
        for (deck, mix) in mixes.iter().enumerate().take(decks) {
            audio::load_mix(controller, deck, fine, Arc::clone(mix));
            let stream = stream_file(deck, mix, coming);
            if stream.is_none() {
                coming += streaming::stems_to_come(mix.frames(), 0);
            }
            let growing = shared.start(LiveRequest {
                deck,
                track: i64::try_from(deck).unwrap_or(i64::MAX),
                file: PathBuf::from(format!("performance-test-{deck}")),
                mix: Arc::clone(mix),
                targets: Vec::new(),
                trim: None,
                stream,
            });
            audio::send_command(controller, Command::Deck(deck, DeckCommand::Grow(growing)));
        }
        Self {
            shared: Mutex::new(shared),
            decks,
        }
    }

    /// What the worker is told each time round: where each deck is and how
    /// fast it moves, the engine's dropouts so far and its recent load
    /// (permille, `LoadWatch`).
    pub fn follow(&self, state: &EngineState, dropouts: u64, load_permille: u64) {
        let Ok(mut shared) = self.shared.lock() else {
            return;
        };
        for deck in 0..self.decks {
            let d = &state.decks[deck];
            shared.set_playhead(deck, d.position_s, if d.playing { d.tempo } else { 0.0 });
        }
        shared.set_audio(Audio {
            playing: true,
            decks_playing: self.decks,
            keylock: true,
            dropouts,
            load_permille,
        });
    }

    /// Each deck's seconds of ready stems ahead of its playhead and blocks
    /// ready in all; `None` for a deck with no job (not started yet, or
    /// finished: the worker drops a finished job, so the watch tells the two
    /// apart).
    pub fn buffers(&self, state: &EngineState) -> Vec<Option<buffer::DeckReading>> {
        let growing: Vec<_> = {
            let Ok(shared) = self.shared.lock() else {
                return vec![None; self.decks];
            };
            (0..self.decks).map(|d| shared.growing(d)).collect()
        };
        growing
            .iter()
            .zip(&state.decks)
            .map(|(g, deck)| {
                g.as_ref().map(|g| buffer::DeckReading {
                    lead_s: buffer::lead_s(
                        g.blocks(),
                        &|b| g.block_frames(b),
                        &|b| g.is_ready(b),
                        g.mix().sample_rate(),
                        deck.position_s,
                    ),
                    ready_blocks: g.ready_blocks(),
                })
            })
            .collect()
    }

    /// The worker's loop: windows until `stop`, each timed (its turn, and
    /// the model's share of it: the separator's model time over the turn)
    /// and pushed on `windows`. Rests while no deck needs one.
    pub fn serve(
        &self,
        separator: &mut Separator,
        stop: &AtomicBool,
        windows: &Mutex<Vec<WindowTime>>,
    ) {
        let mut worker = LiveWorker::default();
        while !stop.load(Ordering::Relaxed) {
            let (before, began) = (worker.windows_run(), Instant::now());
            let model_before = fades_separate::busy_ns();
            let step = worker.step(&self.shared, separator);
            let ran = worker.windows_run() > before;
            if ran && let Ok(mut all) = windows.lock() {
                let model_ns = fades_separate::busy_ns().saturating_sub(model_before);
                all.push(WindowTime {
                    cycle_s: began.elapsed().as_secs_f32(),
                    model_s: Duration::from_nanos(model_ns).as_secs_f32(),
                });
            }
            match step {
                Step::Worked if ran => {}
                // Paused: the worker waited itself (the audio dropped out).
                Step::Paused => {}
                Step::Done(finished) => log::debug!("performance test: {finished:?}"),
                Step::Idle | Step::Worked => std::thread::sleep(IDLE),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_deck_gets_its_own_job_and_its_growing_stems() {
        let (mut renderer, mut controller) = fades_engine::channel_with_workers(8_000, 0);
        let mixes: Vec<_> = (0..2).map(|d| audio::mix_for(8_000, 2, d)).collect();
        let jobs = Jobs::start(&mut controller, 2, false, &mixes);
        let mut out = vec![0.0; 256 * 2];
        renderer.render(&mut out, 2, None);
        let shared = jobs.shared.lock().unwrap();
        assert!(shared.growing(0).is_some() && shared.growing(1).is_some());
        assert!(shared.growing(2).is_none());
        assert!(shared.has_track(0) && shared.has_track(1));
        drop(shared);
        let state = controller.state();
        assert!(state.decks[0].loaded && state.decks[1].loaded);
    }

    #[test]
    fn the_playheads_and_the_audio_reach_the_worker() {
        let (_renderer, mut controller) = fades_engine::channel_with_workers(8_000, 0);
        let mixes = vec![audio::mix_for(8_000, 2, 0)];
        let jobs = Jobs::start(&mut controller, 1, true, &mixes);
        jobs.follow(&EngineState::default(), 3, 0);
        let shared = jobs.shared.lock().unwrap();
        assert!(shared.playing(), "the decks play while the scenario runs");
    }
}
