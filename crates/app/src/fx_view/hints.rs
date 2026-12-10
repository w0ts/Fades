//! The tooltips of an effect's knobs and buttons: what each short label
//! does. Every effect an FX unit offers explains each of its knobs and
//! buttons; a label with no explanation shows as it is.

use fades_engine::{EffectKind, MixerFx};

use crate::i18n::tr;

/// Tooltip for the knob `label` of `kind`.
pub(super) fn param_hint(kind: EffectKind, label: &str) -> &str {
    knob_hint(kind, label).unwrap_or(label)
}

/// Tooltip for the button `label` of `kind`.
pub(super) fn button_hint(kind: EffectKind, label: &str) -> &str {
    switch_hint(kind, label).unwrap_or(label)
}

/// Tooltip for the AMOUNT knob of an effect.
pub(super) fn amount_hint() -> &'static str {
    tr("Amount: how much of this effect; one knob sets all of it")
}

/// Tooltip for the mixer's colour effect parameter knob while `fx` is
/// the channel's effect.
pub(crate) fn color_parameter_hint(fx: MixerFx) -> &'static str {
    match fx {
        MixerFx::Jet => tr("Parameter: how strongly the jet rings"),
        MixerFx::BitCrush => {
            tr("Parameter: how coarse the crush gets; past the middle fewer bits too")
        }
        MixerFx::ColorNoise => tr("Parameter: how loud the noise gets"),
        MixerFx::Pitch => tr("Parameter: how far the pitch can bend"),
        MixerFx::Space => tr("Parameter: how long the space rings on"),
        MixerFx::DubEcho => tr("Parameter: how long the echoes go on"),
        MixerFx::Sweep => tr("Parameter: the frequency the sweep's filters move to"),
        MixerFx::GateComp => tr("Parameter: how hard the gate and the compressor work"),
        _ => tr("Parameter: this effect has none; the knob does nothing here"),
    }
}

/// The knobs of the effects an FX unit offers, by the labels shown.
fn knob_hint(kind: EffectKind, label: &str) -> Option<&'static str> {
    use EffectKind as K;
    Some(match (kind, label) {
        (K::Delay, "TIME") => tr("Time: the beats between repeats"),
        (K::Delay, "FEEDB") => tr("Feedback: how many repeats; higher keeps them longer"),
        (K::Delay, "FILTER") => tr(
            "Filter on the repeats: left of the middle darker, right thinner; each repeat more so",
        ),
        (K::Chorus, "RATE") => tr("Rate: how fast the voices sway; with SYNC, in beats"),
        (K::Chorus, "DEPTH") => tr("Depth: how far the voices bend in pitch"),
        (K::Chorus, "WIDTH") => tr("Width: how far apart left and right sway; higher is wider"),
        (K::Reverb, "SIZE") => tr("Size: how large the room sounds and how late it answers"),
        (K::Reverb, "DECAY") => tr("Decay: how long the tail lasts"),
        (K::Reverb, "DAMP") => tr("Damping: higher makes the tail darker as it fades"),
        (K::SmoothGater, "RATE") => tr("Rate: the length of each gate step, in beats"),
        (K::SmoothGater, "SHAPE") => {
            tr("Shape: from a hard gate through soft edges to a short pluck")
        }
        (K::SmoothGater, "DEPTH") => tr("Depth: how far a closed step turns the sound down"),
        (K::Flanger | K::Phaser, "RATE") => {
            tr("Rate: one sweep, from 16 bars (left) to a sixteenth note (right)")
        }
        (K::Flanger | K::Phaser, "FEEDB") => tr("Feedback: higher makes the sweep ring stronger"),
        (K::Flanger | K::Phaser, "SPREAD") => {
            tr("Spread: moves the right side's sweep away from the left; higher is wider")
        }
        (K::Gater, "RATE") => tr("Rate: the gate step, from off (left) to an eighth of a beat"),
        (K::Gater, "SHAPE") => {
            tr("Shape: how long each step stays open; near the right, a fading tail")
        }
        (K::Gater, "NOISE") => tr("Noise: adds gated noise; its tone follows RATE"),
        (K::LoFi, "SRATE") => tr("Sample rate: higher holds each sample longer, rougher"),
        (K::LoFi, "SMOOTH") => tr("Smooth: rounds the steps between the held samples"),
        (K::LoFi, "BITS") => tr("Bits: higher keeps fewer levels, grainier"),
        (K::ReverseDelay, "BEAT") => tr("Beat: how long each backwards stretch is, in beats"),
        (K::ReverseDelay, "L/R") => tr(
            "Left/right: one side waits longer; left of the middle the right side, right of it the left",
        ),
        (K::ReverseDelay, "PAN") => tr(
            "Pan: bounces the repeats between the sides, faster further from the middle; off in the middle",
        ),
        _ => return None,
    })
}

