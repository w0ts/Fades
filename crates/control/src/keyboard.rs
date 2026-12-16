//! The built-in keyboard mapping: deck A on the upper letter row and deck B
//! on the row below it, with the digits for hotcues and loop lengths.

use crate::loop_recorder::LoopRecorderPart;
use crate::modifier::Gate;
use crate::relative::Encoder;
use crate::state::{Control, StateCondition};
use crate::{Action, Input, Interaction, Mapping, MappingSet, MoveMode, MoveSize};

/// The modifiers in the order a key's name carries them.
const MODIFIERS: [&str; 3] = ["Shift+", "Ctrl+", "Alt+"];

/// A key's name with its modifiers in the order the app gives them: saved
/// and imported mappings may write "Ctrl+Shift+E" for "Shift+Ctrl+E".
pub fn key_name(name: &str) -> String {
    let mut held = [false; MODIFIERS.len()];
    let mut rest = name;
    while let Some((i, key)) = MODIFIERS
        .iter()
        .enumerate()
        .find_map(|(i, m)| Some((i, rest.strip_prefix(m)?)))
        .filter(|(_, key)| !key.is_empty())
    {
        held[i] = true;
        rest = key;
    }
    let mut out: String = MODIFIERS
        .iter()
        .zip(held)
        .filter_map(|(m, held)| held.then_some(*m))
        .collect();
    out.push_str(rest);
    out
}

pub(crate) fn read_key<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let name: String = serde::Deserialize::deserialize(d)?;
    Ok(key_name(&name))
}

