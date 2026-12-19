//! Stem knobs: the EQ and filter knobs of a mixer channel set stem levels
//! and FX sends in place of the EQ, on any controller. With two decks in
//! use, or decks A and B alone on screen while C and D are quiet, channels
//! C and D do so for decks A and B; a channel switched to
//! STEM (SHIFT + its CUE, or the switch on its strip) does so for its own
//! deck. It works on what a control is mapped to, not on which control it
//! is, so a controller needs nothing of its own for it.

use crate::feedback::{DECKS, Feedback, STEMS};
use crate::{Action, StemPart, Trigger};

/// How close the level shown must stay to the one a knob set for the knob
/// to keep the stem.
const KEPT: f32 = 1e-3;

/// The deck whose stems the knobs of mixer channel `channel` set now:
/// `None` while they are the mixer's, as they stay for a deck without
/// stems. `own` is the controller's own reason to set the channel to stems
/// (a held SHIFT, pads that show stems).
pub fn stem_deck(channel: usize, shown: &Feedback, own: bool) -> Option<usize> {
    let switched = *shown.stem_switch.get(channel)? || own;
    let lent = shown.deck_count == 2 || shown.pair_shown;
    let deck = if lent && channel >= 2 {
        channel - 2
    } else if switched {
        channel
    } else {
        return None;
    };
    shown.decks[deck].stems.is_some().then_some(deck)
}

/// The mixer channel and the stem slot of a knob mapped to `action`. The
/// stems are drawn foundation first from the bottom up (drums at the
/// bottom, vocals on top), so the top knob (the high EQ) sets the top lane
/// and the filter at the bottom the drums.
fn knob(action: Action) -> Option<(usize, usize)> {
    match action {
        Action::Eq { channel, band: 2 } => Some((channel, 3)),
        Action::Eq { channel, band: 1 } => Some((channel, 2)),
        Action::Eq { channel, band: 0 } => Some((channel, 1)),
        Action::Filter { channel } => Some((channel, 0)),
        _ => None,
    }
    .filter(|&(channel, _)| channel < DECKS)
}

/// The stem level and FX send a knob position gives: the level rises from
/// silent at the far left to normal at the centre and stays there; the send
/// stays at none up to the centre and rises to all at the far right.
fn stem_parts(position: f32) -> (f32, f32) {
    let level = (position * 2.0).clamp(0.0, 1.0);
    let send = ((position - 0.5) * 2.0).clamp(0.0, 1.0);
    (level, send)
}

/// One controller's stem knobs. A knob takes a stem once its level reaches
/// the stem's, so the level never jumps, and keeps it while nothing else
/// changes the level. Both lists are by mixer channel, then stem.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct StemKnobs {
    /// The channels the controller itself sets to stems now.
    pub own: [bool; DECKS],
    /// The level each knob gives where it stands, once read.
    at: [[Option<f32>; STEMS]; DECKS],
    /// The level each knob set last, while it holds its stem.
    held: [[Option<f32>; STEMS]; DECKS],
}

impl StemKnobs {
    fn deck(&self, channel: usize, shown: &Feedback) -> Option<usize> {
        stem_deck(channel, shown, *self.own.get(channel)?)
    }

    /// Whether a control mapped to `action` sets a stem now.
    pub(crate) fn takes(&self, action: Action, shown: &Feedback) -> bool {
        knob(action).is_some_and(|(channel, _)| self.deck(channel, shown).is_some())
    }

    /// What the controller's `triggers` do now: those of a channel on stem
    /// knobs set its stems, the others stay as they are.
    pub(crate) fn apply(
        &mut self,
        triggers: Vec<(Action, Trigger)>,
        shown: &Feedback,
    ) -> Vec<(Action, Trigger)> {
        if triggers.iter().all(|&(action, _)| knob(action).is_none()) {
            return triggers;
        }
        let mut out = Vec::with_capacity(triggers.len() + 1);
        for (action, trigger) in triggers {
            let Some((channel, stem)) = knob(action) else {
                out.push((action, trigger));
                continue;
            };
            let Some(deck) = self.deck(channel, shown) else {
                self.forget(channel, stem);
                out.push((action, trigger));
                continue;
            };
            let part = |part| Action::Stem { deck, stem, part };
            if let Trigger::Set(position) = trigger {
                let current = shown.stem_levels[deck][stem];
                if let Some(level) = self.turn(channel, stem, position, current) {
                    let (_, send) = stem_parts(position);
                    out.push((part(StemPart::Volume), Trigger::Set(level)));
                    out.push((part(StemPart::FxAmount), Trigger::Set(send)));
                }
            } else {
                // An endless knob or a key steps the level itself.
                out.push((part(StemPart::Volume), trigger));
            }
        }
        out
    }

