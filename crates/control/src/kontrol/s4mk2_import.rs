//! What a mapping file made for the S4 MK2 becomes once imported.
//!
//! Such a file describes the changes it makes to the controller, mostly
//! under modifiers, and leaves the rest to the controller's own functions.
//! So the import keeps the factory row of every control the file leaves
//! free, and of every control whose rows from the file all wait for a
//! modifier: there the factory row plays while the held modifiers those
//! rows wait for are released.
//!
//! The BROWSE encoder is the controller's own: its turn moves through the
//! track list (with SHIFT, through the library's left pane) and its push
//! opens or closes the extended browser. The file's rows on it are left out.

use std::collections::BTreeSet;

use crate::modifier::{Condition, Modifiers};
use crate::{Action, Input, Interaction, Mapping};

const TURN: &str = "Mixer.Browse.Turn";
const PUSH: &str = "Mixer.Browse.Push";

fn is_browse(m: &Mapping) -> bool {
    matches!(&m.input, Input::Hid(name) if name == TURN || name == PUSH)
}

/// Modifiers only held while a button is down, so at 0 when none is.
fn held_modifiers(rows: &[Mapping]) -> BTreeSet<usize> {
    rows.iter()
        .filter(|m| m.interaction == Interaction::Hold)
        .filter_map(|m| match m.action {
            Action::Modifier { index } => Some(index),
            _ => None,
        })
        .collect()
}

/// The factory row as imported next to the file's rows, or `None` when one
/// of the file's rows on the control already plays with no modifier set.
fn factory_row(factory: &Mapping, file: &[Mapping], held: &BTreeSet<usize>) -> Option<Mapping> {
    let on_it: Vec<&Mapping> = file.iter().filter(|m| m.input == factory.input).collect();
    let rest = Modifiers::default();
    if on_it.iter().any(|m| rest.hold(&m.gate.conditions)) {
        return None;
    }
    let waits_for: BTreeSet<usize> = on_it
        .iter()
        .flat_map(|m| m.gate.conditions.iter().map(|c| c.modifier))
        .filter(|m| held.contains(m))
        .collect();
    let own = |modifier: usize| {
        factory
            .gate
            .conditions
            .iter()
            .find(|c| c.modifier == modifier)
            .map(|c| c.value)
    };
    // A factory row that itself waits for one of those modifiers set has
    // the file's rows there instead.
    if waits_for.iter().any(|&m| own(m).is_some_and(|v| v != 0)) {
        return None;
    }
    let mut row = factory.clone();
    row.gate.conditions.extend(
        waits_for
            .into_iter()
            .filter(|&m| own(m).is_none())
            .map(|modifier| Condition { modifier, value: 0 }),
    );
    Some(row)
}

/// The rows an S4 MK2 mapping file imports as: its own but those on the
/// BROWSE encoder, and the factory rows it leaves room for.
pub(crate) fn complete(file: Vec<Mapping>, factory: &[Mapping]) -> Vec<Mapping> {
    let file: Vec<Mapping> = file.into_iter().filter(|m| !is_browse(m)).collect();
    let held = held_modifiers(&file);
    let fill: Vec<Mapping> = factory
        .iter()
        .filter_map(|f| factory_row(f, &file, &held))
        .collect();
    file.into_iter().chain(fill).collect()
}

#[cfg(test)]
pub(crate) mod tests;
