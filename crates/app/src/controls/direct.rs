//! The controllers' direct path (Fades-Plus `docs/controls/direct-path.md`):
//! a router thread between the controllers' reader threads and the
//! interface sends the mixer's continuous controls straight to the engine,
//! so they never wait for an interface frame.
//!
//! The interface stays the one place that maps: it learns a route only
//! from an event it carried out itself (one plain row, one value, the same
//! commands the route would send), checks every event the router sent, and
//! re-checks a controller's routes after any of its buttons. The router
//! reuses the control crate's `trigger` and the mixer's `DirectTarget`.

use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fades_control::{Action, Input, InputEvent, Interaction, Mapping, MappingSet, Trigger};
use fades_engine::{Command, CommandSender};

use crate::mixer_view::{DirectCommand, DirectTarget};

/// What the router did with an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Routed {
    /// Left to the interface; what the router holds back until the
    /// interface has carried it out and flushed.
    Ui(Held),
    /// Sent to the engine already, as these commands.
    Direct(Vec<DirectCommand>),
}

/// What an event left to the interface holds back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// Nothing (an event that did not come through the router).
    Nothing,
    /// Every route of its controller: a button, which may change what the
    /// other controls do (a shift, a deck layer).
    Source,
    /// Its own control's route: a newer value must not land first.
    Input,
}

/// A control the router sends straight to the engine.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub source: String,
    pub input: Input,
    /// The one row that maps it: the router reads its value with it.
    pub mapping: Mapping,
    pub action: Action,
    pub target: DirectTarget,
}

#[derive(Debug, Default)]
struct Hub {
    routes: Vec<Route>,
    /// Inputs mapped to a modifier: they change a controller's layers.
    layer_inputs: Vec<Input>,
    held_sources: Vec<(String, u32)>,
    held_inputs: Vec<((String, Input), u32)>,
    sender: Option<CommandSender>,
}

fn count<K: PartialEq>(list: &mut Vec<(K, u32)>, key: K, up: bool) {
    match list.iter_mut().position(|(k, _)| *k == key) {
        Some(i) if up => list[i].1 += 1,
        Some(i) => {
            list[i].1 = list[i].1.saturating_sub(1);
            if list[i].1 == 0 {
                list.swap_remove(i);
            }
        }
        None if up => list.push((key, 1)),
        None => {}
    }
}

/// The router's side, shared with the interface.
#[derive(Debug, Clone, Default)]
pub struct Router(Arc<Mutex<Hub>>);

impl Router {
    fn hub(&self) -> MutexGuard<'_, Hub> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends `event` straight to the engine when it has a route and
    /// nothing older of its controller waits on the interface; otherwise
    /// leaves it to the interface and holds back what it may change.
    pub fn route(&self, source: &str, event: &InputEvent) -> Routed {
        let mut hub = self.hub();
        let layers = event.pressed.is_some() || hub.layer_inputs.contains(&event.input);
        if !layers && let Some(commands) = hub.send_direct(source, event) {
            return Routed::Direct(commands);
        }
        if layers {
            count(&mut hub.held_sources, source.to_owned(), true);
            Routed::Ui(Held::Source)
        } else {
            let key = (source.to_owned(), event.input.clone());
            count(&mut hub.held_inputs, key, true);
            Routed::Ui(Held::Input)
        }
    }

    /// Runs the router: events from the controllers' threads in `raw`,
    /// passed on to the interface in `out` (woken by `wake`) once routed.
    pub fn spawn(
        &self,
        raw: Receiver<(String, InputEvent)>,
        out: Sender<(String, InputEvent, Routed)>,
        wake: Box<dyn Fn() + Send>,
    ) {
        let router = self.clone();
        let started = std::thread::Builder::new()
            .name("controls router".into())
            .spawn(move || {
                while let Ok((source, event)) = raw.recv() {
                    let routed = router.route(&source, &event);
                    if out.send((source, event, routed)).is_err() {
                        return;
                    }
                    wake();
                }
            });
        if let Err(e) = started {
            log::warn!("controls: the direct path cannot start: {e}");
        }
    }
}

impl Hub {
    fn held(&self, source: &str, input: &Input) -> bool {
        self.held_sources.iter().any(|(s, _)| s == source)
            || self
                .held_inputs
                .iter()
                .any(|((s, i), _)| s == source && i == input)
    }

