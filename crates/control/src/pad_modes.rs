//! Controllers whose pads change job with mode buttons, each mode sending
//! its own notes: which mode each side is in and what its pads then do.

use serde::{Deserialize, Serialize};

use crate::modifier::Modifiers;
use crate::{Action, Input, Mapping, MidiKind};

pub const PADS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PadModes {
    /// Per side of the controller, the modifier that holds its pad mode.
    #[serde(default)]
    pub modifiers: Vec<usize>,
    /// Per side, the MIDI channel its pads send on.
    #[serde(default)]
    pub channels: Vec<u8>,
    /// Mode `m` sends its first pad on note `m * stride`.
    #[serde(default)]
    pub stride: u8,
    /// The mode names, as printed on the controller.
    #[serde(default)]
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Panel {
    pub mode: usize,
    pub pads: [Option<Action>; PADS],
}

impl Panel {
    /// The deck the pads play on.
    pub fn deck(&self) -> Option<usize> {
        self.pads.iter().flatten().find_map(|&a| {
            let mut a = a;
            a.deck_mut().copied()
        })
    }
}

/// A deck's pad mode: what its eight pads do, on screen and on a
/// controller with pad modes of its own (the S4 MK2). One per deck, held by
/// the app; such a controller follows it and reports its own picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PadMode {
    /// Hot cues 1–4, the deck's stems on pads 5–8 (without stems, all
    /// eight hot cues).
    #[default]
    HotcuesStems,
    /// The eight hot cues.
    Hotcues,
    /// Pads 1–4 jump back by [`JUMP_BEATS`], pads 5–8 forward.
    BeatJump,
    /// The pads set loops of [`LOOP_BEATS`].
    Loops,
    /// The deck is frozen: the pads play eight slices of the region from
    /// where it was frozen, each while held.
    Freeze,
    /// The pads move the playhead (or the loop playing) by the small exact
    /// steps of [`MOVE_BEATS`]: back on pads 1–4, forward on pads 5–8.
    Move,
}

impl PadMode {
    /// In the order they are listed, and of the controller's pads that
    /// pick them (pad 5, the first remix slot button, picks Freeze, pad 6
    /// Move).
    pub const ALL: [Self; 6] = [
        Self::HotcuesStems,
        Self::Hotcues,
        Self::BeatJump,
        Self::Loops,
        Self::Freeze,
        Self::Move,
    ];

    /// Its place in [`Self::ALL`].
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&m| m == self).unwrap_or(0)
    }

    /// The mode at `index` in [`Self::ALL`].
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// Its name in the deck's pad mode list.
    pub fn name(self) -> &'static str {
        match self {
            Self::HotcuesStems => "Hot cues + stems",
            Self::Hotcues => "Hot cues",
            Self::BeatJump => "Beat jump",
            Self::Loops => "Loops",
            Self::Freeze => "Freeze",
            Self::Move => "Move",
        }
    }

    /// Its short name, on the deck's pad mode button.
    pub fn short_name(self) -> &'static str {
        match self {
            Self::HotcuesStems => "CUE+STEM",
            Self::Hotcues => "CUES",
            Self::BeatJump => "JUMP",
            Self::Loops => "LOOPS",
            Self::Freeze => "FREEZE",
            Self::Move => "MOVE",
        }
    }

    pub fn plays_hotcues(self) -> bool {
        matches!(self, Self::HotcuesStems | Self::Hotcues)
    }
}

/// What the pads of a controller with its own pad modes show on a deck, for
/// the deck's own pad row to mirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControllerPads {
    /// Hot cues; `upper` when its four colour pads play hot cues 5–8,
    /// `stems` when its other four play the deck's stems.
    Hotcues { upper: bool, stems: bool },
    /// Pads 1–4 jump back by [`JUMP_BEATS`], pads 5–8 forward.
    BeatJump,
    /// The pads set loops of [`LOOP_BEATS`].
    Loops,
    /// The pads play the eight slices of the frozen deck.
    Freeze,
    /// The pads move the playhead or the loop by [`MOVE_BEATS`].
    Move,
}

