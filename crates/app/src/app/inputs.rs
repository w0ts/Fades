//! The device's inputs follow what reads them (`inputs_wanted`): asked of
//! the engine when that changes, opened and closed on the audio device's
//! worker, never on this thread.

use fades_engine::{DECKS, EngineState, InputsDone};

use crate::App;
use crate::audio_watch::Done;
use crate::inputs_wanted::{InputPage, InputReaders, Opening, PrefsShown, inputs_wanted};
use crate::prefs::Section;

impl App {
    /// What reads the inputs now.
    fn input_readers(&self, state: &EngineState) -> InputReaders {
        let decks = 0..DECKS.min(self.decks.len());
        InputReaders {
            deck: decks.into_iter().any(|d| {
                self.decks[d].live || self.settings.timecode.decks.get(d).is_some_and(|t| t.on)
            }),
            external_mixer: self.settings.external_mixer.on,
            send: self.settings.input_routing.send,
            loop_source: state.loop_recorder.source,
            input_page: InputPage::of(
                PrefsShown {
                    page: [Section::InputRouting, Section::Dvs]
                        .into_iter()
                        .any(|s| self.prefs.shows(s)),
                    pairs: self.prefs.input_pairs_open,
                },
                self.audio_device.opening_inputs,
                state.decks.iter().take(DECKS).any(|d| d.playing),
            ),
        }
    }

    /// Every frame: whether the inputs are wanted, and when the engine
    /// holds them otherwise, the open or close handed to the worker (tried
    /// again next frame while it is busy).
    pub(crate) fn follow_input_readers(&mut self, state: &EngineState) {
        let wanted = inputs_wanted(&self.input_readers(state));
        self.audio_device.inputs_wanted = wanted;
        let Ok(engine) = &mut self.engine else {
            return;
        };
        if engine.inputs_wanted() == wanted || self.audio_device.worker.busy() {
            return;
        }
        if let Some(job) = engine.want_inputs(wanted) {
            if self.audio_device.opening_inputs == Opening::DropsOutput {
                // The session switch drops the output for a moment: our own
                // doing, not a lost device.
                self.audio_device.own_switch = Some(std::time::Instant::now());
            }
            let sent = self
                .audio_device
                .worker
                .submit("opening or closing the audio inputs", move || {
                    Done::Inputs(Box::new(job.run()))
                });
            if !sent {
                log::error!("cannot hand the audio inputs to the audio device's thread");
            }
        }
    }

    /// The worker opened or closed the inputs: what it opened goes in, or,
    /// no longer wanted by now, back to the worker to be closed.
    pub(crate) fn inputs_done(&mut self, done: InputsDone) {
        let Ok(engine) = &mut self.engine else {
            return;
        };
        let Some(job) = engine.finish_inputs(done) else {
            return;
        };
        let sent = self
            .audio_device
            .worker
            .submit("closing the audio inputs", move || {
                Done::Inputs(Box::new(job.run()))
            });
        if !sent {
            log::error!("cannot hand the audio inputs to the audio device's thread");
        }
    }
}
