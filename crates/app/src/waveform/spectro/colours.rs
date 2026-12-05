//! The spectrogram modes' colours, from the waveform's palette: a colour
//! per band for the Spectrogram mode, a ramp by level for the Full
//! spectrogram.

use eframe::egui::{Color32, Rgba};
use fades_analysis::spectrogram::BANDS;

use crate::waveform::vivid;

/// The brightness of a silent band inside the outline (1: its full
/// colour), so the outline still shows where only some bands sound.
pub const LEAST_BRIGHT: f32 = 0.28;

/// The ramp's luminance (linear) at levels 0, 85, 170 and 255: rising,
/// with about even steps to the eye, the last short of white.
const RAMP_LUMINANCE: [f32; 4] = [0.0, 0.045, 0.24, 0.78];

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    a * (1.0 - t) + b * t
}

/// The light of a colour (linear, 0..1).
pub fn luminance(c: Rgba) -> f32 {
    0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
}

/// Each band's colour, bass first: the palette's low, mid and high
/// colours blended along the bands, at full brightness.
pub fn band_hues(colors: [Color32; 3]) -> [Color32; BANDS] {
    let [low, mid, high] = colors.map(Rgba::from);
    std::array::from_fn(|b| {
        let f = b as f32 / (BANDS - 1) as f32;
        let blend = if f < 0.5 {
            mix(low, mid, f * 2.0)
        } else {
            mix(mid, high, f * 2.0 - 1.0)
        };
        vivid(Color32::from(blend.to_opaque()))
    })
}

/// A band of colour `hue` at `level`: dim when silent, its full colour
/// at full scale.
pub fn shade(hue: Color32, level: u8) -> Color32 {
    let k = LEAST_BRIGHT + (1.0 - LEAST_BRIGHT) * f32::from(level) / 255.0;
    let [r, g, b, _] = hue.to_array();
    let scale = |v: u8| (f32::from(v) * k).round() as u8;
    Color32::from_rgb(scale(r), scale(g), scale(b))
}

/// `colour`'s hue at luminance `target`: scaled, and mixed with white
/// where scaling alone cannot get that light.
fn at_luminance(colour: Color32, target: f32) -> Rgba {
    let c = Rgba::from(vivid(colour));
    let light = luminance(c);
    if light <= 1e-6 {
        return Rgba::from_gray(target);
    }
    let k = target / light;
    let clamped = Rgba::from_rgb(
        (c.r() * k).min(1.0),
        (c.g() * k).min(1.0),
        (c.b() * k).min(1.0),
    );
    let reached = luminance(clamped);
    if reached >= target || reached >= 1.0 {
        return clamped;
    }
    mix(clamped, Rgba::WHITE, (target - reached) / (1.0 - reached))
}

/// The colour of each level for the Full spectrogram: transparent at
/// silence (the well shows), then the palette's low, mid and high colours,
/// each lighter than the one before, so the level reads as brightness
/// whatever the palette.
pub fn ramp(colors: [Color32; 3]) -> [Color32; 256] {
    let stops = [
        Rgba::TRANSPARENT,
        at_luminance(colors[0], RAMP_LUMINANCE[1]),
        at_luminance(colors[1], RAMP_LUMINANCE[2]),
        at_luminance(colors[2], RAMP_LUMINANCE[3]),
    ];
    std::array::from_fn(|level| {
        let x = level as f32 / 255.0 * 3.0;
        let i = (x.floor() as usize).min(2);
        Color32::from(mix(stops[i], stops[i + 1], x - i as f32))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::waveform::WavePalette;

    fn palettes() -> impl Iterator<Item = [Color32; 3]> {
        let theme = crate::theme::DARK;
        WavePalette::ALL
            .into_iter()
            .map(move |p| p.colors(&theme, [[255, 0, 0], [0, 0, 0], [0, 0, 255]]))
    }

    #[test]
    fn the_bands_run_from_the_low_colour_to_the_high_one() {
        let colors = [Color32::RED, Color32::GREEN, Color32::BLUE];
        let hues = band_hues(colors);
        assert_eq!(hues[0], Color32::RED);
        assert_eq!(hues[BANDS - 1], Color32::BLUE);
        let middle = hues[BANDS / 2];
        assert!(
            middle.g() > middle.r() && middle.g() > middle.b(),
            "{middle:?}"
        );
    }

    #[test]
    fn a_louder_band_is_brighter_and_a_silent_one_still_shows() {
        let hue = Color32::from_rgb(200, 100, 50);
        assert_eq!(shade(hue, 255), hue);
        let silent = shade(hue, 0);
        assert!(silent.r() > 40 && silent.r() < 70, "{silent:?}");
        assert!(shade(hue, 100).r() < shade(hue, 200).r());
        assert_eq!(silent.a(), 255, "opaque");
    }

    #[test]
    fn every_palette_s_ramp_gets_lighter_from_silence() {
        for colors in palettes() {
            let ramp = ramp(colors);
            assert_eq!(ramp[0].a(), 0, "silence shows the well: {colors:?}");
            assert_eq!(ramp[255].a(), 255);
            let lights: Vec<f32> = ramp.iter().map(|&c| luminance(Rgba::from(c))).collect();
            for (level, pair) in lights.windows(2).enumerate() {
                assert!(
                    pair[1] >= pair[0] - 0.004,
                    "{colors:?} darker at level {}: {pair:?}",
                    level + 1
                );
            }
            assert!(
                lights[255] > 0.6 && lights[85] < 0.1,
                "{colors:?}: {lights:?}"
            );
        }
    }
}
