//! A control's mapping in learn mode, opened by a right-click: the
//! controller inputs that drive it, how each one plays it (the
//! interaction), its modifier layer and invert, in the columns of the
//! app's right-click panels ([`crate::menu_columns`]), and its script,
//! typed in a box beside them.

use std::borrow::Cow;

use fades_control::modifier::{COUNT, Condition, MAX};
use fades_control::script::ScriptError;
use fades_control::{Interaction, Mapping};

use crate::i18n::tr;
use crate::menu_columns::{Choice, Column};
use crate::toolkit::Icon;

/// What a button of the panel does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edit {
    /// Shows the control's mapping `.0` (of those that drive it).
    Show(usize),
    /// Arms the control: the next control moved on the controller drives
    /// it too.
    Learn,
    /// Takes the mapping shown away.
    Remove,
    Interaction(Interaction),
    /// The modifier the mapping waits for (`None`: every layer).
    Modifier(Option<usize>),
    /// Plays while the modifier is held (`true`) or while it is not.
    Held(bool),
    Invert,
}

const MODIFIERS: [&str; COUNT] = ["M1", "M2", "M3", "M4", "M5", "M6", "M7", "M8"];

/// The interactions offered for a mapping of `continuous` action: a knob
/// or fader sets it or steps it; a button triggers, holds or switches it.
/// The one it has is always offered.
pub(crate) fn interactions(continuous: bool, current: Interaction) -> Vec<Interaction> {
    let mut list = if continuous {
        vec![
            Interaction::Direct,
            Interaction::Relative,
            Interaction::Reset,
        ]
    } else {
        vec![
            Interaction::Trigger,
            Interaction::Hold,
            Interaction::Toggle,
            Interaction::Reset,
        ]
    };
    if !list.contains(&current) {
        list.push(current);
    }
    list
}

fn interaction_name(i: Interaction) -> &'static str {
    match i {
        Interaction::Trigger => "Trigger",
        Interaction::Hold => "Hold",
        Interaction::Toggle => "Toggle",
        Interaction::Direct => "Direct",
        Interaction::Relative => "Relative",
        Interaction::Reset => "Reset",
    }
}

fn interaction_icon(i: Interaction) -> Icon {
    match i {
        Interaction::Trigger => Icon::Bolt,
        Interaction::Hold => Icon::Pads,
        Interaction::Toggle => Icon::Sync,
        Interaction::Direct => Icon::Fader,
        Interaction::Relative => Icon::Wave,
        Interaction::Reset => Icon::Undo,
    }
}

/// The one modifier condition of `m`, if it waits for exactly one.
fn one_condition(m: &Mapping) -> Option<Condition> {
    match m.gate.conditions.as_slice() {
        [c] => Some(*c),
        _ => None,
    }
}

/// The layer `m` plays in, in words: "every layer", "M1 held", "M2 not
/// held", or the conditions listed.
pub(crate) fn layer_text(m: &Mapping) -> String {
    let named = |c: &Condition| {
        let name = MODIFIERS
            .get(c.modifier)
            .map_or_else(|| format!("M{}", c.modifier + 1), |n| (*n).to_owned());
        let state = match c.value {
            0 => "not held".to_owned(),
            MAX => "held".to_owned(),
            v => format!("at {v}"),
        };
        format!("{name} {state}")
    };
    if m.gate.conditions.is_empty() {
        return "every layer".to_owned();
    }
    m.gate
        .conditions
        .iter()
        .map(named)
        .collect::<Vec<_>>()
        .join(" + ")
}

/// One line about mapping `m`, for the pointer's hint: its input, how it
/// plays and in which layer.
pub(crate) fn summary(m: &Mapping) -> String {
    let mut line = format!(
        "{} · {} · {}",
        m.input,
        interaction_name(m.interaction),
        layer_text(m)
    );
    if m.invert {
        line.push_str(" · inverted");
    }
    line
}

fn pick(icon: Icon, label: impl Into<Cow<'static, str>>, on: bool) -> Choice {
    Choice {
        icon,
        label: label.into(),
        on,
        keeps_open: true,
        hint: None,
    }
}