/// The beat jumps of the beat jump mode, pad by pad on each half.
pub const JUMP_BEATS: [f64; PADS / 2] = [1.0, 2.0, 4.0, 8.0];
/// Loop sizes in beats of the loops mode, pad by pad.
pub const LOOP_BEATS: [f64; PADS] = [1.0, 2.0, 4.0, 8.0, 0.25, 0.5, 16.0, 32.0];
/// The steps in beats of the move mode, pad by pad: back on pads 1–4 and
/// forward on pads 5–8, mirrored so the finest pair sits in the middle.
pub const MOVE_BEATS: [f64; PADS] = [
    -0.25, -0.125, -0.0625, -0.03125, 0.03125, 0.0625, 0.125, 0.25,
];

/// One pad of a deck's row while such a controller plays the deck.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RowPad {
    /// Hot cue `slot`; `reached` when the controller's colour pads play it.
    Hotcue { slot: usize, reached: bool },
    /// Mutes or unmutes stem `0`.
    Stem(usize),
    /// Jumps by this many beats, back when below zero.
    Jump(f64),
    /// Sets (or leaves) a loop of this many beats.
    Loop(f64),
    /// Plays slice `0` of the frozen deck while held.
    Slice(usize),
    /// Moves the playhead (or the loop playing) by this many beats, back
    /// when below zero.
    Move(f64),
}

impl RowPad {
    /// What the pad does on `deck`: what the controller's pad does.
    pub fn action(self, deck: usize) -> Action {
        match self {
            Self::Hotcue { slot, .. } => Action::Hotcue { deck, slot },
            Self::Stem(stem) => Action::Stem {
                deck,
                stem,
                part: crate::StemPart::Mute,
            },
            Self::Jump(beats) => Action::BeatJump { deck, beats },
            Self::Loop(beats) => Action::FastLoopSize { deck, beats },
            Self::Slice(slot) => Action::Slice { deck, slot },
            Self::Move(beats) => Action::PadMove { deck, beats },
        }
    }
}

impl ControllerPads {
    /// The pads of `mode` on a deck no such controller plays: hot cues 1–4
    /// on the colour pads, and the stems on the others when the deck has
    /// `stems` and the mode plays them.
    pub fn of_mode(mode: PadMode, stems: bool) -> Self {
        match mode {
            PadMode::HotcuesStems => Self::Hotcues {
                upper: false,
                stems,
            },
            PadMode::Hotcues => Self::Hotcues {
                upper: false,
                stems: false,
            },
            PadMode::BeatJump => Self::BeatJump,
            PadMode::Loops => Self::Loops,
            PadMode::Freeze => Self::Freeze,
            PadMode::Move => Self::Move,
        }
    }

    /// The deck's pad row as the controller's pads play it: the hot cues in
    /// their places (the stems on pads 5–8 while the controller plays
    /// them, the hot cues its colour pads play then on pads 1–4), or the
    /// beat jumps, or the loops.
    pub fn row(self) -> [RowPad; PADS] {
        let half = PADS / 2;
        std::array::from_fn(|pad| match self {
            Self::Hotcues { upper, stems: true } if pad < half => RowPad::Hotcue {
                slot: pad + if upper { half } else { 0 },
                reached: true,
            },
            Self::Hotcues { stems: true, .. } => RowPad::Stem(pad - half),
            // All eight pads play hot cues: no one bank to mark.
            Self::Hotcues { .. } => RowPad::Hotcue {
                slot: pad,
                reached: false,
            },
            Self::BeatJump if pad < half => RowPad::Jump(-JUMP_BEATS[pad]),
            Self::BeatJump => RowPad::Jump(JUMP_BEATS[pad - half]),
            Self::Loops => RowPad::Loop(LOOP_BEATS[pad]),
            Self::Freeze => RowPad::Slice(pad),
            Self::Move => RowPad::Move(MOVE_BEATS[pad]),
        })
    }
}

