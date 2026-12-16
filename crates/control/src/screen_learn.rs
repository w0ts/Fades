//! Learning from the screen: a control is picked on the deck, mixer or FX
//! views, then a control of the controller is moved and drives it. The
//! rules here have no interface: which controls can be mapped, which
//! mappings drive a control, the steps of a learn and where its mapping
//! goes in the list.

use crate::modifier::{COUNT, Condition, MAX, Modifiers};
use crate::relative::Source;
use crate::{Action, Input, InputEvent, Learn, Mapping, MappingSet};

/// Whether a control on screen can be mapped: every action but the ones
/// only shown on a controller's lights.
pub fn mappable(action: Action) -> bool {
    !matches!(
        action,
        Action::DeckLoaded { .. } | Action::ChannelLevel { .. }
    )
}

/// The deck or channel `action` belongs to, if it belongs to one.
fn deck_of(mut action: Action) -> Option<usize> {
    if let Some(d) = action.deck_mut() {
        return Some(*d);
    }
    action.channel_mut().map(|c| *c)
}

/// Whether mapping `m` drives `action`: the same action, or one that
/// follows the focused deck and so drives this deck's control too.
pub fn drives(m: &Mapping, action: Action) -> bool {
    if m.action == action {
        return true;
    }
    m.focus && deck_of(action).is_some_and(|d| m.action.on_deck(d) == action)
}

/// The mappings that drive `action`, by their place in the live list
/// (those of a controller taken out of the list never run).
pub fn mappings_of(set: &MappingSet, action: Action) -> Vec<usize> {
    set.mappings
        .iter()
        .enumerate()
        .filter(|(_, m)| drives(m, action) && set.in_use(m))
        .map(|(i, _)| i)
        .collect()
}

/// Whether anything drives `action`.
pub fn is_mapped(set: &MappingSet, action: Action) -> bool {
    set.mappings
        .iter()
        .any(|m| drives(m, action) && set.in_use(m))
}

/// Whether `input` from `source` works a modifier (a SHIFT button): such a
/// control is never taken by a learn, it keeps changing the layer, so a
/// control moved while it is held learns in that layer.
pub fn changes_modifier(set: &MappingSet, input: &Input, source: &Source) -> bool {
    set.mappings.iter().any(|m| {
        &m.input == input && source.plays(m) && matches!(m.action, Action::Modifier { .. })
    })
}

/// Which modifier layer a learned mapping plays in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModifierPick {
    /// The modifiers the controller holds when its control moves (none
    /// held: every layer).
    #[default]
    Auto,
    /// Every layer: no modifier condition.
    None,
    /// Only while modifier `.0` is at `.1` (`MAX` held, 0 released).
    Layer(usize, u8),
}

impl ModifierPick {
    /// The choices of the picker, in order: Auto, None, then each
    /// modifier held.
    pub fn all() -> impl Iterator<Item = Self> {
        [Self::Auto, Self::None]
            .into_iter()
            .chain((0..COUNT).map(|m| Self::Layer(m, MAX)))
    }
}

/// The modifier conditions a mapping learned with `pick` gets, the
/// controller holding `held`.
pub fn gate_for(pick: ModifierPick, held: &Modifiers) -> Vec<Condition> {
    match pick {
        ModifierPick::None => Vec::new(),
        ModifierPick::Layer(modifier, value) => vec![Condition {
            modifier,
            value: value.min(MAX),
        }],
        ModifierPick::Auto => held
            .0
            .iter()
            .enumerate()
            .filter(|&(_, &v)| v > 0)
            .map(|(modifier, &value)| Condition { modifier, value })
            .collect(),
    }
}

/// Where a learn from the screen stands.
#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    /// Waiting for a control on screen to be clicked.
    Picking,
    /// A control on screen was clicked: the next control moved on the
    /// controller maps to it.
    Armed(Learn),
    /// A controller's input was just mapped to `action`; clicking another
    /// control on screen goes on.
    Captured { action: Action, input: Input },
}

/// A learn from the screen, from the moment learn mode starts until it
/// ends.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    stage: Stage,
    pub pick: ModifierPick,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            stage: Stage::Picking,
            pick: ModifierPick::Auto,
        }
    }
}

impl Session {
    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// The control on screen waiting for a controller's input.
    pub fn armed(&self) -> Option<Action> {
        match &self.stage {
            Stage::Armed(learn) => Some(learn.action),
            _ => None,
        }
    }

    /// A control on screen clicked: waits for the controller. Clicking
    /// the armed control again lets it go. Returns whether it is armed.
    pub fn click(&mut self, action: Action) -> bool {
        if !mappable(action) {
            return false;
        }
        if self.armed() == Some(action) {
            self.stage = Stage::Picking;
            return false;
        }
        self.stage = Stage::Armed(Learn::new(action));
        true
    }