/// The buttons of the effects an FX unit offers, by the labels shown.
fn switch_hint(kind: EffectKind, label: &str) -> Option<&'static str> {
    use EffectKind as K;
    Some(match (kind, label) {
        (K::Delay, "PING") => tr("Ping-pong: the repeats go left, right, left"),
        (K::Delay | K::Reverb, "FRZ") => tr("Freeze: holds what is sounding now"),
        (K::Chorus, "SYNC") => tr("Sync: RATE follows the beat"),
        (K::Reverb, "PRE") => tr("Pre-delay of a sixteenth note instead of one set by SIZE"),
        (K::SmoothGater, "PATT") => tr("Pattern: a 16-step rhythm instead of every step"),
        (K::SmoothGater, "OFF") => tr("Off-beat: swaps the open and closed steps"),
        (K::Flanger | K::Phaser | K::Gater | K::LoFi, "RST") => {
            tr("Reset: back to this effect's saved snapshot, or its defaults")
        }
        (K::Flanger | K::Phaser, "UP") => {
            tr("Up: turns the sweep around, so it starts from the other end")
        }
        (K::Flanger | K::Phaser, "FR.R") => {
            tr("Free rate: RATE turns smoothly and runs free of the beat")
        }
        (K::Gater, "STT") => tr("Stutter: gates in steps of three quarters of a beat"),
        (K::Gater, "MTE") => tr("Mute: the music goes quiet, only the gated noise stays"),
        (K::LoFi, "SPR") => tr("Spread: the right side samples between the left's, wider"),
        (K::ReverseDelay, "LOW CUT") => tr("Low cut: no bass goes into the delay"),
        (K::ReverseDelay, "HI CUT") => tr("High cut: no highs go into the delay"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_knob_and_button_of_every_effect_is_explained() {
        for kind in EffectKind::ALL {
            let info = kind.info();
            for label in info.params.into_iter().filter(|l| !l.is_empty()) {
                let hint = param_hint(kind, label);
                assert!(hint.len() > label.len() + 8, "{kind:?} {label}: {hint}");
            }
            for label in info.buttons.into_iter().filter(|l| !l.is_empty()) {
                let hint = button_hint(kind, label);
                assert!(hint.len() > label.len() + 8, "{kind:?} {label}: {hint}");
            }
        }
    }

    #[test]
    fn a_label_keeps_its_meaning_per_effect() {
        // DEPTH and RATE mean something else on each effect.
        assert_ne!(
            param_hint(EffectKind::Chorus, "RATE"),
            param_hint(EffectKind::Gater, "RATE")
        );
        assert_eq!(param_hint(EffectKind::Flanger, "DEPTH"), "DEPTH");
        assert_eq!(button_hint(EffectKind::Gater, "PATT"), "PATT");
    }

    #[test]
    fn every_colour_effect_explains_its_parameter() {
        for fx in MixerFx::ALL.into_iter().filter(|fx| fx.is_color()) {
            assert!(
                color_parameter_hint(fx).starts_with("Parameter: "),
                "{fx:?}"
            );
        }
        assert!(color_parameter_hint(MixerFx::KeyTune).contains("none"));
        assert!(!color_parameter_hint(MixerFx::Pitch).contains("none"));
    }
}
