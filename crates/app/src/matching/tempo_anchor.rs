//! The tempo Next ranks at: held while the deck's tempo stays near it, so
//! a pitch nudge or a sync bend does not rank the list again.

/// How far, in BPM, the deck's tempo may move from the tempo Next ranked
/// at before it ranks again.
pub const NEXT_TEMPO_BAND_BPM: f64 = 2.0;

/// The tempo Next ranked at, for the track it ranked against.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TempoAnchor {
    held: Option<(Option<i64>, Option<f64>)>,
}

impl TempoAnchor {
    /// The tempo to rank `source` at while its deck plays at `bpm`: the one
    /// held, while `bpm` stays within [`NEXT_TEMPO_BAND_BPM`] of it; `bpm`
    /// itself (held from then on) for a new source, when the tempo appears
    /// or goes, or when it moved further.
    pub fn next(&mut self, source: Option<i64>, bpm: Option<f64>) -> Option<f64> {
        let tempo = match (self.held, bpm) {
            (Some((held_source, Some(held))), Some(now))
                if held_source == source && (now - held).abs() <= NEXT_TEMPO_BAND_BPM =>
            {
                Some(held)
            }
            _ => bpm,
        };
        self.held = Some((source, tempo));
        tempo
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tempo_is_held_within_the_band_and_moves_beyond_it() {
        let mut a = TempoAnchor::default();
        assert_eq!(a.next(Some(1), Some(120.0)), Some(120.0));
        assert_eq!(a.next(Some(1), Some(121.9)), Some(120.0), "+1.9 holds");
        assert_eq!(a.next(Some(1), Some(122.0)), Some(120.0), "+2.0 holds");
        assert_eq!(a.next(Some(1), Some(118.0)), Some(120.0), "-2.0 holds");
        assert_eq!(a.next(Some(1), Some(122.1)), Some(122.1), "+2.1 moves");
        assert_eq!(
            a.next(Some(1), Some(120.5)),
            Some(122.1),
            "held around the new tempo"
        );
        assert_eq!(a.next(Some(1), Some(124.0)), Some(122.1));
        assert_eq!(
            a.next(Some(1), Some(119.9)),
            Some(119.9),
            "down by more than 2 from the new tempo moves again"
        );
    }

    #[test]
    fn a_new_source_takes_its_tempo_at_once() {
        let mut a = TempoAnchor::default();
        assert_eq!(a.next(Some(1), Some(120.0)), Some(120.0));
        assert_eq!(a.next(Some(2), Some(121.0)), Some(121.0));
        assert_eq!(a.next(Some(2), Some(122.5)), Some(121.0));
        assert_eq!(a.next(None, Some(122.5)), Some(122.5), "no source");
    }

    #[test]
    fn a_tempo_that_appears_or_goes_is_taken_at_once() {
        let mut a = TempoAnchor::default();
        assert_eq!(a.next(Some(1), None), None);
        assert_eq!(a.next(Some(1), Some(120.0)), Some(120.0), "appears");
        assert_eq!(a.next(Some(1), None), None, "goes");
        assert_eq!(a.next(Some(1), Some(121.0)), Some(121.0), "back");
        assert_eq!(a.next(Some(1), Some(122.0)), Some(121.0));
    }
}