    /// Esc: an armed or just mapped control goes back to picking; while
    /// picking, learn mode ends. Returns whether learn mode goes on.
    pub fn escape(&mut self) -> bool {
        match self.stage {
            Stage::Picking => false,
            Stage::Armed(_) | Stage::Captured { .. } => {
                self.stage = Stage::Picking;
                true
            }
        }
    }

    /// A controller's event while learning, the controller holding the
    /// modifiers `held`: the mapping it makes for the armed control, if it
    /// makes one (a fine CC waits for its coarse half, a release is not a
    /// control moved).
    pub fn capture(&mut self, event: &InputEvent, held: &Modifiers) -> Option<Mapping> {
        let Stage::Armed(learn) = &mut self.stage else {
            return None;
        };
        let mut mapping = learn.accept(event)?;
        mapping.gate.conditions = gate_for(self.pick, held);
        self.stage = Stage::Captured {
            action: mapping.action,
            input: mapping.input.clone(),
        };
        Some(mapping)
    }
}

/// The same layer: the same modifier conditions, in any order.
fn same_conditions(a: &[Condition], b: &[Condition]) -> bool {
    a.len() == b.len() && a.iter().all(|c| b.contains(c))
}

/// Puts a learned `mapping` into the live list: the control it uses, from
/// the same controller and in the same layer, does only this from now on (its
/// earlier mappings there go). Returns where it was put and how many went.
pub fn assign(set: &mut MappingSet, mapping: Mapping) -> (usize, usize) {
    let before = set.mappings.len();
    set.mappings.retain(|m| {
        !(m.input == mapping.input
            && m.port == mapping.port
            && m.is_for(mapping.native.as_deref())
            && same_conditions(&m.gate.conditions, &mapping.gate.conditions))
    });
    let removed = before - set.mappings.len();
    set.mappings.push(mapping);
    (set.mappings.len() - 1, removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Interaction, MidiKind};

    fn cc(number: u8) -> Input {
        Input::Midi {
            channel: 0,
            kind: MidiKind::Cc,
            number,
        }
    }

    fn note(number: u8) -> Input {
        Input::Midi {
            channel: 0,
            kind: MidiKind::Note,
            number,
        }
    }

    fn moved(input: Input, raw: u8) -> InputEvent {
        InputEvent {
            input,
            value: f32::from(raw) / 127.0,
            raw,
            pressed: None,
        }
    }

    fn pressed(input: Input, down: bool) -> InputEvent {
        InputEvent {
            input,
            value: if down { 1.0 } else { 0.0 },
            raw: if down { 127 } else { 0 },
            pressed: Some(down),
        }
    }

    fn set_of(mappings: Vec<Mapping>) -> MappingSet {
        MappingSet {
            mappings,
            ..MappingSet::default()
        }
    }

    #[test]
    fn output_only_actions_cannot_be_mapped_from_the_screen() {
        assert!(mappable(Action::Volume { channel: 0 }));
        assert!(mappable(Action::PlayPause { deck: 3 }));
        assert!(!mappable(Action::DeckLoaded { deck: 0 }));
        assert!(!mappable(Action::ChannelLevel { channel: 1 }));
        let mut s = Session::default();
        assert!(!s.click(Action::ChannelLevel { channel: 1 }));
        assert_eq!(s.stage(), &Stage::Picking);
    }

    #[test]
    fn a_control_is_mapped_by_its_own_mappings_and_by_focus_ones() {
        let volume_b = Action::Volume { channel: 1 };
        let mut focus = Mapping::new(cc(7), Action::PlayPause { deck: 0 }, Interaction::Toggle);
        focus.focus = true;
        let set = set_of(vec![
            Mapping::new(cc(1), volume_b, Interaction::Direct),
            Mapping::new(cc(2), Action::Volume { channel: 0 }, Interaction::Direct),
            focus,
        ]);
        assert_eq!(mappings_of(&set, volume_b), vec![0]);
        assert!(is_mapped(&set, Action::Volume { channel: 0 }));
        assert!(!is_mapped(&set, Action::Volume { channel: 2 }));
        // A focus mapping follows the focused deck: it drives every deck.
        assert_eq!(mappings_of(&set, Action::PlayPause { deck: 3 }), vec![2]);
        assert!(!is_mapped(&set, Action::Cue { deck: 3 }));
        assert!(!is_mapped(&set, Action::Crossfader));
    }

    #[test]
    fn the_learn_steps_pick_arm_capture_and_escape() {
        let mut s = Session::default();
        let volume = Action::Volume { channel: 0 };
        assert_eq!(s.armed(), None);
        assert!(s.click(volume));
        assert_eq!(s.armed(), Some(volume));
        // Clicking the armed control again lets it go.
        assert!(!s.click(volume));
        assert_eq!(s.stage(), &Stage::Picking);
        assert!(s.click(volume));
        // Another control takes over the arm.
        let gain = Action::Gain { channel: 0 };
        assert!(s.click(gain));
        assert_eq!(s.armed(), Some(gain));
        let m = s
            .capture(&moved(cc(70), 64), &Modifiers::default())
            .expect("a CC moved maps");
        assert_eq!((m.input.clone(), m.action), (cc(70), gain));
        assert_eq!(m.interaction, Interaction::Direct);
        assert_eq!(
            s.stage(),
            &Stage::Captured {
                action: gain,
                input: cc(70)
            }
        );
        // Nothing more is taken until another control is armed.
        assert!(
            s.capture(&moved(cc(71), 3), &Modifiers::default())
                .is_none()
        );
        // Esc: back to picking, then out.
        assert!(s.escape());
        assert_eq!(s.stage(), &Stage::Picking);
        assert!(s.click(volume));
        assert!(s.escape(), "an armed control is let go first");
        assert!(!s.escape(), "then learn mode ends");
    }

    #[test]
    fn a_button_maps_on_its_press_with_the_action_s_own_interaction() {
        let mut s = Session::default();
        s.click(Action::Sync { deck: 1 });
        let held = Modifiers::default();
        assert!(s.capture(&pressed(note(5), false), &held).is_none());
        let m = s.capture(&pressed(note(5), true), &held).unwrap();
        assert_eq!(m.interaction, Interaction::Toggle);
        assert_eq!(m.gate.conditions, Vec::new());
    }

    #[test]
    fn the_modifier_pick_sets_the_layer() {
        let mut held = Modifiers::default();
        assert_eq!(gate_for(ModifierPick::Auto, &held), Vec::new());
        held.0[2] = MAX;
        let shift = Condition {
            modifier: 2,
            value: MAX,
        };
        assert_eq!(gate_for(ModifierPick::Auto, &held), vec![shift]);
        assert_eq!(gate_for(ModifierPick::None, &held), Vec::new());
        assert_eq!(
            gate_for(ModifierPick::Layer(0, 0), &held),
            vec![Condition {
                modifier: 0,
                value: 0
            }]
        );
        assert_eq!(
            gate_for(ModifierPick::Layer(1, 99), &held)[0].value,
            MAX,
            "never past the top"
        );
        let mut s = Session::default();
        s.click(Action::Cue { deck: 0 });
        let m = s.capture(&pressed(note(9), true), &held).unwrap();
        assert_eq!(m.gate.conditions, vec![shift], "held while pressed");
        assert_eq!(ModifierPick::all().count(), 2 + COUNT);
    }

    #[test]
    fn a_shift_button_is_never_learned() {
        let shift = Mapping::new(note(1), Action::Modifier { index: 0 }, Interaction::Hold);
        let set = set_of(vec![Mapping {
            port: Some("Box".to_owned()),
            ..shift
        }]);
        assert!(changes_modifier(&set, &note(1), &Source::for_port("Box")));
        assert!(!changes_modifier(
            &set,
            &note(1),
            &Source::for_port("Other")
        ));
        assert!(!changes_modifier(&set, &note(2), &Source::for_port("Box")));
    }

    #[test]
    fn a_learned_control_replaces_what_it_did_in_the_same_layer_only() {
        let shift = Condition {
            modifier: 0,
            value: MAX,
        };
        let on_port = |m: Mapping, port: &str| Mapping {
            port: Some(port.to_owned()),
            ..m
        };
        let mut shifted = on_port(
            Mapping::new(cc(5), Action::Filter { channel: 0 }, Interaction::Direct),
            "Box",
        );
        shifted.gate.conditions = vec![shift];
        let mut set = set_of(vec![
            on_port(
                Mapping::new(cc(5), Action::Volume { channel: 0 }, Interaction::Direct),
                "Box",
            ),
            on_port(
                Mapping::new(cc(5), Action::Volume { channel: 1 }, Interaction::Direct),
                "Other",
            ),
            shifted,
            on_port(
                Mapping::new(cc(6), Action::Gain { channel: 0 }, Interaction::Direct),
                "Box",
            ),
        ]);
        let learned = on_port(
            Mapping::new(
                cc(5),
                Action::Eq {
                    channel: 0,
                    band: 0,
                },
                Interaction::Direct,
            ),
            "Box",
        );
        let (at, removed) = assign(&mut set, learned.clone());
        assert_eq!((at, removed), (3, 1));
        assert_eq!(set.mappings[at], learned);
        let actions: Vec<Action> = set.mappings.iter().map(|m| m.action).collect();
        assert_eq!(
            actions,
            vec![
                Action::Volume { channel: 1 },
                Action::Filter { channel: 0 },
                Action::Gain { channel: 0 },
                Action::Eq {
                    channel: 0,
                    band: 0
                },
            ],
            "another port and the SHIFT layer keep theirs"
        );
    }
}