/// The panel for a control driven by `mappings` (none: not mapped yet),
/// mapping `shown` of them open, its action continuous or not: the columns
/// and, for each button, what it does.
pub(crate) fn columns(
    mappings: &[&Mapping],
    shown: usize,
    continuous: bool,
) -> (Vec<Column>, Vec<Vec<Edit>>) {
    let mut inputs: Vec<(Choice, Edit)> = mappings
        .iter()
        .enumerate()
        .map(|(n, m)| {
            (
                pick(Icon::Sliders, m.input.to_string(), n == shown),
                Edit::Show(n),
            )
        })
        .collect();
    let learn = if mappings.is_empty() {
        "Learn"
    } else {
        "Learn another"
    };
    inputs.push((
        Choice {
            keeps_open: false,
            hint: Some("Then move a control on the controller"),
            ..pick(Icon::Plus, learn, false)
        },
        Edit::Learn,
    ));
    let Some(m) = mappings.get(shown) else {
        return split(vec![("Controller input", inputs)]);
    };
    inputs.push((
        Choice {
            keeps_open: false,
            ..pick(Icon::Trash, "Remove", false)
        },
        Edit::Remove,
    ));
    let interaction = interactions(continuous, m.interaction)
        .into_iter()
        .map(|i| {
            let on = m.interaction == i;
            (
                pick(interaction_icon(i), interaction_name(i), on),
                Edit::Interaction(i),
            )
        })
        .collect();
    let condition = one_condition(m);
    let mut modifier = vec![(
        pick(Icon::Off, "No modifier", m.gate.conditions.is_empty()),
        Edit::Modifier(None),
    )];
    modifier.extend(MODIFIERS.iter().enumerate().map(|(n, name)| {
        let on = condition.is_some_and(|c| c.modifier == n);
        (pick(Icon::Lock, *name, on), Edit::Modifier(Some(n)))
    }));
    if let Some(c) = condition {
        modifier.push((pick(Icon::Pads, "Held", c.value != 0), Edit::Held(true)));
        modifier.push((
            pick(Icon::Unlock, "Not held", c.value == 0),
            Edit::Held(false),
        ));
    }
    let options = vec![(pick(Icon::Order, "Invert", m.invert), Edit::Invert)];
    split(vec![
        ("Controller input", inputs),
        ("Interaction", interaction),
        ("Modifier", modifier),
        ("Options", options),
    ])
}

fn split(groups: Vec<(&'static str, Vec<(Choice, Edit)>)>) -> (Vec<Column>, Vec<Vec<Edit>>) {
    groups
        .into_iter()
        .map(|(caption, entries)| {
            let (choices, edits): (Vec<Choice>, Vec<Edit>) = entries.into_iter().unzip();
            (Column { caption, choices }, edits)
        })
        .unzip()
}

/// Applies an edit of the mapping itself to `m`; returns whether `m`
/// changed (showing, learning and removing are for the caller).
pub(crate) fn apply(m: &mut Mapping, edit: Edit) -> bool {
    let before = m.clone();
    match edit {
        Edit::Interaction(i) => m.interaction = i,
        Edit::Modifier(None) => m.gate.conditions.clear(),
        Edit::Modifier(Some(modifier)) => {
            let value = one_condition(m).map_or(MAX, |c| c.value);
            m.gate.conditions = vec![Condition { modifier, value }];
        }
        Edit::Held(held) => {
            for c in &mut m.gate.conditions {
                c.value = if held { MAX } else { 0 };
            }
        }
        Edit::Invert => m.invert = !m.invert,
        Edit::Show(_) | Edit::Learn | Edit::Remove => {}
    }
    *m != before
}

/// The script being typed for one mapping, and whether it compiles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Draft {
    /// The mapping it is for, by its place in the list.
    pub at: usize,
    pub text: String,
    pub checked: Result<(), ScriptError>,
}

impl Draft {
    /// A draft of mapping `at`'s saved script (which compiled when it was
    /// saved).
    pub(crate) fn of(at: usize, saved: &str) -> Self {
        Self {
            at,
            text: saved.to_owned(),
            checked: Ok(()),
        }
    }

    /// The text typed, checked by `check`: what the mapping keeps, if it
    /// changes: the text when it compiles (blank: no script).
    pub(crate) fn typed(
        &mut self,
        check: impl FnOnce(&str) -> Result<(), ScriptError>,
    ) -> Option<String> {
        self.checked = check(&self.text);
        self.checked.is_ok().then(|| {
            if self.text.trim().is_empty() {
                String::new()
            } else {
                self.text.clone()
            }
        })
    }
}

/// The line under the script box: the error of the text typed, else why
/// the saved script is off, else what a script does. `true` for an
/// error.
pub(crate) fn script_note(draft: &Draft, off: Option<&ScriptError>) -> (String, bool) {
    if let Err(e) = &draft.checked {
        return (e.to_string(), true);
    }
    if let Some(e) = off {
        return (format!("{} {e}", tr("Turned off:")), true);
    }
    let note = if draft.text.trim().is_empty() {
        "No script: the mapping plays as set in the other columns"
    } else {
        "The script plays this input in place of the columns"
    };
    (tr(note).to_owned(), false)
}

#[cfg(test)]
mod tests {
    use fades_control::{Action, Input, MidiKind};

    use super::*;

    fn knob() -> Mapping {
        Mapping::new(
            Input::Midi {
                channel: 0,
                kind: MidiKind::Cc,
                number: 7,
            },
            Action::Volume { channel: 0 },
            Interaction::Direct,
        )
    }

    fn captions(columns: &[Column]) -> Vec<&str> {
        columns.iter().map(|c| c.caption).collect()
    }

