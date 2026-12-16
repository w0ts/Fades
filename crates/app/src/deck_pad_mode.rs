//! A deck's pad mode, the one source of what its eight pads do: the deck's
//! pad mode list, its pad row and a controller with pad modes of its own
//! (the S4 MK2) all follow it.
//!
//! - A pick on screen (or a mapped `PadMode`) sets it; the controller is
//!   sent the new mode.
//! - A pick on the controller is seen as a change of the controller's mode
//!   and taken; a controller seen for the first time gives its mode.
//! - Freeze is the mode in which the deck is frozen: entering it freezes
//!   the deck, leaving it ends the freeze, and a freeze the deck ends on
//!   its own (a jump away, a new track) goes back to the mode before.

use fades_control::pad_modes::PadMode;

use crate::toolkit::{Icon, button::PadIcon};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckPadMode {
    mode: PadMode,
    /// The mode Freeze goes back to.
    before_freeze: PadMode,
    /// The controller's mode as last seen (or sent).
    controller: Option<PadMode>,
    /// Whether the deck was frozen at the last look.
    frozen: bool,
}

impl Default for DeckPadMode {
    /// All eight pads on hot cues, as a deck without a controller had them.
    fn default() -> Self {
        Self {
            mode: PadMode::Hotcues,
            before_freeze: PadMode::Hotcues,
            controller: None,
            frozen: false,
        }
    }
}

/// What following the controller asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Follow {
    /// Freeze switched on (`true`) or off.
    pub freeze: Option<bool>,
    /// The mode to send to the controller.
    pub send: Option<PadMode>,
}

impl DeckPadMode {
    /// A deck starting on the saved `mode` (`kept`).
    pub fn starting(mode: PadMode) -> Self {
        let mode = if mode == PadMode::Freeze {
            Self::default().mode
        } else {
            mode
        };
        Self {
            mode,
            before_freeze: mode,
            ..Self::default()
        }
    }

    /// The mode to save for the next launch: a freeze does not outlive the
    /// session, so Freeze keeps the mode before it.
    pub fn kept(self) -> PadMode {
        if self.mode == PadMode::Freeze {
            self.before_freeze
        } else {
            self.mode
        }
    }

    pub fn mode(self) -> PadMode {
        self.mode
    }

    /// Picks `mode`: `Some(on)` when the deck's freeze must be switched.
    pub fn pick(&mut self, mode: PadMode) -> Option<bool> {
        let was = std::mem::replace(&mut self.mode, mode);
        if was == mode {
            None
        } else if mode == PadMode::Freeze {
            self.before_freeze = was;
            Some(true)
        } else {
            (was == PadMode::Freeze).then_some(false)
        }
    }

    /// The mode a freeze switch goes to: Freeze, or back from it.
    pub fn freeze_toggled(self) -> PadMode {
        if self.mode == PadMode::Freeze {
            self.before_freeze
        } else {
            PadMode::Freeze
        }
    }

    /// Whether the deck is frozen now: a freeze ended by the deck leaves
    /// Freeze; one started some other way enters it.
    pub fn follow_engine(&mut self, frozen: bool) {
        let was = std::mem::replace(&mut self.frozen, frozen);
        if was && !frozen && self.mode == PadMode::Freeze {
            self.mode = self.before_freeze;
        } else if !was && frozen && self.mode != PadMode::Freeze {
            self.before_freeze = self.mode;
            self.mode = PadMode::Freeze;
        }
    }

    /// The controller's mode now (`None` without one): a change there is
    /// taken, a change here is sent.
    pub fn follow_controller(&mut self, seen: Option<PadMode>) -> Follow {
        let Some(seen) = seen else {
            self.controller = None;
            return Follow::default();
        };
        if self.controller.replace(seen) != Some(seen) {
            return Follow {
                freeze: self.pick(seen),
                send: None,
            };
        }
        if seen == self.mode {
            return Follow::default();
        }
        self.controller = Some(self.mode);
        Follow {
            freeze: None,
            send: Some(self.mode),
        }
    }
}

/// The deck's pad mode list: each mode with its name.
pub fn options() -> impl Iterator<Item = (PadMode, &'static str)> {
    PadMode::ALL.into_iter().map(|m| (m, m.name()))
}