impl PadModes {
    /// The mode of one side and what its pads do, from the mappings on
    /// `port`.
    pub fn panel(
        &self,
        side: usize,
        modifiers: &Modifiers,
        mappings: &[Mapping],
        port: &str,
    ) -> Option<Panel> {
        let mode = self.mode(side, modifiers)?;
        self.pads(side, mode, mappings, port)
    }

    /// The mode one side of the controller is in.
    pub fn mode(&self, side: usize, modifiers: &Modifiers) -> Option<usize> {
        let modifier = *self.modifiers.get(side)?;
        Some(usize::from(*modifiers.0.get(modifier)?)).filter(|&m| m < self.names.len())
    }

    /// What the pads of one side do in `mode`.
    pub fn pads(
        &self,
        side: usize,
        mode: usize,
        mappings: &[Mapping],
        port: &str,
    ) -> Option<Panel> {
        let channel = *self.channels.get(side)?;
        if mode >= self.names.len() {
            return None;
        }
        let first = u8::try_from(mode).ok()?.checked_mul(self.stride)?;
        let pads = std::array::from_fn(|i| {
            let number = first.checked_add(u8::try_from(i).ok()?)?;
            let input = Input::Midi {
                channel,
                kind: MidiKind::Note,
                number,
            };
            mappings
                .iter()
                .find(|m| m.input == input && m.port.as_deref() == Some(port) && m.gate.is_empty())
                .map(|m| m.action)
        });
        Some(Panel { mode, pads })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MappingSet;

    #[test]
    fn each_side_shows_the_pads_of_its_mode() {
        let profile = crate::profile::for_port("DDJ-FLX4").unwrap();
        let modes = profile
            .pad_modes
            .clone()
            .expect("the FLX4 follows its pad modes");
        assert_eq!(modes.names.len(), 8);
        let mut set = MappingSet::default();
        set.add_profile(&profile, "DDJ-FLX4", "DDJ-FLX4");
        let mut modifiers = Modifiers::default();
        let hot_cue = modes
            .panel(0, &modifiers, &set.mappings, "DDJ-FLX4")
            .unwrap();
        assert_eq!(hot_cue.mode, 0);
        assert_eq!(hot_cue.pads[3], Some(Action::Hotcue { deck: 0, slot: 3 }));
        assert_eq!(hot_cue.deck(), Some(0));

        modifiers.0[modes.modifiers[0]] = 2;
        modifiers.0[modes.modifiers[1]] = 7;
        let jump = modes
            .panel(0, &modifiers, &set.mappings, "DDJ-FLX4")
            .unwrap();
        assert_eq!((jump.mode, &modes.names[jump.mode][..]), (2, "BEAT JUMP"));
        assert_eq!(jump.pads[0], Some(Action::BeatJumpPad { deck: 0, pad: 0 }));
        let key = modes
            .panel(1, &modifiers, &set.mappings, "DDJ-FLX4")
            .unwrap();
        assert_eq!(key.pads[7], Some(Action::KeyShiftPad { deck: 1, pad: 7 }));
        assert_eq!(key.deck(), Some(1));

        assert!(
            modes
                .panel(0, &modifiers, &set.mappings, "Other")
                .unwrap()
                .pads
                .iter()
                .all(Option::is_none)
        );
        assert_eq!(modes.panel(2, &modifiers, &set.mappings, "DDJ-FLX4"), None);
        let picked = modes.pads(0, 6, &set.mappings, "DDJ-FLX4").unwrap();
        assert_eq!(
            picked.pads[2],
            Some(Action::LoopSize {
                deck: 0,
                beats: 1.0
            }),
            "another mode, picked on screen"
        );
        assert_eq!(modes.pads(0, 8, &set.mappings, "DDJ-FLX4"), None);
    }

    #[test]
    fn there_are_six_pad_modes_freeze_the_fifth_and_move_the_sixth() {
        assert_eq!(PadMode::ALL.len(), 6);
        assert_eq!(PadMode::ALL[4], PadMode::Freeze);
        assert_eq!(PadMode::ALL[5], PadMode::Move);
        for (i, mode) in PadMode::ALL.into_iter().enumerate() {
            assert_eq!(mode.index(), i);
            assert_eq!(PadMode::from_index(i), Some(mode));
        }
        assert_eq!(PadMode::from_index(6), None);
        let names: std::collections::HashSet<_> = PadMode::ALL.map(PadMode::name).into();
        assert_eq!(names.len(), 6, "each its own name");
        assert!(!PadMode::Freeze.plays_hotcues());
    }

    #[test]
    fn a_deck_no_controller_plays_shows_its_mode_s_pads() {
        use PadMode::*;
        assert_eq!(
            ControllerPads::of_mode(HotcuesStems, true),
            ControllerPads::Hotcues {
                upper: false,
                stems: true
            }
        );
        let eight = ControllerPads::Hotcues {
            upper: false,
            stems: false,
        };
        assert_eq!(ControllerPads::of_mode(HotcuesStems, false), eight);
        assert_eq!(ControllerPads::of_mode(Hotcues, true), eight);
        assert_eq!(
            ControllerPads::of_mode(BeatJump, true),
            ControllerPads::BeatJump
        );
        assert_eq!(ControllerPads::of_mode(Loops, false), ControllerPads::Loops);
        assert_eq!(
            ControllerPads::of_mode(Freeze, true),
            ControllerPads::Freeze
        );
        assert_eq!(
            ControllerPads::Freeze.row(),
            std::array::from_fn(RowPad::Slice)
        );
        assert_eq!(
            RowPad::Slice(5).action(2),
            Action::Slice { deck: 2, slot: 5 }
        );
        assert_eq!(ControllerPads::of_mode(Move, true), ControllerPads::Move);
        assert_eq!(
            RowPad::Move(-0.25).action(1),
            Action::PadMove {
                deck: 1,
                beats: -0.25
            }
        );
    }

    #[test]
    fn the_move_steps_mirror_round_the_middle_finest_in_the_centre() {
        assert_eq!(
            MOVE_BEATS,
            [
                -1.0 / 4.0,
                -1.0 / 8.0,
                -1.0 / 16.0,
                -1.0 / 32.0,
                1.0 / 32.0,
                1.0 / 16.0,
                1.0 / 8.0,
                1.0 / 4.0
            ]
        );
        for pad in 0..PADS / 2 {
            assert_eq!(MOVE_BEATS[pad], -MOVE_BEATS[PADS - 1 - pad], "pad {pad}");
        }
        assert_eq!(ControllerPads::Move.row(), MOVE_BEATS.map(RowPad::Move));
    }

    #[test]
    fn the_deck_row_mirrors_each_controller_mode() {
        let cue = |slot, reached| RowPad::Hotcue { slot, reached };
        let hotcues = |upper, stems| ControllerPads::Hotcues { upper, stems }.row();
        let all = [0, 1, 2, 3, 4, 5, 6, 7].map(|s| cue(s, false));
        assert_eq!(hotcues(false, false), all, "all eight on cues: no marks");
        assert_eq!(hotcues(true, false), all);
        let stems = hotcues(true, true);
        assert_eq!(stems[..4], [4, 5, 6, 7].map(|s| cue(s, true)));
        assert_eq!(stems[4..], [0, 1, 2, 3].map(RowPad::Stem));
        assert_eq!(hotcues(false, true)[0], cue(0, true));
        let jumps = ControllerPads::BeatJump.row();
        assert_eq!(
            jumps,
            [-1.0, -2.0, -4.0, -8.0, 1.0, 2.0, 4.0, 8.0].map(RowPad::Jump)
        );
        assert_eq!(ControllerPads::Loops.row(), LOOP_BEATS.map(RowPad::Loop));
        assert_eq!(
            RowPad::Jump(-2.0).action(1),
            Action::BeatJump {
                deck: 1,
                beats: -2.0
            }
        );
        assert_eq!(
            RowPad::Stem(3).action(0),
            Action::Stem {
                deck: 0,
                stem: 3,
                part: crate::StemPart::Mute
            }
        );
    }
}