    #[test]
    fn an_unmapped_control_offers_only_to_learn() {
        let (columns, edits) = columns(&[], 0, true);
        assert_eq!(captions(&columns), ["Controller input"]);
        assert_eq!(edits, vec![vec![Edit::Learn]]);
        assert_eq!(columns[0].choices[0].label, "Learn");
    }

    #[test]
    fn a_mapped_control_shows_input_interaction_modifier_and_invert() {
        let a = knob();
        let mut b = knob();
        b.input = Input::Key("V".to_owned());
        let (columns, edits) = columns(&[&a, &b], 1, true);
        assert_eq!(
            captions(&columns),
            ["Controller input", "Interaction", "Modifier", "Options",]
        );
        let inputs: Vec<&str> = columns[0]
            .choices
            .iter()
            .map(|c| c.label.as_ref())
            .collect();
        assert_eq!(inputs, ["Ch01 CC 007", "Key V", "Learn another", "Remove"]);
        assert!(
            columns[0].choices[1].on && !columns[0].choices[0].on,
            "the one shown"
        );
        assert_eq!(edits[0][..2], [Edit::Show(0), Edit::Show(1)]);
        assert!(
            !columns[0].choices[2].keeps_open,
            "learning closes the panel"
        );
        let interaction: Vec<Edit> = edits[1].clone();
        assert_eq!(
            interaction,
            [
                Edit::Interaction(Interaction::Direct),
                Edit::Interaction(Interaction::Relative),
                Edit::Interaction(Interaction::Reset),
            ]
        );
        assert!(columns[1].choices[0].on);
        assert!(columns[2].choices[0].on, "no modifier");
        assert_eq!(columns[2].choices.len(), 1 + COUNT, "no held choice yet");
        assert!(!columns[3].choices[0].on, "not inverted");
    }

    #[test]
    fn edits_change_the_mapping_in_place_of_the_manager() {
        let mut m = knob();
        assert!(apply(&mut m, Edit::Interaction(Interaction::Relative)));
        assert_eq!(m.interaction, Interaction::Relative);
        assert!(!apply(&mut m, Edit::Interaction(Interaction::Relative)));
        assert!(apply(&mut m, Edit::Modifier(Some(1))));
        assert_eq!(
            m.gate.conditions,
            [Condition {
                modifier: 1,
                value: MAX
            }]
        );
        assert_eq!(layer_text(&m), "M2 held");
        assert!(apply(&mut m, Edit::Held(false)));
        assert_eq!(layer_text(&m), "M2 not held");
        assert!(apply(&mut m, Edit::Modifier(Some(3))));
        assert_eq!(layer_text(&m), "M4 not held", "the state is kept");
        let (columns, _) = columns(&[&m], 0, true);
        assert!(columns[2].choices[4].on, "M4 lit");
        assert!(columns[2].choices[COUNT + 2].on, "not held lit");
        assert!(apply(&mut m, Edit::Invert));
        assert!(m.invert);
        assert!(summary(&m).ends_with("· inverted"), "{}", summary(&m));
        assert!(apply(&mut m, Edit::Modifier(None)));
        assert_eq!(layer_text(&m), "every layer");
        for nothing in [Edit::Show(0), Edit::Learn, Edit::Remove] {
            assert!(!apply(&mut m, nothing));
        }
    }

    #[test]
    fn a_button_offers_button_interactions_and_keeps_an_odd_one() {
        assert_eq!(
            interactions(false, Interaction::Toggle),
            [
                Interaction::Trigger,
                Interaction::Hold,
                Interaction::Toggle,
                Interaction::Reset
            ]
        );
        assert!(interactions(false, Interaction::Relative).contains(&Interaction::Relative));
        assert_eq!(summary(&knob()), "Ch01 CC 007 · Direct · every layer");
    }

    #[test]
    fn a_script_typed_is_kept_only_when_it_compiles() {
        use fades_control::script::{ErrorKind, Host};
        let host = Host::default();
        let mut draft = Draft::of(3, "");
        assert!(!script_note(&draft, None).1);
        draft.text = "set(1.0 - event.value);".to_owned();
        assert_eq!(draft.typed(|s| host.check(s)), Some(draft.text.clone()));
        draft.text = "set(1.0 -".to_owned();
        assert_eq!(draft.typed(|s| host.check(s)), None, "kept as it was");
        let (line, error) = script_note(&draft, None);
        assert!(error && line.starts_with("line 1: "), "{line}");
        draft.text = "  
"
        .to_owned();
        assert_eq!(
            draft.typed(|s| host.check(s)),
            Some(String::new()),
            "no script"
        );
        let off = ScriptError {
            kind: ErrorKind::Limit,
            line: None,
            message: "Too many operations".to_owned(),
        };
        let (line, error) = script_note(&draft, Some(&off));
        assert!(error && line.ends_with("Too many operations"), "{line}");
    }
}
