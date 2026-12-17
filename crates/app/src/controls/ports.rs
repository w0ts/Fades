//! The system's MIDI ports: listed, opened and closed on a worker. Each of
//! those calls can wait for seconds while a device is plugged in or out, so
//! the screen never makes one. What is to be open is the mapping set's
//! `midi_inputs` and `midi_outputs`; the rest of the controls only ask for a
//! look (`ask_ports`).

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use eframe::egui;
use fades_control::{InputEvent, midi};

use super::Controls;

/// How often the ports are listed again.
const PORT_CHECK: Duration = Duration::from_secs(2);

/// The MIDI ports of the system.
#[derive(Debug, Default)]
pub(super) struct SystemPorts {
    pub(super) inputs: Vec<String>,
    pub(super) outputs: Vec<String>,
}

impl SystemPorts {
    /// Asks the system: can take seconds while a device is waking up.
    fn list() -> Self {
        Self {
            inputs: crate::device_scan::timed("the MIDI inputs", midi::input_ports),
            outputs: crate::device_scan::timed("the MIDI outputs", midi::output_ports),
        }
    }
}

/// What the worker brought back.
#[derive(Debug)]
pub(super) enum Answer {
    Listed(SystemPorts),
    Opened(Opened),
}

/// The ports opened, or why not, by name.
#[derive(Debug, Default)]
pub(super) struct Opened {
    inputs: Vec<(String, Result<midi::Port, String>)>,
    outputs: Vec<(String, Result<midi::Output, String>)>,
}

/// Ports let go of, for the worker to close.
#[derive(Debug, Default)]
struct Retired {
    inputs: Vec<midi::Port>,
    outputs: Vec<midi::Output>,
}

impl Retired {
    fn is_empty(&self) -> bool {
        self.inputs.is_empty() && self.outputs.is_empty()
    }
}

/// The ports' worker and what waits for it.
#[derive(Debug)]
pub(super) struct PortWork {
    worker: crate::audio_watch::Worker<Answer>,
    /// When the ports were last listed; `None`: not yet.
    checked: Option<Instant>,
    /// A port may have to be opened: looked at once the worker is free.
    asked: bool,
    retired: Retired,
}

impl Default for PortWork {
    fn default() -> Self {
        Self {
            worker: crate::audio_watch::Worker::new("midi-controls"),
            checked: None,
            asked: false,
            retired: Retired::default(),
        }
    }
}

/// The ports to open and the ones gone.
pub(super) fn port_changes(
    wanted: &[String],
    open: &[String],
    available: &[String],
) -> (Vec<String>, Vec<String>) {
    let add = wanted
        .iter()
        .filter(|n| available.contains(n) && !open.contains(n))
        .cloned()
        .collect();
    let gone = open
        .iter()
        .filter(|n| !available.contains(n))
        .cloned()
        .collect();
    (add, gone)
}

impl Controls {
    /// The ports the set wants may have changed: the missing ones are opened
    /// as soon as the worker is free.
    pub(super) fn ask_ports(&mut self) {
        self.port_work.asked = true;
    }

    fn open_inputs(&self) -> Vec<String> {
        self.ports.iter().map(|p| p.name.clone()).collect()
    }

    fn open_outputs(&self) -> Vec<String> {
        self.leds.iter().map(|l| l.port.name.clone()).collect()
    }

    /// The inputs and outputs that are wanted, there, and not open yet.
    fn missing_ports(&self) -> (Vec<String>, Vec<String>) {
        let (inputs, _) = port_changes(
            &self.set.midi_inputs,
            &self.open_inputs(),
            &self.input_ports(),
        );
        let (outputs, _) = port_changes(
            &self.set.midi_outputs,
            &self.open_outputs(),
            &self.output_ports(),
        );
        (inputs, outputs)
    }

    /// Lets go of the inputs `keep` refuses.
    pub(super) fn retire_inputs(&mut self, keep: impl Fn(&str) -> bool) {
        let gone = self.ports.extract_if(.., |p| !keep(&p.name));
        self.port_work.retired.inputs.extend(gone);
    }

    /// Lets go of the outputs `keep` refuses.
    pub(super) fn retire_outputs(&mut self, keep: impl Fn(&str) -> bool) {
        let gone = self.leds.extract_if(.., |l| !keep(&l.port.name));
        self.port_work.retired.outputs.extend(gone.map(|l| l.port));
    }

    /// Lets go of one output, taken out of the lights already.
    pub(super) fn retire_output(&mut self, port: midi::Output) {
        self.port_work.retired.outputs.push(port);
    }

    /// Every frame, and while the window is hidden: takes what the worker
    /// brought back, then gives it the next thing to do.
    pub(crate) fn watch_ports(&mut self, ctx: &egui::Context) {
        if !self.system_midi || crate::memory::flags().no_midi_scan {
            return;
        }
        match self.port_work.worker.poll() {
            Some(Answer::Listed(ports)) => self.take_ports(ports),
            Some(Answer::Opened(opened)) => self.take_opened(opened),
            None => {}
        }
        ctx.request_repaint_after(PORT_CHECK);
        if self.port_work.worker.busy() || self.change_ports(ctx) {
            return;
        }
        if self
            .port_work
            .checked
            .is_some_and(|at| at.elapsed() < PORT_CHECK)
        {
            return;
        }
        self.port_work.checked = Some(Instant::now());
        let wake = ctx.clone();
        self.port_work
            .worker
            .submit("listing the MIDI ports", move || {
                let ports = SystemPorts::list();
                wake.request_repaint();
                Answer::Listed(ports)
            });
    }

