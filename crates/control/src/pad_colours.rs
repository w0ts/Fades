//! The colours a MIDI controller's pads can show, as the numbers it takes
//! for them.

use serde::{Deserialize, Serialize};

use crate::s4mk3::colour::hue;

/// A controller's own colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Palette {
    Sp404,
}

/// The colours of an SP-404MKII at full light (16 more is the same, dim) by hue, in degrees.
const SP404: [(f32, u8); 13] = [
    (0.0, 0x01),
    (22.0, 0x0A),
    (45.0, 0x09),
    (55.0, 0x02),
    (70.0, 0x04),
    (103.0, 0x0E),
    (150.0, 0x05),
    (192.0, 0x0C),
    (207.0, 0x07),
    (234.0, 0x03),
    (258.0, 0x0B),
    (270.0, 0x08),
    (280.0, 0x06),
];
const SP404_WHITE: u8 = 0x0F;

impl Palette {
    /// The number of the colour nearest to `rgb` in hue, white for a grey.
    pub fn nearest(self, rgb: [u8; 3]) -> u8 {
        let Self::Sp404 = self;
        let Some(want) = hue(rgb) else {
            return SP404_WHITE;
        };
        let apart = |hue: f32| {
            let d = (hue - want).abs();
            d.min(360.0 - d)
        };
        SP404
            .iter()
            .min_by(|a, b| apart(a.0).total_cmp(&apart(b.0)))
            .map_or(SP404_WHITE, |&(_, number)| number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_go_to_the_nearest_hue_and_greys_to_white() {
        let near = |rgb| Palette::Sp404.nearest(rgb);
        assert_eq!(near([0xFF, 0x30, 0x30]), 0x01, "red");
        assert_eq!(near([0xFF, 0x20, 0x40]), 0x01, "red, from the other side");
        assert_eq!(near([0xFD, 0x6C, 0x38]), 0x0A, "orange");
        assert_eq!(near([0x20, 0xE0, 0x80]), 0x05, "green");
        assert_eq!(near([0x20, 0x40, 0xFF]), 0x03, "blue");
        assert_eq!(near([0xA3, 0xA3, 0xA9]), SP404_WHITE, "grey");
    }
}