    fn send_direct(&self, source: &str, event: &InputEvent) -> Option<Vec<DirectCommand>> {
        if self.held(source, &event.input) {
            return None;
        }
        let sender = self.sender.as_ref()?;
        let route = self
            .routes
            .iter()
            .find(|r| r.source == source && r.input == event.input)?;
        let Some(Trigger::Set(v)) = fades_control::trigger(&route.mapping, event) else {
            return None;
        };
        let commands = route.target.commands(v);
        // A controller's move: the User's.
        sender
            .send_all_from(
                fades_engine::journal::Origin::Gesture,
                commands.iter().map(|c| c.command()).collect(),
            )
            .then_some(commands)
    }
}

/// A route the interface learned, with the row it came from.
#[derive(Debug, Clone)]
struct Learned {
    route: Route,
    row: usize,
}

/// The interface's side of the direct path.
#[derive(Debug, Default)]
pub struct Direct {
    pub router: Router,
    learned: Vec<Learned>,
    /// The number of mapping rows the routes were learned on.
    rows: usize,
    /// Events carried out since the last flush that hold something back.
    done: Vec<(String, InputEvent, Held)>,
    /// Routes the interface no longer stands behind.
    forgotten: Vec<(String, Input)>,
    /// Whether a route was learned or forgotten since the last publish.
    changed: bool,
    /// Whether the app changed what some controls do (see
    /// [`Self::recheck`]).
    recheck: bool,
}

/// What a target lookup gives: the mixer's direct target for an action
/// now, `None` when the interface must carry it out.
pub type Targets<'a> = &'a dyn Fn(Action) -> Option<DirectTarget>;

/// What an input of a controller maps to now, on a copy of the
/// controller's state (`Controls::peek`).
pub type Peek<'a> = &'a dyn Fn(&str, &InputEvent) -> Vec<(Action, Trigger)>;

impl Direct {
    /// An event carried out by the interface: checks what the router sent
    /// for it against what the interface sent (`produced`), and learns a
    /// route from it. Returns whether `produced` was sent already (the
    /// caller drops it).
    #[allow(clippy::too_many_arguments)]
    pub fn carried_out(
        &mut self,
        set: &MappingSet,
        source: &str,
        event: &InputEvent,
        routed: &Routed,
        triggers: &[(Action, Trigger)],
        produced: &[Command],
        targets: Targets,
    ) -> bool {
        let produced: Option<Vec<DirectCommand>> = produced.iter().map(DirectCommand::of).collect();
        match routed {
            Routed::Direct(sent) => {
                let same = produced.as_ref() == Some(sent);
                if !same {
                    log::info!("controls: {source} {:?} left the direct path", event.input);
                    self.forget(source, &event.input);
                }
                same
            }
            Routed::Ui(held) => {
                if *held != Held::Nothing {
                    self.done.push((source.to_owned(), event.clone(), *held));
                }
                if let Some(produced) = produced {
                    self.learn(set, source, event, triggers, &produced, targets);
                }
                false
            }
        }
    }

    /// The app changed what some controls do without a button of theirs (a
    /// channel's knobs went to its stems): the next flush checks every
    /// route again.
    pub fn recheck(&mut self) {
        self.recheck = true;
    }

    fn forget(&mut self, source: &str, input: &Input) {
        let before = self.learned.len();
        self.learned
            .retain(|l| !(l.route.source == source && &l.route.input == input));
        self.changed |= self.learned.len() != before;
        self.forgotten.push((source.to_owned(), input.clone()));
    }

    fn learn(
        &mut self,
        set: &MappingSet,
        source: &str,
        event: &InputEvent,
        triggers: &[(Action, Trigger)],
        produced: &[DirectCommand],
        targets: Targets,
    ) {
        let [(action, Trigger::Set(v))] = *triggers else {
            return;
        };
        if event.pressed.is_some() {
            return;
        }
        let Some(target) = targets(action) else {
            return;
        };
        if target.commands(v) != produced {
            return;
        }
        let Some(row) = plain_row(set, source, &event.input, action) else {
            return;
        };
        let mapping = &set.mappings[row];
        if fades_control::trigger(mapping, event) != Some(Trigger::Set(v)) {
            return;
        }
        if self.learned.is_empty() {
            self.rows = set.mappings.len();
        } else if self.rows != set.mappings.len() {
            return;
        }
        self.learned
            .retain(|l| !(l.route.source == source && l.route.input == event.input));
        self.learned.push(Learned {
            route: Route {
                source: source.to_owned(),
                input: event.input.clone(),
                mapping: mapping.clone(),
                action,
                target,
            },
            row,
        });
        self.changed = true;
    }

