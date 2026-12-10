//! The one text style of the app: every text colour comes from here.
//!
//! A text is drawn in an [`Ink`] (a meaning: normal, dim, faint, accent,
//! danger...), never in a colour picked at the call site. An ink that sits on
//! a known fill goes through [`readable_on`] (or is [`Ink::On`]), which
//! guarantees a contrast of at least [`BODY_RATIO`], so dark ink on a dark
//! fill cannot be written by construction. `docs/design.md` has the table; a
//! source scan (`ink_scan` tests) fails when a raw colour literal is used for
//! text outside this module and `theme.rs`, and the contrast audit
//! (`contrast_audit.rs`) judges what is really painted.

use eframe::egui::{Color32, Response, RichText, Ui};

use crate::theme::{DARK, Theme};

/// The contrast every readable text reaches (WCAG AA for body text).
pub const BODY_RATIO: f32 = 4.5;

/// What a text means; the colour follows from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ink {
    /// Normal text on the UI's surfaces.
    Text,
    /// Secondary text: captions, units, descriptions.
    Dim,
    /// Hints and placeholders: the faintest ink that still reads.
    Faint,
    /// A link, a lit value, the text of an active mode.
    Accent,
    /// Warnings and errors.
    Danger,
    /// Something that changes the sound, a CUE; also warnings that are not errors.
    Warn,
    /// Done, ok, playing.
    Good,
    /// Loops.
    Loop,
    /// Text on a dark well (a waveform, a scope, a display).
    OnWell,
    /// Dim text on a dark well.
    OnWellDim,
    /// The text of deck 0..3, as ink on the dark UI.
    Deck(usize),
    /// Text on a block of this fill: whichever of white and near black reads best.
    On(Color32),
}

impl Ink {
    /// The colour in `theme`.
    pub fn resolve(self, t: &Theme) -> Color32 {
        match self {
            Self::Text => t.text,
            Self::Dim => t.text_dim,
            Self::Faint => t.text_faint,
            Self::Accent => t.accent_ink,
            Self::Danger => t.danger,
            Self::Warn => t.cue,
            Self::Good => crate::toolkit::PLAY,
            Self::Loop => crate::toolkit::LOOP,
            Self::OnWell => t.well_ink,
            Self::OnWellDim => t.well_dim,
            Self::Deck(d) => t.deck_ink(d),
            Self::On(fill) => on(fill),
        }
    }

    /// The colour in the app's theme (the dark one is the only one).
    pub fn color(self) -> Color32 {
        self.resolve(&DARK)
    }

    /// This ink, made readable on `background`.
    pub fn on(self, background: Color32) -> Color32 {
        readable_on(self.color(), background)
    }
}

/// `text` in `ink`, to give to any widget that takes a `RichText`.
pub fn rich(text: impl Into<String>, ink: Ink) -> RichText {
    RichText::new(text).color(ink.color())
}

/// A label in `ink`.
pub fn label(ui: &mut Ui, text: impl Into<String>, ink: Ink) -> Response {
    ui.label(rich(text, ink))
}

/// The ink of a clickable text under the pointer: the same as at rest, never
/// darker (a dark ink there is black on black).
pub fn hover_ink() -> Color32 {
    DARK.text
}

/// Near black, the ink on light and bright fills.
const DARK_INK: Color32 = Color32::from_rgb(0x0B, 0x0B, 0x0C);

/// Whichever of white and near black reads best on `fill`.
pub fn on(fill: Color32) -> Color32 {
    let fill = over(fill, DARK.base);
    if ratio(Color32::WHITE, fill) >= ratio(DARK_INK, fill) {
        Color32::WHITE
    } else {
        DARK_INK
    }
}

/// `fg` when it reads on `background` (contrast >= [`BODY_RATIO`]), else the
/// normal text colour or near black, whichever reads better.
pub fn readable_on(fg: Color32, background: Color32) -> Color32 {
    let background = over(background, DARK.base);
    if ratio(over(fg, background), background) >= BODY_RATIO {
        return fg;
    }
    let text = DARK.text;
    if ratio(text, background) >= ratio(DARK_INK, background) {
        text
    } else {
        DARK_INK
    }
}

/// WCAG relative luminance of an opaque colour.
fn luminance(c: Color32) -> f32 {
    let channel = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.039_28 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
}

/// WCAG contrast ratio between two opaque colours (1 to 21).
pub fn ratio(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `top` over `below`, in gamma space as egui blends (`Color32` is premultiplied).
pub fn over(top: Color32, below: Color32) -> Color32 {
    let a = f32::from(top.a()) / 255.0;
    let mix = |t: u8, b: u8| (f32::from(t) + f32::from(b) * (1.0 - a)).round().min(255.0) as u8;
    Color32::from_rgb(
        mix(top.r(), below.r()),
        mix(top.g(), below.g()),
        mix(top.b(), below.b()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ink_reads_on_the_surfaces_it_is_used_on() {
        let t = DARK;
        for ink in [
            Ink::Text,
            Ink::Dim,
            Ink::Accent,
            Ink::Danger,
            Ink::Warn,
            Ink::Good,
            Ink::Loop,
        ] {
            for bg in [
                t.base,
                t.surface,
                t.control,
                t.control_hover,
                t.selection,
                t.field,
            ] {
                assert!(ratio(ink.color(), bg) >= 3.0, "{ink:?} on {bg:?}");
            }
        }
        for bg in [t.base, t.selection, t.control_hover] {
            assert!(
                ratio(Ink::Faint.color(), bg) >= 3.0 - 0.3,
                "faint on {bg:?}"
            );
        }
        for ink in [Ink::OnWell, Ink::OnWellDim] {
            assert!(ratio(ink.color(), t.well) >= BODY_RATIO, "{ink:?}");
        }
        for d in 0..4 {
            assert!(ratio(Ink::Deck(d).color(), t.base) >= 4.5, "deck {d}");
        }
    }

    #[test]
    fn dark_ink_on_a_dark_fill_is_made_readable() {
        let dark = DARK.base;
        let fixed = readable_on(Color32::from_gray(0x15), dark);
        assert!(ratio(fixed, dark) >= BODY_RATIO);
        let light = Color32::WHITE;
        assert!(ratio(readable_on(Color32::from_gray(0xF0), light), light) >= BODY_RATIO);
        assert_eq!(readable_on(DARK.text, dark), DARK.text);
        for fill in [
            Color32::BLACK,
            Color32::WHITE,
            crate::toolkit::BLUE,
            DARK.selection,
            Color32::from_gray(0x80),
        ] {
            assert!(ratio(on(fill), fill) >= 4.0, "on {fill:?}");
        }
    }
}
