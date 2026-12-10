//! The waveform's palettes: a few that look clearly apart, and Custom (the
//! user's own three colours). Picked in the waveform's right-click menu.
//!
//! Earlier versions offered many more; a saved name of one of those reads
//! as the kept palette closest to it ([`WavePalette::from_name`]).

use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};

use crate::theme::Theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "String")]
pub enum WavePalette {
    /// Blue lows, orange mids, white highs.
    Tricolor,
    /// Red, magenta and cyan: every band its own hue.
    #[default]
    Spectrum,
    /// Warm: red, orange and pale yellow.
    Fire,
    /// Cool, close to one hue: deep blue to near white.
    Ice,
    Custom,
}

impl WavePalette {
    pub const ALL: [Self; 5] = [
        Self::Tricolor,
        Self::Spectrum,
        Self::Fire,
        Self::Ice,
        Self::Custom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Tricolor => "Tricolor",
            Self::Spectrum => "Spectrum",
            Self::Fire => "Fire",
            Self::Ice => "Ice",
            Self::Custom => "Custom",
        }
    }

    /// The palette a saved name reads as: a kept one as itself, one of the
    /// earlier palettes as the kept one of the closest colours (warm ones
    /// Fire, blue and grey ones Ice, many-hued ones Spectrum), anything
    /// else the default.
    pub fn from_name(name: &str) -> Self {
        match name {
            "Spectrum" | "Rgb" | "Neon" | "Aurora" | "Candy" => Self::Spectrum,
            "Fire" | "Infrared" | "Sunset" | "Vintage" | "Gold" => Self::Fire,
            "Ice" | "Ocean" | "Ultraviolet" | "Violet" | "XRay" | "Grey" => Self::Ice,
            "Custom" => Self::Custom,
            // "Tricolor", "Lime" and "Theme" (blue and green lows and
            // mids), or a name of a later version.
            _ => Self::Tricolor,
        }
    }

    #[allow(clippy::unreadable_literal)]
    pub fn colors(self, _theme: &Theme, custom: [[u8; 3]; 3]) -> [Color32; 3] {
        let rgb = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
        let hex = |[l, m, h]: [u32; 3]| [rgb(l), rgb(m), rgb(h)];
        match self {
            Self::Tricolor => hex([0x2D6CFF, 0xFF9A2E, 0xF4F4F4]),
            Self::Spectrum => hex([0xFF3D14, 0xE83CF0, 0x34E3C4]),
            Self::Fire => hex([0xC81D25, 0xFF7B1C, 0xFFE9A8]),
            Self::Ice => hex([0x123A7A, 0x5AB4F5, 0xF2FAFF]),
            Self::Custom => custom.map(|[r, g, b]| Color32::from_rgb(r, g, b)),
        }
    }
}

impl From<String> for WavePalette {
    fn from(name: String) -> Self {
        Self::from_name(&name)
    }
}

/// The decks' palette and the custom colours, for the right-click menu's
/// swatches (set every frame from the settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PaletteChoice {
    pub palette: WavePalette,
    pub custom: [[u8; 3]; 3],
}

impl PaletteChoice {
    fn id() -> egui::Id {
        egui::Id::unique("fades-wave-palette")
    }

    pub fn get(ctx: &egui::Context) -> Self {
        ctx.data(|d| d.get_temp(Self::id())).unwrap_or_default()
    }

    pub fn set(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(Self::id(), self));
    }
}

/// A small made-up waveform in the three colours, as a palette's sample.
pub fn paint_swatch(painter: &egui::Painter, rect: egui::Rect, [low, mid, high]: [Color32; 3]) {
    let mid_y = rect.center().y;
    let half = rect.height() / 2.0;
    let mut x = rect.left();
    let mut i = 0.0f32;
    while x < rect.right() {
        let beat = (i * 0.21).sin().abs();
        let levels = [
            0.35 + 0.6 * beat.powi(6),
            0.3 + 0.25 * (i * 0.9).sin().abs(),
            0.18 + 0.12 * (i * 2.3).cos().abs(),
        ];
        for (level, c) in levels.into_iter().zip([low, mid, high]) {
            painter.line_segment(
                [
                    egui::pos2(x, mid_y - level * half),
                    egui::pos2(x, mid_y + level * half),
                ],
                egui::Stroke::new(1.0, c),
            );
        }
        x += 1.0;
        i += 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_earlier_palette_reads_as_a_kept_one() {
        use WavePalette::{Custom, Fire, Ice, Spectrum, Tricolor};
        for (name, kept) in [
            ("Tricolor", Tricolor),
            ("Spectrum", Spectrum),
            ("Fire", Fire),
            ("Ice", Ice),
            ("Custom", Custom),
            ("Ultraviolet", Ice),
            ("Infrared", Fire),
            ("XRay", Ice),
            ("Rgb", Spectrum),
            ("Ocean", Ice),
            ("Lime", Tricolor),
            ("Sunset", Fire),
            ("Neon", Spectrum),
            ("Violet", Ice),
            ("Aurora", Spectrum),
            ("Vintage", Fire),
            ("Candy", Spectrum),
            ("Gold", Fire),
            ("Grey", Ice),
            ("Theme", Tricolor),
            ("Hologram", Tricolor),
            ("", Tricolor),
        ] {
            assert_eq!(WavePalette::from_name(name), kept, "{name}");
            let json = format!("\"{name}\"");
            assert_eq!(serde_json::from_str::<WavePalette>(&json).unwrap(), kept);
        }
    }

    #[test]
    fn kept_palettes_save_under_their_own_names() {
        for p in WavePalette::ALL {
            let text = serde_json::to_string(&p).unwrap();
            assert_eq!(serde_json::from_str::<WavePalette>(&text).unwrap(), p);
            assert_eq!(WavePalette::from_name(text.trim_matches('"')), p);
        }
        assert!(
            serde_json::from_str::<WavePalette>("3").is_err(),
            "not a name"
        );
    }
}
