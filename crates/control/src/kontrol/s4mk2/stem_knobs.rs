//! With two decks in use, the knobs of mixer channels C and D set the stem
//! levels and FX sends of the decks beside them: C those of deck A, D
//! those of deck B.

use crate::feedback::STEMS;

/// The knobs of a channel strip, from top to bottom.
const KNOBS: [&str; STEMS] = ["EQ.High", "EQ.Mid", "EQ.Low", "Mixer FX.Amount"];

/// How close the level shown must stay to the one a knob set for the knob
/// to keep the stem.
const KEPT: f32 = 1e-3;

/// The deck and stem slot a knob sets with two decks in use. The stems are
/// drawn foundation first from the bottom up (drums at the bottom, vocals
/// on top), so the top knob sets the top lane: the slots in reverse.
pub(crate) fn stem_knob(name: &str) -> Option<(usize, usize)> {
    let (channel, knob) = name.strip_prefix("Mixer.")?.split_once('.')?;
    let deck = match channel {
        "C" => 0,
        "D" => 1,
        _ => return None,
    };
    let k = KNOBS.iter().position(|&n| n == knob)?;
    Some((deck, STEMS - 1 - k))
}

/// The stem level and FX send a knob position gives: the level rises from
/// silent at the far left to normal at the centre and stays there; the send
/// stays at none up to the centre and rises to all at the far right.
pub(crate) fn stem_parts(position: f32) -> (f32, f32) {
    let level = (position * 2.0).clamp(0.0, 1.0);
    let send = ((position - 0.5) * 2.0).clamp(0.0, 1.0);
    (level, send)
}

/// Which knob holds which stem. A knob takes a stem once its level reaches
/// the stem's, so the level never jumps, and keeps it while nothing else
/// changes the level.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct StemPickup {
    /// The level each knob gives now, once read.
    at: [[Option<f32>; STEMS]; 2],
    /// The level each knob set last, while it holds the stem.
    held: [[Option<f32>; STEMS]; 2],
}

impl StemPickup {
    /// A knob of `deck` moved to `position` while its stem is at `current`:
    /// the level to set, if the knob holds the stem.
    pub(crate) fn turn(
        &mut self,
        deck: usize,
        stem: usize,
        position: f32,
        current: f32,
    ) -> Option<f32> {
        let (new, _) = stem_parts(position);
        let old = self.at[deck][stem].replace(new).unwrap_or(new);
        let holds = self.held[deck][stem].is_some()
            || crate::relative::takes_over(current, old, new)
            || (current - new).abs() < KEPT;
        self.held[deck][stem] = holds.then_some(new);
        holds.then_some(new)
    }

    /// The stem levels the app shows now, `None` for a deck without
    /// stems: a knob lets go of a stem whose level changed elsewhere.
    pub(crate) fn shown(&mut self, levels: [Option<[f32; STEMS]>; 2]) {
        for (held, levels) in self.held.iter_mut().zip(levels) {
            for (k, held) in held.iter_mut().enumerate() {
                let kept = levels.is_some_and(|l| held.is_some_and(|h| (l[k] - h).abs() < KEPT));
                if !kept {
                    *held = None;
                }
            }
        }
    }

    /// Lets go of every stem, as when the knobs go back to the mixer.
    pub(crate) fn release(&mut self) {
        self.held = [[None; STEMS]; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_c_sets_deck_a_and_d_deck_b_top_knob_top_lane() {
        assert_eq!(stem_knob("Mixer.C.EQ.High"), Some((0, 3)));
        assert_eq!(stem_knob("Mixer.C.EQ.Mid"), Some((0, 2)));
        assert_eq!(stem_knob("Mixer.C.EQ.Low"), Some((0, 1)));
        assert_eq!(stem_knob("Mixer.C.Mixer FX.Amount"), Some((0, 0)));
        assert_eq!(stem_knob("Mixer.D.EQ.High"), Some((1, 3)));
        assert_eq!(stem_knob("Mixer.D.Mixer FX.Amount"), Some((1, 0)));
        assert_eq!(stem_knob("Mixer.A.EQ.High"), None);
        assert_eq!(stem_knob("Mixer.C.Volume"), None);
        assert_eq!(stem_knob("Mixer.C.Gain"), None);
    }

    #[test]
    fn the_left_half_fades_the_stem_in_and_the_right_half_sends_it() {
        assert_eq!(stem_parts(0.0), (0.0, 0.0));
        assert_eq!(stem_parts(0.25), (0.5, 0.0));
        assert_eq!(stem_parts(0.5), (1.0, 0.0));
        assert_eq!(stem_parts(0.75), (1.0, 0.5));
        assert_eq!(stem_parts(1.0), (1.0, 1.0));
    }

    #[test]
    fn a_knob_takes_the_stem_only_once_it_reaches_its_level() {
        let mut p = StemPickup::default();
        // The stem is at half; the knob sits at the right, at normal level.
        assert_eq!(p.turn(0, 3, 0.9, 0.5), None);
        assert_eq!(p.turn(0, 3, 0.6, 0.5), None, "still above the stem's level");
        assert_eq!(p.turn(0, 3, 0.4, 0.5), None, "not down to it yet");
        assert_eq!(p.turn(0, 3, 0.2, 0.5), Some(0.4), "passed it");
        p.shown([Some([1.0, 1.0, 1.0, 0.4]), None]);
        assert_eq!(p.turn(0, 3, 0.15, 0.4), Some(0.3));
        assert_eq!(p.turn(0, 3, 0.05, 0.4), Some(0.1), "held between frames");
    }

    #[test]
    fn a_knob_at_the_stem_s_level_takes_it_at_once() {
        let mut p = StemPickup::default();
        assert_eq!(p.turn(1, 0, 0.7, 1.0), Some(1.0));
    }

    #[test]
    fn a_level_changed_elsewhere_must_be_reached_again() {
        let mut p = StemPickup::default();
        assert_eq!(p.turn(0, 2, 0.2, 0.4), Some(0.4));
        p.shown([Some([1.0, 1.0, 1.0, 1.0]), None]);
        assert_eq!(
            p.turn(0, 2, 0.21, 1.0),
            None,
            "a new track came in at normal"
        );
        p.shown([Some([1.0; STEMS]), None]);
        assert_eq!(p.turn(0, 2, 0.6, 1.0), Some(1.0));
    }

    #[test]
    fn a_deck_without_stems_lets_go() {
        let mut p = StemPickup::default();
        assert_eq!(p.turn(0, 1, 0.5, 1.0), Some(1.0));
        p.shown([None, None]);
        assert_eq!(p.turn(0, 1, 0.45, 0.3), None, "stems back at another level");
        assert_eq!(p.turn(0, 1, 0.1, 0.2), Some(0.2));
        p.release();
        assert_eq!(p.turn(0, 1, 0.12, 0.8), None);
    }
}