    /// A knob that is the mixer's lets go of its stem, and where it stands
    /// is not known once it is a stem knob again: the mixer's moves may
    /// reach the engine without coming by here.
    fn forget(&mut self, channel: usize, stem: usize) {
        self.held[channel][stem] = None;
        self.at[channel][stem] = None;
    }

    /// A stem knob moved to `position` while its stem is at `current`: the
    /// level to set, if the knob holds the stem.
    fn turn(&mut self, channel: usize, stem: usize, position: f32, current: f32) -> Option<f32> {
        let (new, _) = stem_parts(position);
        let old = self.at[channel][stem].replace(new).unwrap_or(new);
        let holds = self.held[channel][stem].is_some()
            || crate::relative::takes_over(current, old, new)
            || (current - new).abs() < KEPT;
        self.held[channel][stem] = holds.then_some(new);
        self.held[channel][stem]
    }

    /// Follows what the app shows: a knob lets go of a stem whose level
    /// changed elsewhere, and of every stem once it is the mixer's again.
    pub(crate) fn follow(&mut self, shown: &Feedback) {
        for channel in 0..DECKS {
            let levels = self.deck(channel, shown).map(|d| shown.stem_levels[d]);
            for stem in 0..STEMS {
                let Some(levels) = levels else {
                    self.forget(channel, stem);
                    continue;
                };
                let held = &mut self.held[channel][stem];
                *held = held.filter(|h| (levels[stem] - h).abs() < KEPT);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feedback::StemFeedback;

    /// `deck_count` decks shown, all with stems at `level`, the channels in
    /// `switch` on STEM.
    fn shown(deck_count: u8, level: f32, switch: [bool; DECKS]) -> Feedback {
        let mut f = Feedback {
            deck_count,
            stem_switch: switch,
            stem_levels: [[level; STEMS]; DECKS],
            ..Feedback::default()
        };
        for deck in &mut f.decks {
            deck.stems = Some([StemFeedback::default(); STEMS]);
        }
        f
    }

    fn eq(channel: usize, band: usize) -> Action {
        Action::Eq { channel, band }
    }

    fn set(deck: usize, stem: usize, level: f32, send: f32) -> Vec<(Action, Trigger)> {
        let part = |part| Action::Stem { deck, stem, part };
        vec![
            (part(StemPart::Volume), Trigger::Set(level)),
            (part(StemPart::FxAmount), Trigger::Set(send)),
        ]
    }

    #[test]
    fn with_two_decks_channel_c_sets_deck_a_and_d_deck_b_top_knob_top_lane() {
        let f = shown(2, 1.0, [false; DECKS]);
        for (channel, deck) in [(2, 0), (3, 1)] {
            let filter = Action::Filter { channel };
            let knobs = [
                (eq(channel, 2), 3),
                (eq(channel, 1), 2),
                (eq(channel, 0), 1),
            ];
            for (action, stem) in knobs.into_iter().chain([(filter, 0)]) {
                let mut k = StemKnobs::default();
                assert_eq!(
                    k.apply(vec![(action, Trigger::Set(1.0))], &f),
                    set(deck, stem, 1.0, 1.0),
                    "{action:?}"
                );
            }
        }
        for action in [eq(0, 2), Action::Filter { channel: 1 }] {
            let mixer = vec![(action, Trigger::Set(0.3))];
            assert_eq!(StemKnobs::default().apply(mixer.clone(), &f), mixer);
        }
    }

    #[test]
    fn with_four_decks_channels_c_and_d_are_lent_while_only_a_and_b_show() {
        let mut f = shown(4, 1.0, [false; DECKS]);
        assert_eq!(stem_deck(2, &f, false), None);
        f.pair_shown = true;
        let decks = [0, 1, 2, 3].map(|channel| stem_deck(channel, &f, false));
        assert_eq!(decks, [None, None, Some(0), Some(1)]);
    }

    #[test]
    fn a_switched_channel_sets_its_own_deck_and_the_others_stay_the_mixer_s() {
        let f = shown(4, 1.0, [false, true, false, false]);
        let mut k = StemKnobs::default();
        assert_eq!(
            k.apply(vec![(eq(1, 1), Trigger::Set(0.5))], &f),
            set(1, 2, 1.0, 0.0)
        );
        let others = vec![
            (eq(2, 2), Trigger::Set(0.5)),
            (Action::Volume { channel: 1 }, Trigger::Set(0.5)),
            (eq(1, 3), Trigger::Set(0.5)),
        ];
        assert_eq!(k.apply(others.clone(), &f), others);
        k.own = [true, false, false, false];
        assert!(k.takes(eq(0, 0), &f), "the controller's own reason");
        assert!(!k.takes(eq(2, 0), &f));
    }

    #[test]
    fn a_deck_without_stems_keeps_the_eq() {
        let mut f = shown(2, 1.0, [true; DECKS]);
        f.decks[0].stems = None;
        let c = vec![(eq(2, 2), Trigger::Set(0.5))];
        assert_eq!(StemKnobs::default().apply(c.clone(), &f), c);
        assert_eq!(stem_deck(2, &f, false), None);
        assert_eq!(stem_deck(3, &f, false), Some(1));
        assert_eq!(stem_deck(DECKS, &f, true), None);
    }

    #[test]
    fn an_endless_knob_steps_the_level() {
        let f = shown(2, 1.0, [false; DECKS]);
        let volume = Action::Stem {
            deck: 0,
            stem: 3,
            part: StemPart::Volume,
        };
        assert_eq!(
            StemKnobs::default().apply(vec![(eq(2, 2), Trigger::Delta(-2.0))], &f),
            [(volume, Trigger::Delta(-2.0))]
        );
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
    fn a_knob_waits_until_it_reaches_the_stem_s_level() {
        let mut k = StemKnobs::default();
        // First read while the stem is at 0.5: a far knob does nothing.
        assert_eq!(k.turn(2, 0, 0.9, 0.5), None);
        assert_eq!(k.turn(2, 0, 0.6, 0.5), None);
        // Passing the stem's level takes it, with no jump from 0.5.
        assert_eq!(k.turn(2, 0, 0.2, 0.5), Some(0.4));
        assert_eq!(k.turn(2, 0, 0.1, 0.4), Some(0.2));
    }

    #[test]
    fn a_level_changed_elsewhere_makes_the_knob_wait_again() {
        let mut k = StemKnobs::default();
        assert_eq!(k.turn(2, 1, 0.5, 1.0), Some(1.0));
        assert_eq!(k.turn(2, 1, 0.1, 1.0), Some(0.2));
        // The app shows what the knob set: it keeps the stem.
        k.follow(&shown(2, 0.2, [false; DECKS]));
        assert_eq!(k.turn(2, 1, 0.15, 0.2), Some(0.3));
        // The User drags the lane to 0.9: the knob at 0.3 lets go.
        k.follow(&shown(2, 0.9, [false; DECKS]));
        assert_eq!(k.turn(2, 1, 0.2, 0.9), None);
        assert_eq!(k.turn(2, 1, 0.6, 0.9), Some(1.0));
    }

    #[test]
    fn a_knob_moved_unseen_as_the_eq_does_not_make_its_stem_jump() {
        let mut k = StemKnobs::default();
        let stems = shown(4, 0.5, [true; DECKS]);
        let mixer = shown(4, 0.5, [false; DECKS]);
        let high = |v| vec![(eq(0, 2), Trigger::Set(v))];
        // Last read as a stem knob at the far left, then moved to the right
        // on the engine's direct path while it was the EQ.
        assert_eq!(k.apply(high(0.0), &stems), []);
        k.follow(&mixer);
        assert_eq!(k.apply(high(0.95), &stems), [], "no jump from 0.5");
    }

    #[test]
    fn a_knob_turned_as_the_eq_lets_go_and_waits_from_where_it_stands() {
        let mut k = StemKnobs::default();
        let stems = shown(4, 0.5, [true; DECKS]);
        let mixer = shown(4, 0.5, [false; DECKS]);
        let high = |v| vec![(eq(0, 2), Trigger::Set(v))];
        assert_eq!(k.apply(high(0.25), &stems), set(0, 3, 0.5, 0.0));
        // Back on the EQ, turned up, then stems again: no jump from 0.5.
        assert_eq!(k.apply(high(0.9), &mixer), high(0.9));
        assert_eq!(k.apply(high(0.95), &stems), []);
        assert_eq!(k.apply(high(0.2), &stems), set(0, 3, 0.4, 0.0));
    }
}
