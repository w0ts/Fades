//! The interface toolkit: dark panels separated by gaps, hardware-like knobs
//! and faders, flat buttons that light up in their colour, and the deck
//! readouts. One palette for now ([`Palette::STUDIO`]); themes come later.
//!
//! Open the gallery of every piece with `FADES_GALLERY=1`.

pub mod button;
mod cue_strip;
pub mod drag;
mod fader;
mod gallery;
pub mod knob;
pub mod level;
pub mod page;
mod panel;
mod picture;
pub mod popup;
mod readout;
pub mod tabs;
pub mod value;

pub use button::{Button, Icon, Lit, Role};
pub use cue_strip::cue_strip;
pub use fader::{Fader, WIDTH as FADER_WIDTH};
pub use gallery::Gallery;
pub use knob::Knob;
pub use level::Level;
pub use panel::{label, panel};
pub use picture::{Picture, paint_picture};
pub use readout::{DeckInfo, deck_header};

use eframe::egui::{Color32, FontFamily, FontId, Pos2, vec2};

/// The colour language has two colours (blue, orange), red for warnings and
/// greys for everything else. See `docs/design.md`.
pub const BLUE: Color32 = Color32::from_rgb(0x2F, 0x7B, 0xFF);
pub const ORANGE: Color32 = Color32::from_rgb(0xFF, 0x7A, 0x1A);
/// Loops: the loop size, the loop switch, and the loop on the waveforms.
pub const LOOP: Color32 = Color32::from_rgb(0xA3, 0xD9, 0x4F);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Behind the panels: the gaps between them read as the separators.
    pub window: Color32,
    pub panel: Color32,
    /// Waveforms, cover placeholders, fader slots.
    pub well: Color32,
    /// A button at rest, under the pointer and pressed.
    pub control: Color32,
    pub control_hover: Color32,
    pub control_press: Color32,
    /// Knob and fader caps, and their darker edge.
    pub cap: Color32,
    pub cap_top: Color32,
    pub cap_edge: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    /// Blue: a mode or state that is on (sync, master, keylock, crossfader
    /// side, headphone cue, selected loop size) and PLAY.
    pub lit: Color32,
    /// Orange: whatever changes the sound (effects, filter, mixer FX) and CUE.
    pub sound: Color32,
    pub play: Color32,
    pub cue: Color32,
    /// Red: warnings only (EQ kill, limiter working, clipping).
    pub danger: Color32,
    /// Only to say which deck something belongs to, never on controls.
    pub decks: [Color32; 4],
}

impl Palette {
    pub const STUDIO: Self = Self {
        window: Color32::from_rgb(0x0A, 0x0A, 0x0B),
        panel: crate::theme::DARK.surface,
        well: Color32::from_rgb(0x0B, 0x0B, 0x0D),
        control: Color32::from_rgb(0x34, 0x34, 0x38),
        control_hover: Color32::from_rgb(0x42, 0x42, 0x47),
        control_press: Color32::from_rgb(0x2A, 0x2A, 0x2E),
        cap: Color32::from_rgb(0x2C, 0x2C, 0x30),
        cap_top: Color32::from_rgb(0x3A, 0x3A, 0x3F),
        cap_edge: Color32::from_rgb(0x0E, 0x0E, 0x10),
        text: Color32::from_rgb(0xED, 0xED, 0xEF),
        text_dim: Color32::from_rgb(0xA3, 0xA3, 0xA9),
        text_faint: Color32::from_rgb(0x6C, 0x6C, 0x73),
        lit: BLUE,
        sound: ORANGE,
        play: BLUE,
        cue: ORANGE,
        danger: Color32::from_rgb(0xFF, 0x62, 0x59),
        decks: crate::theme::DECKS,
    };

    pub fn deck(&self, deck: usize) -> Color32 {
        self.decks[deck % self.decks.len()]
    }
}

/// The palette in use. A single one until themes are brought over.
pub fn palette() -> &'static Palette {
    &Palette::STUDIO
}

/// Running text and labels: the sans face.
pub fn sans(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Numbers that must not jump as digits change: the mono face.
pub fn digits(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// Text that reads on a filled block of `fill`.
pub fn ink_on(fill: Color32) -> Color32 {
    crate::theme::Theme::on(fill)
}

/// Points along a circle from angle `from` to `to` (radians), for knob arcs.
pub fn arc(centre: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    let steps = (((to - from) / drag::SWEEP) * 48.0).ceil().max(1.0) as usize;
    (0..=steps)
        .map(|i| {
            let a = from + (to - from) * i as f32 / steps as f32;
            centre + vec2(a.cos(), a.sin()) * radius
        })
        .collect()
}

/// A colour dimmed towards black by `amount` (0 = unchanged, 1 = black).
pub fn darker(color: Color32, amount: f32) -> Color32 {
    let keep = 1.0 - amount.clamp(0.0, 1.0);
    let scale = |c: u8| (f32::from(c) * keep).round() as u8;
    Color32::from_rgb(scale(color.r()), scale(color.g()), scale(color.b()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darker_scales_towards_black_and_keeps_bounds() {
        let c = Color32::from_rgb(200, 100, 50);
        assert_eq!(darker(c, 0.0), c);
        assert_eq!(darker(c, 0.5), Color32::from_rgb(100, 50, 25));
        assert_eq!(darker(c, 2.0), Color32::BLACK);
    }

    #[test]
    fn decks_wrap_around_the_palette() {
        let p = palette();
        assert_eq!(p.deck(4), p.deck(0));
    }
}
