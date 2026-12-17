use fades_control::feedback::Feedback;
use fades_control::output::{self, OutMapping};
use std::time::{Duration, Instant};

use fades_control::modifier::Modifiers;
use fades_control::{Action, midi, session};

use super::Controls;

pub(super) struct Led {
    pub(super) port: midi::Output,
    sent: output::Sender,
    keep_alive: session::KeepAlive,
    opened: Instant,
}

impl Controls {
    fn port_messages(&self, name: &str) -> Option<&session::PortMessages> {
        self.set.port_messages.iter().find(|m| m.port == name)
    }

    /// Takes a port just opened into use: its first messages, then the
    /// lights.
    pub(super) fn start_output(&mut self, mut port: midi::Output) {
        for message in self
            .port_messages(&port.name)
            .map_or_default(|m| m.on_connect())
        {
            if let Err(e) = port.send(message) {
                log::warn!("MIDI output {}: {e}", port.name);
            }
        }
        self.leds.push(Led {
            port,
            sent: output::Sender::default(),
            keep_alive: session::KeepAlive::new(Instant::now()),
            opened: Instant::now(),
        });
        self.resend_leds();
    }

    fn close_output(&self, led: &mut Led) {
        let Some(m) = self.port_messages(&led.port.name) else {
            return;
        };
        let name = led.port.name.clone();
        let clear: Vec<Vec<u8>> = self
            .set
            .outputs
            .iter()
            .filter(|o| m.clear_leds && fades_control::on_port(o.port.as_deref(), Some(&name)))
            .filter_map(|o| output::message(&o.output, 0))
            .map(|c| c.to_vec())
            .collect();
        let quit = (!m.quit.is_empty()).then(|| m.quit.clone());
        for message in clear.into_iter().chain(quit) {
            if let Err(e) = led.port.send(&message) {
                log::warn!("MIDI output {}: {e}", led.port.name);
                break;
            }
        }
    }

    pub(super) fn close_outputs(&mut self) {
        let mut leds = std::mem::take(&mut self.leds);
        for led in &mut leds {
            self.close_output(led);
        }
    }

    pub(super) fn keep_alive_due(&self) -> Option<Duration> {
        let now = Instant::now();
        self.leds
            .iter()
            .filter(|l| {
                self.port_messages(&l.port.name)
                    .is_some_and(|m| !m.keep_alive.is_empty())
            })
            .map(|l| l.keep_alive.next(now))
            .min()
    }

    pub(super) fn send_leds(&mut self, feedback: &Feedback) {
        let now = Instant::now();
        let lit = self.pulses.lit(now);
        for led in &mut self.leds {
            let keep_alive = self
                .set
                .port_messages
                .iter()
                .find(|m| m.port == led.port.name)
                .map(|m| m.keep_alive.as_slice())
                .filter(|m| !m.is_empty());
            let mut modifiers = self
                .sources
                .get(&led.port.name)
                .map_or_default(|s| s.modifiers);
            let outputs: Vec<OutMapping> = self
                .set
                .outputs
                .iter()
                .filter(|o| fades_control::on_port(o.port.as_deref(), Some(&led.port.name)))
                .map(|o| {
                    let mut o = o.clone();
                    if o.focus {
                        o.action = o
                            .action
                            .on_deck(self.set.output_target_deck(&o, feedback.focus));
                        o.focus = false;
                    }
                    o
                })
                .collect();
            if let Some(message) = keep_alive {
                if led.keep_alive.lapsed(now) {
                    led.sent.reset();
                    if let Some(s) = self.sources.get_mut(&led.port.name) {
                        s.modifiers = Modifiers::default();
                    }
                    modifiers = Modifiers::default();
                }
                if led.keep_alive.due(now)
                    && let Err(e) = led.port.send(message)
                {
                    log::warn!("MIDI output {}: {e}", led.port.name);
                }
            }
            led.sent.blink = output::blink_lit(now.saturating_duration_since(led.opened));
            for message in led.sent.update(&outputs, feedback, &modifiers, &lit, false) {
                if let Err(e) = led.port.send(&message) {
                    log::warn!("LED output {}: {e}", led.port.name);
                    break;
                }
            }
        }
    }

    pub fn fired(&mut self, action: Action) {
        if output::pulses(action) {
            self.pulses.fire(action, Instant::now());
        }
    }

    pub fn output_due(&self) -> Option<Duration> {
        let now = Instant::now();
        let pulse = self.pulses.next_change(now);
        let blink = self
            .set
            .outputs
            .iter()
            .any(|o| o.blink)
            .then(|| {
                self.leds
                    .iter()
                    .map(|l| output::next_blink(now.saturating_duration_since(l.opened)))
                    .min()
            })
            .flatten();
        [pulse, blink, self.keep_alive_due()]
            .into_iter()
            .flatten()
            .min()
    }

    pub(super) fn resend_leds(&mut self) {
        for led in &mut self.leds {
            led.sent.reset();
        }
    }

    pub(super) fn import_outputs(&mut self, outputs: Vec<OutMapping>, port: &str) {
        if outputs.is_empty() {
            return;
        }
        for o in outputs {
            self.set
                .outputs
                .retain(|m| !(m.output == o.output && m.action == o.action));
            self.set.outputs.push(o);
        }
        if !port.is_empty()
            && !self.set.midi_outputs.iter().any(|n| n == port)
            && self.output_ports().iter().any(|n| n == port)
        {
            self.set.midi_outputs.push(port.to_owned());
            self.ask_ports();
        }
        self.resend_leds();
    }

    pub(super) fn close_output_named(&mut self, name: &str) {
        if let Some(i) = self.leds.iter().position(|l| l.port.name == name) {
            let mut led = self.leds.remove(i);
            self.close_output(&mut led);
            self.retire_output(led.port);
        }
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        self.close_outputs();
    }
}