    /// Before a flush: takes away the routes whose control now sends
    /// otherwise (a lock, a cut, another effect) or that the interface
    /// forgot, so none of them lands after what the flush sends.
    pub fn before_flush(&mut self, on: bool, targets: Targets) {
        let mut hub = self.router.hub();
        let forgotten = std::mem::take(&mut self.forgotten);
        hub.routes.retain(|r| {
            on && targets(r.action) == Some(r.target)
                && !forgotten
                    .iter()
                    .any(|(s, i)| *s == r.source && *i == r.input)
        });
    }

    /// After a flush: checks the routes again (`peek` maps an input on a
    /// copy of its controller's state), publishes them, and lets go of the
    /// events the flush carried out.
    pub fn after_flush(
        &mut self,
        set: &MappingSet,
        on: bool,
        sender: Option<CommandSender>,
        targets: Targets,
        peek: Peek,
    ) {
        if !on || (!self.learned.is_empty() && self.rows != set.mappings.len()) {
            self.changed |= !self.learned.is_empty();
            self.learned.clear();
        }
        let done = std::mem::take(&mut self.done);
        let mut layers_moved: Vec<&str> = Vec::new();
        for (source, _, held) in &done {
            if *held == Held::Source && !layers_moved.contains(&source.as_str()) {
                layers_moved.push(source);
            }
        }
        let all = std::mem::take(&mut self.recheck);
        let before = self.learned.len();
        self.learned.retain(|l| {
            let r = &l.route;
            set.mappings.get(l.row) == Some(&r.mapping)
                && (!(all || layers_moved.contains(&r.source.as_str())) || maps_alone(r, peek))
        });
        self.changed |= self.learned.len() != before;
        let mut hub = self.router.hub();
        match (&hub.sender, sender) {
            (Some(old), Some(new)) if old.same_queue(&new) => {}
            (_, new) => hub.sender = new,
        }
        if self.changed {
            hub.layer_inputs = layer_inputs(set);
            self.changed = false;
        }
        hub.routes = self
            .learned
            .iter()
            .filter_map(|l| {
                let target = targets(l.route.action)?;
                Some(Route {
                    target,
                    ..l.route.clone()
                })
            })
            .collect();
        for (source, event, held) in done {
            match held {
                Held::Source => count(&mut hub.held_sources, source, false),
                Held::Input => count(&mut hub.held_inputs, (source, event.input), false),
                Held::Nothing => {}
            }
        }
    }
}

/// The one row that maps `input` of `source`, when it is a plain absolute row on
/// `action`: no script, no soft takeover, no layer or state gate, not the
/// focused deck's, no other row on the same input.
fn plain_row(set: &MappingSet, source: &str, input: &Input, action: Action) -> Option<usize> {
    let native = fades_control::kontrol::named_by_source(source);
    let mut rows = set
        .mappings
        .iter()
        .enumerate()
        .filter(|(_, m)| &m.input == input && m.is_for(native));
    let (row, m) = rows.next()?;
    let plain = rows.next().is_none()
        && m.action == action
        && m.interaction == Interaction::Direct
        && m.script.is_empty()
        && !m.soft_takeover
        && !m.focus
        && m.gate.is_empty();
    plain.then_some(row)
}

/// Whether `route`'s input still maps to its action alone, with the value
/// its row gives, on the controller's state as it is now.
fn maps_alone(route: &Route, peek: Peek) -> bool {
    let probe = InputEvent {
        input: route.input.clone(),
        value: 0.5,
        raw: 64,
        pressed: None,
    };
    let Some(expected) = fades_control::trigger(&route.mapping, &probe) else {
        return false;
    };
    peek(&route.source, &probe) == [(route.action, expected)]
}

fn layer_inputs(set: &MappingSet) -> Vec<Input> {
    set.mappings
        .iter()
        .filter(|m| matches!(m.action, Action::Modifier { .. }))
        .map(|m| m.input.clone())
        .collect()
}
