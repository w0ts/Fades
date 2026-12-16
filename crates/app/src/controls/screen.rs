//! Learn mode's side of the controls: the learn started from a control on
//! screen ([`fades_control::screen_learn`] holds its rules), what drives a
//! control, and the edits of its mapping panel. Every change is saved at
//! once, like the Controller Manager's.

use fades_control::device::Kind;
use fades_control::relative::Source;
use fades_control::screen_learn::{self, ModifierPick, Session};
use fades_control::table::Owner;
use fades_control::{Action, Input, InputEvent, Mapping};

use super::{Controls, KEYBOARD};

/// The keyboard's Esc: it leaves learn mode, it is never learned.
fn is_escape(source: &str, input: &Input) -> bool {
    let escape = crate::keys::name(eframe::egui::Key::Escape, eframe::egui::Modifiers::NONE);
    source == KEYBOARD && *input == Input::Key(escape)
}

impl Controls {
    /// Whether learn mode is on.
    pub fn learning(&self) -> bool {
        self.screen_learn.is_some()
    }

    /// Learn mode on (picking) or off. The Controller Manager's own learn
    /// stops: one learn at a time.
    pub fn set_learning(&mut self, on: bool) {
        self.screen_learn = on.then(Session::default);
        if on {
            self.learn = None;
        }
    }

    pub fn learn_session(&self) -> Option<&Session> {
        self.screen_learn.as_ref()
    }

    /// The modifier layer the next learned mappings play in.
    pub fn learn_pick(&mut self, pick: ModifierPick) {
        if let Some(s) = &mut self.screen_learn {
            s.pick = pick;
        }
    }

    /// A control clicked on screen: armed (or let go, if it was).
    pub fn learn_click(&mut self, action: Action) {
        if let Some(s) = &mut self.screen_learn {
            s.click(action);
        }
    }

    /// Esc in learn mode: a step back, or out.
    pub fn learn_escape(&mut self) {
        if let Some(s) = &mut self.screen_learn
            && !s.escape()
        {
            self.screen_learn = None;
        }
    }

    /// A controller's event while learn mode is on: while a control on
    /// screen waits, every event is the learn's (none plays), except the
    /// controls that change the modifier layer and the keyboard's Esc.
    /// Returns whether the event was taken.
    pub fn learn_on_screen(&mut self, source: &str, event: &InputEvent) -> bool {
        let native = self
            .devices
            .iter()
            .find(|d| d.source() == source)
            .map(|d| d.name());
        let port = (native.is_none() && source != KEYBOARD).then_some(source);
        let from = native.map_or_else(|| Source::for_port(source), Source::for_native);
        let Some(session) = &mut self.screen_learn else {
            return false;
        };
        if session.armed().is_none()
            || is_escape(source, &event.input)
            || screen_learn::changes_modifier(&self.set, &event.input, &from)
        {
            return false;
        }
        let held = self
            .sources
            .get(source)
            .map_or_else(Default::default, |s| s.modifiers);
        let Some(mut mapping) = session.capture(event, &held) else {
            return true;
        };
        let midi = matches!(mapping.input, Input::Midi { .. } | Input::MidiPair { .. });
        mapping.port = port.filter(|_| midi).map(str::to_owned);
        mapping.device = self.device_for(source, &mapping.input);
        mapping.native = native.map(str::to_owned);
        let (at, replaced) = screen_learn::assign(&mut self.set, mapping);
        self.changed(at);
        let m = &self.set.mappings[at];
        let mut note = format!("Learned {} → {}", m.input, m.action.label());
        if replaced > 0 {
            note.push_str(" (it did something else before)");
        }
        log::info!("learn mode: {note}");
        crate::toast::info(note.clone());
        self.message = Some(note);
        true
    }

    /// The device of the controller list `input` from `source` belongs to:
    /// the MIDI device on that port, or the keyboard.
    fn device_for(&self, source: &str, input: &Input) -> Option<u32> {
        self.set
            .devices
            .iter()
            .find(|d| match (d.kind, input) {
                (Kind::Keyboard, Input::Key(_)) => source == KEYBOARD,
                (Kind::Midi, Input::Midi { .. } | Input::MidiPair { .. }) => {
                    d.in_port.as_deref() == Some(source)
                }
                _ => false,
            })
            .map(|d| d.id)
            .filter(|&id| id != 0)
    }

    /// Whose mapping list mapping `m` is in: its device's, or the native
    /// controller's it names (one that has its input when it names none).
    fn owner_of_mapping(&self, m: &Mapping) -> Option<Owner> {
        if let Some(id) = m.device {
            return Some(Owner::Device(id));
        }
        if let Some(name) = &m.native {
            return Some(Owner::Native(name.clone()));
        }
        self.devices
            .iter()
            .find(|d| d.owns_input(&m.input))
            .map(|d| Owner::Native(d.name().to_owned()))
    }

    /// Mapping `at` changed: its controller's mapping list is no longer
    /// the stock one, and the set is saved.
    fn changed(&mut self, at: usize) {
        if let Some(owner) = self
            .set
            .mappings
            .get(at)
            .and_then(|m| self.owner_of_mapping(m))
        {
            self.set.fork_table(&owner);
        }
        self.save();
    }

    pub fn is_mapped(&self, action: Action) -> bool {
        screen_learn::is_mapped(&self.set, action)
    }

    /// The mappings that drive `action`, by their place in the list.
    pub fn mappings_of(&self, action: Action) -> Vec<usize> {
        screen_learn::mappings_of(&self.set, action)
    }

    pub fn mapping(&self, at: usize) -> Option<&Mapping> {
        self.set.mappings.get(at)
    }

    /// Changes mapping `at` with `edit`, which tells whether it changed;
    /// saved when it did.
    pub fn edit_mapping(&mut self, at: usize, edit: impl FnOnce(&mut Mapping) -> bool) {
        let Some(m) = self.set.mappings.get_mut(at) else {
            return;
        };
        if edit(m) {
            self.changed(at);
        }
    }

    /// Takes mapping `at` away.
    pub fn remove_mapping(&mut self, at: usize) {
        if at >= self.set.mappings.len() {
            return;
        }
        let owner = self.owner_of_mapping(&self.set.mappings[at]);
        self.set.mappings.remove(at);
        self.scripts.retain(&self.set.mappings);
        if let Some(owner) = owner {
            self.set.fork_table(&owner);
        }
        self.save();
    }

    /// A controller's event, as the system would deliver it, for the
    /// tests.
    #[cfg(test)]
    pub fn send(&self, source: &str, event: InputEvent) {
        self.tx
            .send((source.to_owned(), event))
            .expect("the controls listen");
    }
}