/// The keys of one deck, each deck's in the same order.
struct DeckKeys {
    digits: [&'static str; 5],
    /// The same deck one layer up (C above A, D above B), with Alt.
    alt_deck: usize,
    cue: &'static str,
    play: &'static str,
    back: &'static str,
    forward: &'static str,
    sync: &'static str,
    loop_in: &'static str,
    loop_out: &'static str,
    loop_on: &'static str,
    loop_four: &'static str,
    slower: &'static str,
    faster: &'static str,
    /// The high, mid and low kill.
    kills: [&'static str; 3],
    key_down: &'static str,
    key_up: &'static str,
    key_reset: &'static str,
    load: &'static str,
}

const DECKS: [DeckKeys; 2] = [
    DeckKeys {
        digits: ["1", "2", "3", "4", "5"],
        alt_deck: 2,
        cue: "Q",
        play: "W",
        back: "E",
        forward: "R",
        sync: "U",
        loop_in: "I",
        loop_out: "O",
        loop_on: "P",
        loop_four: "[",
        slower: "T",
        faster: "Y",
        kills: ["C", "X", "Z"],
        key_down: "Z",
        key_up: "C",
        key_reset: "X",
        load: "Left",
    },
    DeckKeys {
        digits: ["6", "7", "8", "9", "0"],
        alt_deck: 3,
        cue: "A",
        play: "S",
        back: "D",
        forward: "F",
        sync: "J",
        loop_in: "K",
        loop_out: "L",
        loop_on: ";",
        loop_four: "'",
        slower: "G",
        faster: "H",
        kills: ["V", "B", "N"],
        key_down: "V",
        key_up: "N",
        key_reset: "B",
        load: "Right",
    },
];

/// The loop lengths on Shift and a digit, and on Ctrl, Shift and a digit.
const LONG_LOOPS: [f64; 5] = [2.0, 4.0, 8.0, 16.0, 32.0];
const SHORT_LOOPS: [f64; 5] = [1.0, 0.5, 0.25, 0.125, 0.0625];

const FAVORITE_KEYS: [&str; 12] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
];

fn key(name: &str, action: Action) -> Mapping {
    Mapping::new(
        Input::Key(key_name(name)),
        action,
        action.default_interaction(),
    )
}

/// A key that steps a value up, or down.
fn step(name: &str, action: Action, down: bool) -> Mapping {
    Mapping {
        encoder: Encoder::Button,
        invert: down,
        ..Mapping::new(Input::Key(key_name(name)), action, Interaction::Relative)
    }
}

/// `row`, only while the deck plays in a loop (or only while it does not).
fn in_loop(row: Mapping, deck: usize, looping: bool) -> Mapping {
    Mapping {
        gate: Gate {
            states: vec![StateCondition {
                control: Control::InActiveLoop,
                channel: Some(deck),
                value: i32::from(looping),
            }],
            ..Gate::default()
        },
        ..row
    }
}

/// The back and forward keys: a jump, or the active loop moved instead.
fn jumps(keys: &DeckKeys, deck: usize) -> Vec<Mapping> {
    let mut rows = Vec::new();
    for (name, direction) in [(keys.back, -1.0), (keys.forward, 1.0)] {
        let jump = |name: &str, beats: f64| {
            let beats = direction * beats;
            in_loop(key(name, Action::BeatJump { deck, beats }), deck, false)
        };
        let shift = format!("Shift+{name}");
        let fine = format!("Ctrl+Shift+{name}");
        rows.extend([jump(name, 4.0), jump(&shift, 16.0), jump(&fine, 1.0)]);
        let resize = step(&shift, Action::LoopSizeStep { deck }, direction < 0.0);
        rows.push(in_loop(resize, deck, true));
        for (name, size) in [(name, MoveSize::LOOP), (&fine, MoveSize::ONE_BEAT)] {
            let mode = MoveMode::Loop;
            rows.extend(
                [
                    Action::MoveMode { deck, mode },
                    Action::Move { deck, direction },
                    Action::MoveSize { deck, size },
                ]
                .map(|action| in_loop(key(name, action), deck, true)),
            );
        }
    }
    rows
}

fn deck_rows(keys: &DeckKeys, deck: usize) -> Vec<Mapping> {
    let mut rows = Vec::new();
    for (slot, digit) in keys.digits.into_iter().enumerate() {
        let (long, short) = (LONG_LOOPS[slot], SHORT_LOOPS[slot]);
        rows.extend([
            key(digit, Action::Hotcue { deck, slot }),
            key(
                &format!("Ctrl+{digit}"),
                Action::DeleteHotcue { deck, slot },
            ),
            key(
                &format!("Shift+{digit}"),
                Action::LoopSize { deck, beats: long },
            ),
            key(
                &format!("Ctrl+Shift+{digit}"),
                Action::LoopSize { deck, beats: short },
            ),
        ]);
    }
    let above = keys.alt_deck;
    let shift = |name: &str| format!("Shift+{name}");
    let alt = |name: &str| format!("Alt+{name}");
    rows.extend([
        key(keys.cue, Action::Cue { deck }),
        key(&alt(keys.cue), Action::Cue { deck: above }),
        key(keys.play, Action::PlayPause { deck }),
        key(&alt(keys.play), Action::PlayPause { deck: above }),
        key(keys.sync, Action::Sync { deck }),
        key(keys.loop_in, Action::LoopIn { deck }),
        key(keys.loop_out, Action::LoopOut { deck }),
        key(keys.loop_on, Action::LoopActive { deck }),
        key(&shift(keys.loop_four), Action::LoopActive { deck }),
        key(keys.loop_four, Action::LoopSize { deck, beats: 4.0 }),
        step(&shift(keys.loop_in), Action::LoopSizeStep { deck }, true),
        step(&shift(keys.loop_out), Action::LoopSizeStep { deck }, false),
        key(
            keys.slower,
            Action::TempoBend {
                deck,
                direction: -1.0,
            },
        ),
        key(
            keys.faster,
            Action::TempoBend {
                deck,
                direction: 1.0,
            },
        ),
        key(
            &shift(keys.key_down),
            Action::KeySemitone {
                deck,
                direction: -1.0,
            },
        ),
        key(
            &shift(keys.key_up),
            Action::KeySemitone {
                deck,
                direction: 1.0,
            },
        ),
        Mapping {
            interaction: Interaction::Reset,
            ..key(&shift(keys.key_reset), Action::KeyAdjust { deck })
        },
        key(&shift(keys.load), Action::LoadSelected { deck }),
        key(&alt(keys.load), Action::LoadSelected { deck: above }),
        key(
            &format!("Ctrl+Shift+{}", keys.load),
            Action::DuplicateDeck {
                deck,
                from: 1 - deck,
            },
        ),
    ]);
    for (band, name) in keys.kills.into_iter().enumerate() {
        rows.push(key(
            name,
            Action::EqKill {
                channel: deck,
                band,
            },
        ));
    }
    rows.extend(jumps(keys, deck));
    rows
}

fn browser_rows() -> Vec<Mapping> {
    let repeat = |row: Mapping| Mapping {
        auto_repeat: true,
        ..row
    };
    // Mapped without an effect: the plain arrows then do not walk the
    // keyboard focus to a text field.
    let still = |name| Mapping {
        interaction: Interaction::Direct,
        ..key(name, Action::BrowserTree)
    };
    vec![
        still("Left"),
        still("Right"),
        repeat(step("Up", Action::BrowserUpDown, true)),
        repeat(step("Down", Action::BrowserUpDown, false)),
        repeat(step("Shift+Up", Action::BrowserTree, true)),
        repeat(step("Shift+Down", Action::BrowserTree, false)),
        key("Shift+Enter", Action::BrowserExpand),
        key("Space", Action::BrowserView),
    ]
}

fn screen_rows() -> Vec<Mapping> {
    vec![
        key(
            "Backspace",
            Action::LoopRecorder {
                part: LoopRecorderPart::Undo,
            },
        ),
        key("Ctrl+Alt+Space", Action::LinkDownbeat),
        key("-", Action::WaveZoom { zoom_in: false }),
        key("=", Action::WaveZoom { zoom_in: true }),
        key("Shift+=", Action::WaveZoom { zoom_in: true }),
        key("+", Action::WaveZoom { zoom_in: true }),
        key("Tab", Action::LayoutNext),
        key("M", Action::BigViewPosition),
        key(",", Action::FxRowToggle),
        key(".", Action::StemLanesToggle),
        key("/", Action::InterleaveToggle),
    ]
}

impl MappingSet {
    /// The built-in keyboard mapping's rows.
    pub fn default_keyboard() -> Vec<Mapping> {
        let favorites = FAVORITE_KEYS
            .into_iter()
            .enumerate()
            .map(|(slot, name)| key(name, Action::BrowserFavorite { slot }));
        let decks = DECKS
            .iter()
            .enumerate()
            .flat_map(|(deck, keys)| deck_rows(keys, deck));
        favorites
            .chain(decks)
            .chain(browser_rows())
            .chain(screen_rows())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_are_read_in_any_order() {
        assert_eq!(key_name("Ctrl+Shift+E"), "Shift+Ctrl+E");
        assert_eq!(key_name("Alt+Ctrl+Space"), "Ctrl+Alt+Space");
        assert_eq!(key_name("Shift+="), "Shift+=");
        assert_eq!(key_name("+"), "+");
        assert_eq!(key_name("Cmd+Shift+Left"), "Cmd+Shift+Left");
        let saved: Input = serde_json::from_str(r#"{"Key": "Ctrl+Shift+E"}"#).unwrap();
        assert_eq!(saved, Input::Key("Shift+Ctrl+E".into()));
    }

    #[test]
    fn no_key_does_the_same_thing_twice_and_every_name_can_be_pressed() {
        let rows = MappingSet::default_keyboard();
        for (i, row) in rows.iter().enumerate() {
            let Input::Key(name) = &row.input else {
                panic!("{:?} is not a key", row.input)
            };
            assert_eq!(*name, key_name(name));
            assert!(row.gate.conditions.is_empty(), "{name} waits for nothing");
            let twin = rows[..i]
                .iter()
                .any(|r| r.input == row.input && r.action == row.action);
            assert!(!twin, "{name}: {:?} twice", row.action);
        }
    }
}