    /// Hands the ports to close and to open to the (free) worker. Whether
    /// there were any.
    fn change_ports(&mut self, ctx: &egui::Context) -> bool {
        let (inputs, outputs) = if std::mem::take(&mut self.port_work.asked) {
            self.missing_ports()
        } else {
            Default::default()
        };
        if inputs.is_empty() && outputs.is_empty() && self.port_work.retired.is_empty() {
            return false;
        }
        let retired = std::mem::take(&mut self.port_work.retired);
        let inputs: Vec<_> = inputs
            .into_iter()
            .map(|name| (name, self.clock.as_ref().map(|handlers| handlers())))
            .collect();
        let (events, wake) = (self.tx.clone(), ctx.clone());
        self.port_work
            .worker
            .submit("opening or closing MIDI ports", move || {
                // Closed first: one of them may be opened again here.
                drop(retired);
                let opened = Opened {
                    inputs: inputs
                        .into_iter()
                        .map(|(name, clock)| open_input(name, &events, &wake, clock))
                        .collect(),
                    outputs: outputs
                        .into_iter()
                        .map(|name| {
                            let port = midi::Output::open(&name);
                            (name, port)
                        })
                        .collect(),
                };
                wake.request_repaint();
                Answer::Opened(opened)
            })
    }

    /// The MIDI ports listed afresh: lets go of the ones gone and asks for
    /// the ones plugged in.
    pub(super) fn take_ports(&mut self, ports: SystemPorts) {
        self.system_ports = ports;
        let available = self.input_ports();
        let appeared: Vec<String> = available
            .iter()
            .filter(|p| !self.seen_inputs.contains(p))
            .cloned()
            .collect();
        self.seen_inputs.clone_from(&available);
        self.recognize(&appeared);
        self.retire_inputs(|name| available.iter().any(|p| p == name));
        let outputs = self.output_ports();
        self.retire_outputs(|name| outputs.iter().any(|p| p == name));
        self.ask_ports();
    }

    /// The ports the worker opened: kept when still wanted, closed
    /// otherwise.
    fn take_opened(&mut self, opened: Opened) {
        for (name, port) in opened.inputs {
            match port {
                Ok(port) if wanted(&self.set.midi_inputs, &self.open_inputs(), &name) => {
                    self.ports.push(port);
                }
                Ok(port) => self.port_work.retired.inputs.push(port),
                Err(e) => self.message = Some(e),
            }
        }
        for (name, port) in opened.outputs {
            match port {
                Ok(port) if wanted(&self.set.midi_outputs, &self.open_outputs(), &name) => {
                    self.start_output(port);
                }
                Ok(port) => self.port_work.retired.outputs.push(port),
                Err(e) => self.message = Some(e),
            }
        }
    }
}

/// Whether a port just opened is still wanted, and not open already.
fn wanted(set: &[String], open: &[String], name: &str) -> bool {
    set.iter().any(|p| p == name) && !open.iter().any(|p| p == name)
}

fn open_input(
    name: String,
    events: &Sender<(String, InputEvent)>,
    wake: &egui::Context,
    clock: Option<midi::ClockHandler>,
) -> (String, Result<midi::Port, String>) {
    let wake = wake.clone();
    let port = midi::Port::open(&name, events.clone(), move || wake.request_repaint(), clock);
    (name, port)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|&p| p.to_owned()).collect()
    }

    #[test]
    fn the_ports_are_those_last_listed_and_the_system_is_not_asked_meanwhile() {
        let mut c = Controls::detached();
        assert!(c.input_ports().is_empty() && c.output_ports().is_empty());
        let listed = |inputs: &[&str]| SystemPorts {
            inputs: names(inputs),
            outputs: names(&["Out"]),
        };
        c.take_ports(listed(&["No such input"]));
        assert_eq!(c.input_ports(), ["No such input"]);
        assert_eq!(c.output_ports(), ["Out"]);
        assert_eq!(c.seen_inputs, ["No such input"]);
        c.take_ports(listed(&[]));
        assert!(c.input_ports().is_empty() && c.seen_inputs.is_empty());
    }

    #[test]
    fn a_listing_asks_for_the_wanted_ports_and_opens_none_itself() {
        let mut c = Controls::detached();
        c.set.midi_inputs = names(&["Keys", "Unplugged"]);
        c.set.midi_outputs = names(&["Lights"]);
        c.take_ports(SystemPorts {
            inputs: names(&["Keys", "Other"]),
            outputs: names(&["Lights"]),
        });
        assert!(c.port_work.asked, "left to the worker");
        assert!(c.ports.is_empty() && c.leds.is_empty() && c.message.is_none());
        assert_eq!(c.missing_ports(), (names(&["Keys"]), names(&["Lights"])));
    }

    #[test]
    fn a_port_that_cannot_open_is_told_and_asked_for_at_the_next_listing_only() {
        let mut c = Controls::detached();
        c.set.midi_inputs = names(&["Keys"]);
        c.take_opened(Opened {
            inputs: vec![("Keys".to_owned(), Err("the port is in use".to_owned()))],
            outputs: Vec::new(),
        });
        assert_eq!(c.message.as_deref(), Some("the port is in use"));
        assert!(!c.port_work.asked, "no loop of tries");
    }

    #[test]
    fn a_port_opened_too_late_is_not_wanted() {
        let set = names(&["Keys"]);
        assert!(wanted(&set, &[], "Keys"));
        assert!(!wanted(&set, &set, "Keys"), "open already");
        assert!(!wanted(&[], &[], "Keys"), "removed meanwhile");
    }

    #[test]
    fn plugged_and_unplugged_ports() {
        let (add, gone) = port_changes(
            &names(&["X1", "MPK"]),
            &names(&["MPK"]),
            &names(&["X1", "MPK"]),
        );
        assert_eq!((add, gone), (names(&["X1"]), Vec::new()));
    }
}
