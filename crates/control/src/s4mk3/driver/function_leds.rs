//! Lights that follow what each button does now: the SHIFT layer while
//! SHIFT is held, otherwise the mapping's row that plays. A button that
//! only holds a layer shows its SHIFT function. A button whose function
//! has no state to show keeps the driver's own light.

use super::{Decoder, Feedback, Leds, MappingSet, S4State, colour};
use crate::kontrol::s4mk2::pad_mode::PadMode;
use crate::output::OutValue;
use crate::{Action, Input};

/// What pressing the button `name` does now, as far as a light can show it.
pub(super) fn function(state: &S4State, set: &MappingSet, name: &str) -> Option<Action> {
    let input = Input::Hid(name.to_owned());
    let side = if name.starts_with("Left.") {
        Some(0)
    } else if name.starts_with("Right.") {
        Some(1)
    } else {
        None
    };
    let shift_held = match side {
        Some(side) => state.shift[side],
        None => state.shift.contains(&true),
    };
    if shift_held && !set.overrides(&input) {
        let shifted = match state.modifier_hooks {
            Some(hooks) => (hooks.shifted)(name, &state.source.modifiers),
            None => (state.shifted)(name),
        };
        if let Some(replaced) = shifted {
            return replaced.map(|(action, _)| action);
        }
    }
    let modifiers = &state.source.modifiers;
    let shown = &state.shown;
    let on_it: Vec<&crate::Mapping> = set.mappings.iter().filter(|m| m.input == input).collect();
    let layer_only = !on_it.is_empty()
        && on_it
            .iter()
            .all(|m| matches!(m.action, Action::Modifier { .. }));
    if layer_only && !shift_held && !set.overrides(&input) {
        // A button held for a layer shows what it does with SHIFT.
        return (state.shifted)(name).flatten().map(|(action, _)| action);
    }
    let mut action = on_it
        .into_iter()
        .filter(|m| !matches!(m.action, Action::Modifier { .. }))
        .find(|m| {
            modifiers.hold(&m.gate.conditions)
                && crate::state::hold_on(&m.gate.states, shown, shown.focus)
        })?
        .action;
    if let (Some(side), Some(deck)) = (side, action.deck_mut())
        && *deck == side
    {
        *deck = state.layer[side];
    }
    Some(action)
}

fn lit(value: OutValue) -> Option<bool> {
    match value {
        OutValue::OnOff(on) => Some(on),
        OutValue::Number { value, min, .. } => Some(value > min),
        OutValue::Pulse(_) => None,
    }
}

/// Lights the single-colour buttons after what they do now.
pub(super) fn show(d: &Decoder, state: &S4State, set: &MappingSet, f: &Feedback, leds: &mut Leds) {
    for button in &d.layout().buttons {
        if button.led.is_none() || button.rgb.is_some() || button.name.ends_with(".Shift") {
            continue;
        }
        let stems_shown = button.name.contains(".Remix.")
            && state.remix_stems
            && [("Left.", 0), ("Right.", 1)].iter().any(|(p, side)| {
                let deck = state.layer[*side];
                button.name.starts_with(p)
                    && f.decks[deck].stems.is_some()
                    && state.mk2_mode(deck).mode == PadMode::HotcuesStems
            });
        if stems_shown {
            continue;
        }
        let Some(action) = function(state, set, &button.name) else {
            continue;
        };
        let on = match action {
            // Its number starts below zero, at "empty".
            Action::Hotcue { deck, slot } => f
                .decks
                .get(deck)
                .and_then(|d| d.hotcues.get(slot))
                .map(|&kind| kind != crate::feedback::HotcueKind::Empty),
            // LOAD is lit on an empty or stopped deck, dark on a playing
            // one, where loading would cut it.
            Action::LoadSelected { deck } | Action::LoadSelectedAs { deck, .. } => {
                f.decks.get(deck).map(|d| !d.playing)
            }
            _ => crate::output::value(action, f, &state.source.modifiers).and_then(lit),
        };
        if let Some(on) = on {
            leds.set(d, &button.name, colour::WHITE, on);
        }
    }
    for (i, side) in ["Left", "Right"].into_iter().enumerate() {
        let s = &f.decks[state.layer[i]];
        leds.set(
            d,
            &format!("{side}.Deck Select"),
            colour::WHITE,
            state.layer[i] >= 2,
        );
        let at_zero = s.loaded && (s.tempo - 1.0).abs() <= 0.0005;
        leds.set(d, &format!("{side}.Tempo Reset"), colour::WHITE, at_zero);
    }
}

#[cfg(test)]
mod tests;
