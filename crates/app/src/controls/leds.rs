use fades_control::deck_text::{self, DeckText, Screen};
use fades_control::feedback::Feedback;
use fades_control::output::{self, OutMapping};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use fades_control::modifier::Modifiers;
use fades_control::relative::Source;
use fades_control::{Action, MappingSet, midi, session};

use super::Controls;

pub(super) struct Led {
    pub(super) port: midi::Output,
    sent: output::Sender,
    keep_alive: session::KeepAlive,
    opened: Instant,
    text: Screen,
}

/// The modifiers output row `o` follows on `port`: its controller's.
fn held(
    set: &MappingSet,
    sources: &HashMap<String, Source>,
    o: &OutMapping,
    port: &str,
) -> Modifiers {
    sources
        .get(set.output_source(o, port))
        .map_or_default(|s| s.modifiers)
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
            text: Screen::default(),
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
        let quit = m.quit.clone();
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
                    for o in &outputs {
                        let source = self.set.output_source(o, &led.port.name);
                        if let Some(s) = self.sources.get_mut(source) {
                            s.modifiers = Modifiers::default();
                        }
                    }
                }
                if led.keep_alive.due(now)
                    && let Err(e) = led.port.send(message)
                {
                    log::warn!("MIDI output {}: {e}", led.port.name);
                }
            }
            led.sent.blink = output::blink_lit(now.saturating_duration_since(led.opened));
            let held = |o: &OutMapping| held(&self.set, &self.sources, o, &led.port.name);
            for message in led.sent.update_each(&outputs, feedback, &held, &lit, false) {
                if let Err(e) = led.port.send(&message) {
                    log::warn!("LED output {}: {e}", led.port.name);
                    break;
                }
            }
        }
    }

    /// Whether a controller plugged in shows the decks' names and times.
    pub fn wants_deck_text(&self) -> bool {
        self.leds.iter().any(|l| {
            self.port_messages(&l.port.name)
                .is_some_and(|m| m.deck_text)
        })
    }

    pub fn show_deck_text(&mut self, decks: &[DeckText; deck_text::DECKS]) {
        let now = Instant::now();
        for led in &mut self.leds {
            let shows = |m: &session::PortMessages| m.port == led.port.name && m.deck_text;
            if !self.set.port_messages.iter().any(shows) {
                continue;
            }
            for message in led.text.update(decks, now) {
                if let Err(e) = led.port.send(&message) {
                    log::warn!("MIDI output {}: {e}", led.port.name);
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
            led.text = Screen::default();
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

#[cfg(test)]
mod tests {
    use super::*;
    use fades_control::device::{Device, Kind};
    use fades_control::modifier::Condition;
    use fades_control::{Input, InputEvent, Interaction, Mapping, MidiKind};

    const OUT: &str = "Unit 1 Output";

    fn note(number: u8) -> Input {
        Input::Midi {
            channel: 0,
            kind: MidiKind::Note,
            number,
        }
    }

    fn unit(id: u32, in_port: &str) -> Device {
        Device {
            id,
            name: format!("Unit {id}"),
            preset: None,
            kind: Kind::Midi,
            in_port: Some(in_port.into()),
            out_port: Some(OUT.into()),
            target: None,
            comment: String::new(),
        }
    }

    /// Note 1 of each controller sets its modifier 1; its light `light`
    /// shows the modifier, `light + 1` is lit only while it is held.
    fn setup(devices: &[Device]) -> Controls {
        let mut set = MappingSet {
            devices: devices.to_vec(),
            ..MappingSet::default()
        };
        let modifier = Action::Modifier { index: 0 };
        for d in devices {
            let mut shift = Mapping::new(note(1), modifier, Interaction::Hold);
            shift.port.clone_from(&d.in_port);
            shift.device = Some(d.id);
            set.mappings.push(shift);
            let light = 10 * u8::try_from(d.id).unwrap();
            let mut shown = OutMapping::new(note(light), modifier);
            shown.range = Some((7.0, 7.0));
            let mut layer = OutMapping::new(note(light + 1), Action::Snap);
            layer.conditions = vec![Condition {
                modifier: 0,
                value: 7,
            }];
            for mut o in [shown, layer] {
                o.port = Some(OUT.into());
                o.device = Some(d.id);
                set.outputs.push(o);
            }
        }
        Controls::detached_with(set)
    }

    fn press(c: &mut Controls, port: &str, down: bool) {
        c.map(
            port,
            &InputEvent {
                input: note(1),
                value: f32::from(u8::from(down)),
                raw: if down { 127 } else { 0 },
                pressed: Some(down),
            },
        );
    }

    fn lights(c: &Controls, sent: &mut output::Sender) -> Vec<[u8; 3]> {
        let feedback = Feedback {
            snap: true,
            ..Feedback::default()
        };
        let held = |o: &OutMapping| held(&c.set, &c.sources, o, OUT);
        sent.update_each(&c.set.outputs, &feedback, &held, &[], false)
    }

    #[test]
    fn modifiers_reach_the_lights_of_a_controller_with_two_port_names() {
        for in_port in ["Unit 1 Input", OUT] {
            let mut c = setup(&[unit(1, in_port)]);
            let mut sent = output::Sender::default();
            assert_eq!(lights(&c, &mut sent), [[0x90, 10, 0]], "{in_port}");
            press(&mut c, in_port, true);
            assert_eq!(
                lights(&c, &mut sent),
                [[0x90, 10, 127], [0x90, 11, 127]],
                "{in_port}"
            );
            press(&mut c, in_port, false);
            assert_eq!(lights(&c, &mut sent), [[0x90, 10, 0]], "{in_port}");
        }
    }

    #[test]
    fn two_controllers_on_one_out_port_keep_their_own_modifiers() {
        let mut c = setup(&[unit(1, "Unit 1 Input"), unit(2, "Unit 2 Input")]);
        let mut sent = output::Sender::default();
        lights(&c, &mut sent);
        press(&mut c, "Unit 2 Input", true);
        assert_eq!(lights(&c, &mut sent), [[0x90, 20, 127], [0x90, 21, 127]]);
    }
}