/// The icon the deck's pad mode picker shows for `mode`.
pub fn icon(mode: PadMode) -> Icon {
    match mode {
        PadMode::HotcuesStems => Icon::Pad(PadIcon::HotcuesStems),
        PadMode::Hotcues => Icon::Pad(PadIcon::Hotcues),
        PadMode::BeatJump => Icon::Pad(PadIcon::BeatJump),
        PadMode::Loops => Icon::Pad(PadIcon::Loops),
        PadMode::Freeze => Icon::Pad(PadIcon::Freeze),
        PadMode::Move => Icon::Pad(PadIcon::Move),
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_saved_mode_comes_back_and_a_freeze_does_not() {
        let mut d = DeckPadMode::starting(PadMode::Loops);
        assert_eq!(d.mode(), PadMode::Loops);
        assert_eq!(d.kept(), PadMode::Loops);
        assert_eq!(d.pick(PadMode::Freeze), Some(true));
        assert_eq!(d.kept(), PadMode::Loops, "Freeze saves the mode before it");
        let start = DeckPadMode::starting(PadMode::Freeze);
        assert_eq!(
            start.mode(),
            DeckPadMode::default().mode(),
            "never starts frozen"
        );
    }

    use super::*;
    use PadMode::*;

    #[test]
    fn each_mode_has_an_icon_of_its_own_unlike_the_panel_tabs() {
        let icons: Vec<Icon> = PadMode::ALL.into_iter().map(icon).collect();
        for (n, a) in icons.iter().enumerate() {
            assert!(!icons[n + 1..].contains(a), "{a:?} twice");
            assert!(
                ![Icon::MoveArrows, Icon::CueMarker, Icon::BeatGrid].contains(a),
                "{a:?} is a panel tab's"
            );
        }
    }

    #[test]
    fn the_list_has_the_six_modes_in_order() {
        let names: Vec<_> = options().map(|(_, n)| n).collect();
        assert_eq!(
            names,
            [
                "Hot cues + stems",
                "Hot cues",
                "Beat jump",
                "Loops",
                "Freeze",
                "Move"
            ]
        );
    }

    #[test]
    fn freeze_switches_on_entering_and_off_leaving() {
        let mut m = DeckPadMode::default();
        assert_eq!(m.mode(), Hotcues);
        assert_eq!(m.pick(Hotcues), None);
        assert_eq!(m.pick(Loops), None);
        assert_eq!(m.pick(Freeze), Some(true));
        assert_eq!(m.pick(Freeze), None, "already");
        assert_eq!(m.freeze_toggled(), Loops, "back to the mode before");
        assert_eq!(m.pick(BeatJump), Some(false));
        assert_eq!(m.freeze_toggled(), Freeze);
    }

    #[test]
    fn a_freeze_the_deck_ends_goes_back_to_the_mode_before() {
        let mut m = DeckPadMode::default();
        m.pick(Move);
        m.pick(Freeze);
        m.follow_engine(false);
        assert_eq!(m.mode(), Freeze, "not frozen yet: still entering");
        m.follow_engine(true);
        assert_eq!(m.mode(), Freeze);
        m.follow_engine(false);
        assert_eq!(m.mode(), Move, "a jump away ended it");
        m.follow_engine(true);
        assert_eq!(m.mode(), Freeze, "frozen some other way");
        m.pick(Hotcues);
        m.follow_engine(true);
        assert_eq!(m.mode(), Hotcues, "the deck still frozen this frame");
        m.follow_engine(false);
        assert_eq!(m.mode(), Hotcues);
    }

    #[test]
    fn the_controller_s_picks_are_taken_and_the_screen_s_sent() {
        let mut m = DeckPadMode::default();
        assert_eq!(m.follow_controller(None), Follow::default());
        let first = m.follow_controller(Some(HotcuesStems));
        assert_eq!(first, Follow::default(), "first seen: its mode is taken");
        assert_eq!(m.mode(), HotcuesStems);
        assert_eq!(m.follow_controller(Some(HotcuesStems)), Follow::default());

        assert_eq!(m.pick(BeatJump), None);
        let sent = m.follow_controller(Some(HotcuesStems));
        assert_eq!(sent.send, Some(BeatJump), "picked on screen: sent");
        assert_eq!(m.follow_controller(Some(BeatJump)), Follow::default());

        let picked = m.follow_controller(Some(Freeze));
        assert_eq!(
            picked,
            Follow {
                freeze: Some(true),
                send: None
            },
            "picked on the controller: taken, the deck frozen"
        );
        assert_eq!(m.mode(), Freeze);
        let left = m.follow_controller(Some(Loops));
        assert_eq!(left.freeze, Some(false));
        assert_eq!(m.mode(), Loops);

        assert_eq!(m.follow_controller(None), Follow::default(), "unplugged");
        m.pick(Hotcues);
        m.follow_controller(Some(Move));
        assert_eq!(m.mode(), Move, "plugged again: the controller's mode");
    }
}
