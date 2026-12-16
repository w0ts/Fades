//! The app's side of the controllers' direct path (`controls::direct`):
//! each controller event carried out and checked against what the router
//! sent, and the flush that keeps the routes in order with it.

use fades_control::{Action, InputEvent};
use fades_engine::EngineState;

use crate::App;
use crate::controls::direct::Routed;
use crate::features::Features;
use crate::mixer_view::{DirectTarget, MixerView};

/// What a controller's value on an action sends straight to the engine
/// now, when the direct path may send it.
fn targets<'a>(
    mixer: &'a MixerView,
    features: &'a Features,
) -> impl Fn(Action) -> Option<DirectTarget> + 'a {
    move |a| {
        if features.allows(&a) {
            mixer.direct_target(a)
        } else {
            None
        }
    }
}

impl App {
    /// Carries out one controller event: learn mode takes it first;
    /// otherwise it is mapped and its actions carried out, and what that
    /// sends is checked against what the router sent already.
    pub(crate) fn carry_out(
        &mut self,
        source: &str,
        event: &InputEvent,
        routed: &Routed,
        state: &EngineState,
    ) {
        let Some(controls) = &mut self.controls else {
            return;
        };
        let learning =
            controls.learn_on_screen(source, event) || controls.learn_from(source, event);
        let triggers = if learning {
            Vec::new()
        } else {
            controls.map(source, event)
        };
        let mark = self.outbox.len();
        self.gestures.begin(mark);
        for &(action, trigger) in &triggers {
            if source == crate::controls::KEYBOARD
                && action == Action::RecordStop
                && trigger == fades_control::Trigger::Press
                && self.settings.features.allows(&action)
            {
                self.request_recording_toggle();
                continue;
            }
            self.execute(action, trigger, state);
        }
        self.gestures.end(self.outbox.len());
        let targets = targets(&self.mixer, &self.settings.features);
        let Some(controls) = &mut self.controls else {
            return;
        };
        let sent = controls.direct.carried_out(
            &controls.set,
            source,
            event,
            routed,
            &triggers,
            &self.outbox[mark..],
            &targets,
        );
        if sent {
            self.outbox.truncate(mark);
            self.gestures.truncate(mark);
        }
    }

    /// Sends what waits in the outbox, in order with the direct path: the
    /// routes that now send otherwise go first, the ones learned since and
    /// the events held back are let go after.
    pub(crate) fn flush_with_controls(&mut self) {
        let on = self
            .controls
            .as_ref()
            .is_some_and(crate::controls::Controls::direct_allowed);
        if let Some(controls) = &mut self.controls {
            let targets = targets(&self.mixer, &self.settings.features);
            controls.direct.before_flush(on, &targets);
        }
        self.flush();
        let sender = self
            .engine
            .as_mut()
            .ok()
            .map(|e| e.controller().command_sender());
        if let Some(controls) = &mut self.controls {
            let targets = targets(&self.mixer, &self.settings.features);
            let mut direct = std::mem::take(&mut controls.direct);
            let controls = &*controls;
            let peek = |source: &str, event: &InputEvent| controls.peek(source, event);
            direct.after_flush(&controls.set, on, sender, &targets, &peek);
            if let Some(controls) = &mut self.controls {
                controls.direct = direct;
            }
        }
        self.follow_audio_use();
    }
}
