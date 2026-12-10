//! The S4 controllers' own options, switched on and off on their settings
//! page and handed to the driver with the feedback.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct S4Options {
    /// A double tap of a side's SHIFT flips its colour pads between hot cues
    /// 1–4 and 5–8; a tap then a hold opens the pad mode selector (S4 MK2:
    /// `kontrol::s4mk2::pad_mode`).
    #[serde(alias = "pad_mode_select")]
    pub shift_flip: bool,
    /// While SIZE, UNDO, REC or PLAY is held, a channel's CUE button picks
    /// what that channel's FX knob plays (S4 MK2). Off, those four buttons
    /// run the loop recorder without SHIFT.
    pub fx_picker: bool,
    /// Touching the top of a jog wheel holds the track to scratch. Off (the
    /// default), the wheel only bends the tempo, as when it is turned by its
    /// edge.
    pub jog_touch: bool,
}

impl Default for S4Options {
    fn default() -> Self {
        Self {
            shift_flip: true,
            fx_picker: true,
            jog_touch: false,
        }
    }
}

/// Whether the controller named `name` is an S4 (MK1, MK2 or MK3): it has
/// touch wheels and takes [`S4Options::jog_touch`].
pub fn is_s4(name: &str) -> bool {
    [
        crate::s4mk3::NAME,
        crate::kontrol::s4mk2::NAME,
        crate::kontrol::s4mk1::NAME,
    ]
    .contains(&name)
}

/// Whether the controller named `name` takes the pad mode picker and the FX
/// picker (the S4 MK2).
pub fn has_pickers(name: &str) -> bool {
    name == crate::kontrol::s4mk2::NAME
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_saved_before_one_existed_read_with_its_default() {
        let old: S4Options = serde_json::from_str(r#"{"fx_picker":false}"#).expect("reads");
        assert_eq!(
            old,
            S4Options {
                fx_picker: false,
                ..S4Options::default()
            }
        );
        let all = S4Options::default();
        assert!(all.shift_flip && all.fx_picker && !all.jog_touch);
        let renamed: S4Options =
            serde_json::from_str(r#"{"pad_mode_select":false}"#).expect("reads");
        assert!(!renamed.shift_flip, "the name of an earlier build");
    }
}
