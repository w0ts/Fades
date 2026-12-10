//! The colour a live input's analysers draw a level in: the meters' blue
//! while it is normal, their orange from [`HIGH_DB`] up, their red when it
//! reaches full scale ([`analyser::CLIP`], where the clip light comes on).

use eframe::egui::Color32;

use super::analyser;
use crate::theme::Theme;

/// A level at or above this (dB under full scale) is high: orange.
pub const HIGH_DB: f32 = -6.0;

/// Where a level stands, in the order of the theme's meter colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Normal,
    High,
    Clip,
}

impl Zone {
    /// The zone of a linear `level` after the gain (its size: the sign is
    /// left out); one that is not a number is normal.
    pub fn of_level(level: f32) -> Self {
        let size = level.abs();
        if size >= analyser::CLIP {
            Self::Clip
        } else if analyser::to_db(size) >= HIGH_DB {
            Self::High
        } else {
            Self::Normal
        }
    }

    /// The zone of a level in dB of full scale (a spectrum band: 0 dB is a
    /// full-scale sine).
    pub fn of_db(db: f32) -> Self {
        Self::of_level(analyser::gain_of_db(db))
    }

    /// The theme's meter colour for the zone: blue, orange, red.
    pub fn colour(self, t: &Theme) -> Color32 {
        t.meter[self as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_is_normal_then_high_from_minus_6_db_then_clips_at_full_scale() {
        assert_eq!(Zone::of_level(0.0), Zone::Normal);
        assert_eq!(Zone::of_level(0.25), Zone::Normal);
        assert_eq!(Zone::of_level(0.5), Zone::Normal, "just under -6 dB");
        assert_eq!(Zone::of_level(0.502), Zone::High, "just over -6 dB");
        assert_eq!(Zone::of_level(-0.7), Zone::High, "the sign is left out");
        assert_eq!(Zone::of_level(0.99), Zone::High);
        assert_eq!(Zone::of_level(1.0), Zone::Clip);
        assert_eq!(Zone::of_level(-1.3), Zone::Clip);
        assert_eq!(Zone::of_level(f32::NAN), Zone::Normal);
    }

    #[test]
    fn a_band_goes_orange_above_minus_6_db_and_red_at_0_db() {
        assert_eq!(Zone::of_db(-30.0), Zone::Normal);
        assert_eq!(Zone::of_db(-6.5), Zone::Normal);
        assert_eq!(Zone::of_db(-5.5), Zone::High);
        assert_eq!(Zone::of_db(-0.5), Zone::High);
        assert_eq!(Zone::of_db(0.0), Zone::Clip);
        assert_eq!(Zone::of_db(f32::NEG_INFINITY), Zone::Normal);
    }

    #[test]
    fn the_zones_take_the_meters_blue_orange_and_red() {
        let t = crate::theme::DARK;
        assert_eq!(Zone::Normal.colour(&t), t.meter[0]);
        assert_eq!(Zone::High.colour(&t), t.meter[1]);
        assert_eq!(Zone::Clip.colour(&t), t.meter[2]);
    }
}
