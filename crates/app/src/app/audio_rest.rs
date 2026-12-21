//! Letting go of the audio device, the app's side (the rule is
//! `audio_rest`): the streams are closed and opened on the audio device's
//! worker. While they are closed the engine's commands are still carried
//! out, without a sound (`Engine::serve_while_lost`): the screen shows them,
//! and a deck started stands where it is until the stream is there.

use fades_engine::{Engine, EngineState};

use crate::App;
use crate::audio_rest::{Inputs, Need, Step, need_of};
use crate::audio_watch::{Done, Origin};

impl App {
    /// After the frame's commands went to the engine: lets go of the device
    /// or takes it again, as the rule says.
    pub(crate) fn follow_audio_use(&mut self) {
        let Ok(engine) = &mut self.engine else {
            return;
        };
        engine.serve_while_lost();
        let (resting, lost) = (engine.resting(), engine.lost());
        let stirred = engine.stirred().then_some(Need::Soon);
        let state = self.engine_state();
        let need = self.audio_need(&state).or(stirred);
        let step = self.audio_device.rest.decide(&Inputs {
            now: self.idle.now(),
            need,
            loads: state.decks.iter().map(|d| d.generation).sum(),
            resting,
            lost,
        });
        match step {
            Step::Stay => {}
            Step::Release => {
                if self.close_audio() {
                    log::info!("audio device let go of: nothing sounded for 30 s");
                }
            }
            Step::Open(need) => {
                if !self.audio_device.worker.busy() {
                    log::info!("audio device wanted again: {need:?}");
                }
                self.reopen_audio(Origin::Rest);
            }
        }
    }

    /// What needs the device now.
    fn audio_need(&self, state: &EngineState) -> Option<Need> {
        let inputs = self.engine.as_ref().is_ok_and(Engine::inputs_wanted);
        need_of(state).or_else(|| {
            [
                (self.midi_clock.sending(), Need::MidiClock),
                (
                    self.recorder.recording() || self.set_recording(),
                    Need::Recording,
                ),
                (self.set_playing(), Need::SetPlayback),
                (self.device_test.running(), Need::Test),
                (inputs, Need::Inputs),
                (self.dn2.sounding(), Need::Overbridge),
                (self.copying_in_background(), Need::Copying),
            ]
            .into_iter()
            .find_map(|(needed, need)| needed.then_some(need))
        })
    }

    /// Audio files are copied on a phone or tablet, which stops an app that
    /// is off the screen and holds no audio device.
    fn copying_in_background(&self) -> bool {
        let sync = self.sync.borrow();
        sync.on_mobile() && (sync.copying_audio() || self.wifi.borrow().pulling())
    }

    /// Closes the audio streams on the device's worker. `false`: the worker
    /// is busy and nothing was done.
    pub(crate) fn close_audio(&mut self) -> bool {
        let Ok(engine) = &mut self.engine else {
            return true;
        };
        if self.audio_device.worker.busy() {
            return false;
        }
        let Some(job) = engine.begin_close() else {
            return true;
        };
        let sent = self
            .audio_device
            .worker
            .submit("closing the audio stream", move || {
                job.run();
                #[cfg(target_os = "ios")]
                crate::ios_audio::release();
                Done::Closed
            });
        if !sent {
            // The streams were handed to the job that was dropped with the
            // refusal: they are closed all the same.
            log::error!("cannot hand the close to the audio device's thread");
        }
        true
    }
}
