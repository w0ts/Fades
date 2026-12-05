//! What a deck sets back when a track loads on it: its key shift, its
//! stems' controls, and its channel's EQ when no controller holds the
//! knobs.

/// Where a load comes from, as far as the key shift goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoadSource {
    /// From the matches ("Next", Auto DJ): the shift that puts the track in
    /// key with the one playing, in semitones.
    Next { shift: i32 },
    /// Anything else: the browser, a load key or button, a controller, the
    /// history, a playlist, a file.
    Other,
}

/// The deck's key shift once the track is on it, in semitones: the
/// matches' shift from Next, none otherwise (the deck never keeps the
/// last track's).
pub fn key_on_load(source: LoadSource) -> f32 {
    match source {
        LoadSource::Next { shift } => shift as f32,
        LoadSource::Other => 0.0,
    }
}

/// What goes back to neutral on a load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixerResets {
    /// The channel's EQ bands (and their cuts).
    pub eq: bool,
    /// The deck's stem controls.
    pub stems: bool,
}

/// What a load sets back: the stems always; the EQ only when no controller
/// is connected, since a controller's knobs own the EQ (and pick it up
/// where they stand).
pub fn reset_mixer_on_load(controller_connected: bool) -> MixerResets {
    MixerResets {
        eq: !controller_connected,
        stems: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_next_shifts_the_key() {
        assert!((key_on_load(LoadSource::Next { shift: -2 }) + 2.0).abs() < f32::EPSILON);
        assert!(key_on_load(LoadSource::Next { shift: 0 }).abs() < f32::EPSILON);
        assert!(key_on_load(LoadSource::Other).abs() < f32::EPSILON);
    }

    #[test]
    fn the_eq_resets_only_without_a_controller_the_stems_always() {
        assert_eq!(
            reset_mixer_on_load(false),
            MixerResets {
                eq: true,
                stems: true
            }
        );
        assert_eq!(
            reset_mixer_on_load(true),
            MixerResets {
                eq: false,
                stems: true
            }
        );
    }
}
