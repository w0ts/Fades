//! What a deck sets back when a track loads on it: its key shift, its
//! stems' controls, and its channel's EQ when no controller holds the
//! knobs; with the channel's strip on STEM knobs, its EQ and filter too.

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
    /// The channel's filter / FX knob, back to its centre.
    pub filter: bool,
    /// The deck's stem controls; each FX send goes back to where the User
    /// last set it on screen (`DeckView::rest_stem_controls`).
    pub stems: bool,
}

/// What a load sets back: the stems always; the EQ when no controller is
/// connected (its knobs own the EQ and pick it up where they stand) or when
/// the channel's strip is on STEM knobs (the EQ is hidden there, so the
/// next track starts flat whatever the controller shows); the filter only
/// on STEM knobs.
pub fn reset_mixer_on_load(controller_connected: bool, stem_knobs: bool) -> MixerResets {
    MixerResets {
        eq: !controller_connected || stem_knobs,
        filter: stem_knobs,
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
        let resets = |eq, filter| MixerResets {
            eq,
            filter,
            stems: true,
        };
        assert_eq!(reset_mixer_on_load(false, false), resets(true, false));
        assert_eq!(reset_mixer_on_load(true, false), resets(false, false));
    }

    #[test]
    fn on_stem_knobs_the_eq_and_the_filter_reset_with_or_without_a_controller() {
        let both = MixerResets {
            eq: true,
            filter: true,
            stems: true,
        };
        assert_eq!(reset_mixer_on_load(false, true), both);
        assert_eq!(reset_mixer_on_load(true, true), both);
    }
}
