//! The controls' side of mapping scripts ([`fades_control::script`] holds
//! the host): a mapping with a script plays its input through it, here on
//! the interface thread, and what the script sends goes the way a
//! mapping's actions go. Its modifiers change its port's layer, its MIDI
//! goes to the output port of the same name, its timers are checked with
//! the controls' repeats, and a script that fails is turned off with a
//! message.

use std::time::Duration;

use eframe::egui;
use fades_control::script::{Cause, Context, Run, ScriptError, ScriptKey};
use fades_control::{Action, InputEvent, Mapping, Trigger};

use super::{Controls, KEYBOARD};

impl Controls {
    /// Milliseconds since the controls started: the scripts' clock.
    fn script_now(&self) -> u64 {
        let now = u64::try_from(self.script_clock.elapsed().as_millis()).unwrap_or(u64::MAX);
        #[cfg(test)]
        let now = now.saturating_add(self.script_skew_ms);
        now
    }

    /// Moves the scripts' clock on by `ms`, for the tests' timers.
    #[cfg(test)]
    pub fn skip_script_time(&mut self, ms: u64) {
        self.script_skew_ms += ms;
    }

    /// Runs the scripts of the mappings at `calls` for `source`'s events;
    /// returns the actions they send.
    pub(super) fn run_scripts(
        &mut self,
        source: &str,
        native: bool,
        calls: Vec<(usize, Cause)>,
    ) -> Vec<(Action, Trigger)> {
        let mut out = Vec::new();
        for (at, cause) in calls {
            let Some(m) = self.set.mappings.get(at).cloned() else {
                continue;
            };
            out.extend(self.run_script(&m, source, native, &cause));
        }
        out
    }

    fn run_script(
        &mut self,
        m: &Mapping,
        source: &str,
        native: bool,
        cause: &Cause,
    ) -> Vec<(Action, Trigger)> {
        let port = (!native && source != KEYBOARD).then_some(source);
        let modifiers = self
            .sources
            .get(source)
            .map_or_else(Default::default, |s| s.modifiers);
        let action = m.target(self.set.target_deck(m, self.shown.focus));
        let now_ms = self.script_now();
        let ctx = Context {
            port,
            modifiers,
            shown: &self.shown,
            now_ms,
        };
        let run = self.scripts.run(m, action, cause, &ctx);
        self.script_sources
            .insert(ScriptKey::of(m), (source.to_owned(), native));
        match run {
            Run::Done(done) => {
                if let Some(s) = self.sources.get_mut(source) {
                    for (modifier, value) in done.modifiers {
                        s.modifiers.0[modifier] = value;
                    }
                }
                for message in done.midi {
                    self.script_midi(source, &message);
                }
                for line in done.logs {
                    log::info!("script on {}: {line}", m.input);
                }
                for &(action, t) in &done.triggers {
                    if let Trigger::Set(v) = t {
                        self.set_since.push((action, v));
                    }
                }
                done.triggers
            }
            Run::Failed(e) => {
                let note = format!(
                    "{} {} ({}): {e}",
                    crate::i18n::tr("Script turned off:"),
                    m.input,
                    m.action.label()
                );
                log::warn!("{note}");
                crate::toast::warning(note.clone());
                self.message = Some(note);
                Vec::new()
            }
            Run::Off => Vec::new(),
        }
    }

    /// A script's MIDI message, to the output port named as the input it
    /// came from (the keyboard and native controllers have none).
    fn script_midi(&mut self, source: &str, message: &[u8]) {
        #[cfg(test)]
        self.script_midi_sent
            .push((source.to_owned(), message.to_vec()));
        if let Some(led) = self.leds.iter_mut().find(|l| l.port.name == source)
            && let Err(e) = led.port.send(message)
        {
            log::warn!("script MIDI to {source}: {e}");
        }
    }

    /// The scripts' timers due now: each script runs again; returns what
    /// they send. Asks for a frame when the next one falls due.
    pub(super) fn script_timers(&mut self, ctx: &egui::Context) -> Vec<(Action, Trigger)> {
        let mut out = Vec::new();
        for (key, name) in self.scripts.due(self.script_now()) {
            let Some(m) = self
                .set
                .mappings
                .iter()
                .find(|m| ScriptKey::of(m) == key)
                .cloned()
            else {
                continue;
            };
            let (source, native) = self
                .script_sources
                .get(&key)
                .cloned()
                .unwrap_or_else(|| (KEYBOARD.to_owned(), false));
            out.extend(self.run_script(&m, &source, native, &Cause::Timer(name)));
        }
        if let Some(next) = self.scripts.next_due() {
            let wait = next.saturating_sub(self.script_now());
            ctx.request_repaint_after(Duration::from_millis(wait));
        }
        out
    }

    /// The scripts of an event of the native controller `name`: its driver maps the
    /// plain mappings, the scripts run here.
    pub(super) fn native_scripts(
        &mut self,
        name: &str,
        source: &str,
        event: &InputEvent,
    ) -> Vec<(Action, Trigger)> {
        let calls: Vec<(usize, Cause)> = self
            .set
            .scripted(event, name, &self.shown)
            .into_iter()
            .map(|at| (at, Cause::Input(event.clone())))
            .collect();
        self.run_scripts(source, true, calls)
    }

    /// Whether `source` compiles as a script (empty: no script).
    pub fn check_script(&self, source: &str) -> Result<(), ScriptError> {
        self.scripts.check(source)
    }

    /// The error that turned the script of mapping `at` off, if one did.
    pub fn script_error(&self, at: usize) -> Option<&ScriptError> {
        self.set
            .mappings
            .get(at)
            .and_then(|m| self.scripts.error(m))
    }

    /// Gives mapping `at` the script `source` (empty: none), saved at
    /// once.
    pub fn set_script(&mut self, at: usize, source: &str) {
        self.edit_mapping(at, |m| {
            if m.script == source {
                return false;
            }
            source.clone_into(&mut m.script);
            true
        });
        self.scripts.retain(&self.set.mappings);
    }
}
