//! The mixer's sizes, known before it is drawn: each column's height and
//! each strip's width follow from its widgets' sizes, and a row of decks
//! picks its mixer's form from its height as the only row of decks (see
//! `layout_plan`), and its fader length from its height.
//!
//! A channel is a strip of columns with its meter. Full and compact: two
//! columns (gain, FX, routing, key and cue outside; the EQ inside with the
//! fader under it, or beside it when there is too little room under it).
//! Mini (Micro decks): four columns side by side, the EQ, the volume fader
//! with the meter, gain and FX, then key, cue and crossfader side.

use crate::toolkit::{FADER_WIDTH, knob};
use crate::widgets::TOGGLE_GRID_ROW;

/// The mixer card's margins and border.
pub const CARD_MARGINS: f32 = crate::theme::CARD_CHROME;
/// The shortest channel fader: low, so the mixer follows the decks' height
/// instead of making the deck rows taller.
pub const MIN_FADER: f32 = 40.0;
pub const MAX_FADER: f32 = 520.0;
/// A row lower than this gets the compact strips.
pub const COMPACT_BELOW: f32 = 250.0;
/// Below this, the channel fader leaves the EQ column for a column of its
/// own beside it, as tall as the strip: the mixer gets wider, not cramped.
pub const SIDE_FADER_BELOW: f32 = 40.0;
/// Between two widgets of a column.
pub const COLUMN_SPACING: f32 = 2.0;
/// Between the EQ and the fader under it: the column's spacing and a
/// space of its own.
pub const FADER_GAP: f32 = COLUMN_SPACING + 6.0;
/// Between the columns (and the meter) of a strip.
pub const STRIP_SPACING: f32 = 3.0;
/// Between two strips.
pub const STRIP_GAP: f32 = 10.0;
/// Between the strips and the crossfader.
pub const ROW_SPACING: f32 = 6.0;
pub const METER_WIDTH: f32 = 4.0;
/// The FX routing row: at least as tall as a button row.
pub const ROUTING_ROW: f32 = 24.0;
pub const STEM_SWITCH: f32 = 16.0;
/// A live strip's name and its input button.
pub const LIVE_LABEL: f32 = 12.0;
pub const INPUT_BUTTON: f32 = 22.0;
/// The headphone cue and the crossfader side buttons, and the space above.
pub const CUE_BUTTON: f32 = 20.0;
pub const CUE_SPACE: f32 = 2.0;
/// The crossfader under the strips, its spacing included.
pub const CROSSFADER: f32 = ROW_SPACING + 2.0 + FADER_WIDTH;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Full,
    Compact,
    /// Four columns per channel, for Micro decks.
    Mini,
}

impl Layout {
    /// Whether the knobs are the small ones.
    pub fn compact(self) -> bool {
        self != Self::Full
    }
}

/// A column of a mini strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MiniColumn {
    Eq,
    /// The channel fader with the meter beside it.
    Volume,
    GainFx,
    /// Key, cue and crossfader side.
    KeyCue,
}

/// A mini strip's columns, left to right: the left channel's run from the
/// EQ outwards, the right channel's mirror them.
pub fn mini_columns(right: bool) -> [MiniColumn; 4] {
    use MiniColumn::{Eq, GainFx, KeyCue, Volume};
    if right {
        [KeyCue, GainFx, Volume, Eq]
    } else {
        [Eq, Volume, GainFx, KeyCue]
    }
}

/// What sits where the EQ is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Levels {
    Eq,
    StemKnobs,
    StemFaders,
}

/// What decides a channel's heights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    /// The colour effect's parameter knob under the FX knob.
    pub param: bool,
    /// A live input: its input button instead of the key knob.
    pub live: bool,
    pub levels: Levels,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            param: false,
            live: false,
            levels: Levels::Eq,
        }
    }
}

/// What every channel shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub fx_units: usize,
    pub four_band: bool,
}

/// Knob size in the mixer: smaller in the compact layouts.
pub fn diameter(compact: bool) -> f32 {
    if compact { 30.0 } else { 36.0 }
}

pub fn caption(compact: bool) -> knob::Caption {
    if compact {
        knob::Caption::Compact
    } else {
        knob::Caption::Full
    }
}

/// A knob with its name under it.
pub fn knob_row(compact: bool) -> f32 {
    diameter(compact) + caption(compact).size().1
}

/// A channel column: a knob and the switch beside it.
pub fn column_width(compact: bool) -> f32 {
    knob::width(diameter(compact)) + 2.0
}

/// `n` widgets of the given heights in a column.
fn stack(heights: &[f32]) -> f32 {
    let gaps = heights.len().saturating_sub(1) as f32;
    heights.iter().sum::<f32>() + gaps * COLUMN_SPACING
}

/// The EQ, or the stem volumes in its place (the faders as tall as the EQ).
pub fn eq_height(layout: Layout, channel: Channel, facts: Facts) -> f32 {
    let knobs = match channel.levels {
        Levels::StemKnobs => fades_engine::STEMS,
        Levels::Eq | Levels::StemFaders => {
            if facts.four_band {
                4
            } else {
                3
            }
        }
    };
    stack(&vec![knob_row(layout.compact()); knobs])
}

/// Gain, the FX knob (and its parameter), the stem switch and the FX
/// routing. The stem switch keeps its room on every channel, with stems
/// or not, so the strips line up row for row.
pub fn gain_fx_height(layout: Layout, channel: Channel, facts: Facts) -> f32 {
    let knob = knob_row(layout.compact());
    let mut parts = vec![knob, knob];
    if channel.param {
        parts.push(knob);
    }
    parts.push(STEM_SWITCH);
    let rows = facts.fx_units.div_ceil(2) as f32;
    parts.push((rows * TOGGLE_GRID_ROW).max(ROUTING_ROW));
    stack(&parts)
}

/// The key knob (or a live strip's input), the cue and the crossfader
/// side.
pub fn key_cue_height(layout: Layout, channel: Channel) -> f32 {
    let key = if channel.live {
        stack(&[LIVE_LABEL, INPUT_BUTTON])
    } else {
        knob_row(layout.compact())
    };
    key + COLUMN_SPACING + CUE_SPACE + stack(&[CUE_BUTTON, CUE_BUTTON])
}

/// The outer column of the full and compact strips.
pub fn outer_height(layout: Layout, channel: Channel, facts: Facts) -> f32 {
    gain_fx_height(layout, channel, facts) + COLUMN_SPACING + key_cue_height(layout, channel)
}

/// What a strip needs, its fader aside.
pub fn strip_least(layout: Layout, channel: Channel, facts: Facts) -> f32 {
    let eq = eq_height(layout, channel, facts);
    if layout == Layout::Mini {
        eq.max(gain_fx_height(layout, channel, facts))
            .max(key_cue_height(layout, channel))
    } else {
        eq.max(outer_height(layout, channel, facts))
    }
}

/// A strip's width.
pub fn strip_width(layout: Layout, side: bool) -> f32 {
    let column = column_width(layout.compact());
    if layout == Layout::Mini {
        return 3.0 * column + FADER_WIDTH + METER_WIDTH + 4.0 * STRIP_SPACING;
    }
    let fader = if side {
        STRIP_SPACING + FADER_WIDTH
    } else {
        0.0
    };
    2.0 * column + METER_WIDTH + 2.0 * STRIP_SPACING + fader
}

/// A row of `count` strips.
pub fn row_width(layout: Layout, side: bool, count: usize) -> f32 {
    let gaps = count.saturating_sub(1) as f32;
    count as f32 * strip_width(layout, side) + gaps * STRIP_GAP
}

/// The widest a row of `count` strips can be in its layouts: what the
/// decks beside it are sure to have left.
pub fn widest_row(mini: bool, count: usize) -> f32 {
    if mini {
        row_width(Layout::Mini, true, count)
    } else {
        row_width(Layout::Full, true, count)
    }
}

/// The mixer of one row of decks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowMixer {
    pub layout: Layout,
    /// The fader stands beside the EQ (always in Mini).
    pub side: bool,
    /// The strips' room: the row less the card and the crossfader.
    pub room: f32,
    /// The channel faders' length beside the EQ; under it, each channel's
    /// fader takes what its EQ leaves (`fader_under`).
    pub fader: f32,
    /// The row of strips' width.
    pub width: f32,
    pub crossfader: bool,
}

impl RowMixer {
    /// The fader under an EQ `eq` tall: all the room left under it.
    pub fn fader_under(&self, eq: f32) -> f32 {
        (self.room - eq - FADER_GAP).clamp(MIN_FADER, MAX_FADER)
    }

    /// How tall the strips (and their meters) are.
    pub fn strip_height(&self, channels: &[Channel], facts: Facts) -> f32 {
        let tallest = channels
            .iter()
            .map(|&c| {
                let least = strip_least(self.layout, c, facts);
                if self.side {
                    least.max(self.fader)
                } else {
                    let eq = eq_height(self.layout, c, facts);
                    least.max(eq + FADER_GAP + self.fader_under(eq))
                }
            })
            .fold(0.0, f32::max);
        tallest.max(MIN_FADER)
    }
}

/// The crossfader's share of the card, when the row has it.
fn crossfader_height(crossfader: bool) -> f32 {
    if crossfader { CROSSFADER } else { 0.0 }
}

/// The least height a row's mixer needs: its smallest layout. The mixer
/// never makes a row taller to show its larger layout.
pub fn least_height(channels: &[Channel], facts: Facts, crossfader: bool, mini: bool) -> f32 {
    let layout = if mini { Layout::Mini } else { Layout::Compact };
    let strips = channels
        .iter()
        .map(|&c| strip_least(layout, c, facts))
        .fold(MIN_FADER, f32::max);
    strips + CARD_MARGINS + crossfader_height(crossfader)
}

/// How a row's mixer is laid out: its strips, and whether the faders
/// stand beside the EQ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Form {
    pub layout: Layout,
    pub side: bool,
}

/// The tallest EQ (or stem volumes) of the row's channels in `layout`.
fn tallest_eq(channels: &[Channel], facts: Facts, layout: Layout) -> f32 {
    channels
        .iter()
        .map(|&c| eq_height(layout, c, facts))
        .fold(0.0, f32::max)
}

/// The form of a row `height` tall: the full strips where they fit, the
/// compact ones otherwise (the mini ones for Micro decks), and the fader
/// beside the EQ when there is less than `SIDE_FADER_BELOW` under it.
pub fn pick(
    channels: &[Channel],
    facts: Facts,
    (height, crossfader): (f32, bool),
    mini: bool,
) -> Form {
    if mini {
        return Form {
            layout: Layout::Mini,
            side: true,
        };
    }
    let room = height - CARD_MARGINS - crossfader_height(crossfader);
    let widest = channels
        .iter()
        .map(|&c| strip_least(Layout::Full, c, facts))
        .fold(0.0, f32::max);
    let layout = if height < COMPACT_BELOW || room < widest {
        Layout::Compact
    } else {
        Layout::Full
    };
    let under = room - tallest_eq(channels, facts, layout) - FADER_GAP;
    Form {
        layout,
        side: under < SIDE_FADER_BELOW,
    }
}

/// The least height of a row whose mixer has the form `form`: its strips,
/// and under the EQ, the fader's least room unless it stands beside it.
pub fn least_height_in(channels: &[Channel], facts: Facts, crossfader: bool, form: Form) -> f32 {
    let around = CARD_MARGINS + crossfader_height(crossfader);
    let strips = channels
        .iter()
        .map(|&c| strip_least(form.layout, c, facts))
        .fold(MIN_FADER, f32::max);
    let under = if form.side {
        0.0
    } else {
        tallest_eq(channels, facts, form.layout) + FADER_GAP + SIDE_FADER_BELOW
    };
    strips.max(under) + around
}

/// The mixer of a row `height` tall, in the form `form` (at least
/// `least_height_in` tall).
pub fn row_mixer_in(
    channels: &[Channel],
    (height, crossfader): (f32, bool),
    form: Form,
) -> RowMixer {
    let room = height - CARD_MARGINS - crossfader_height(crossfader);
    RowMixer {
        layout: form.layout,
        side: form.side,
        room,
        fader: room.clamp(MIN_FADER, MAX_FADER),
        width: row_width(form.layout, form.side, channels.len()),
        crossfader,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACTS: Facts = Facts {
        fx_units: 2,
        four_band: false,
    };

    /// The mixer of a row `height` tall in the form `pick` gives it.
    fn row_mixer(
        channels: &[Channel],
        facts: Facts,
        (height, crossfader): (f32, bool),
        mini: bool,
    ) -> RowMixer {
        let form = pick(channels, facts, (height, crossfader), mini);
        row_mixer_in(channels, (height, crossfader), form)
    }

    fn two() -> [Channel; 2] {
        [Channel::default(); 2]
    }

    #[test]
    fn a_tall_row_gets_the_full_strips_with_the_fader_under_the_eq() {
        let m = row_mixer(&two(), FACTS, (500.0, true), false);
        assert_eq!(m.layout, Layout::Full);
        assert!(!m.side);
        let eq = eq_height(Layout::Full, Channel::default(), FACTS);
        assert_eq!(
            eq + FADER_GAP + m.fader_under(eq),
            m.room,
            "the fader takes all the room under the EQ"
        );
        assert_eq!(m.strip_height(&two(), FACTS), m.room);
    }

    #[test]
    fn a_short_row_gets_the_compact_strips_and_never_grows_for_the_full_ones() {
        let least = least_height(&two(), FACTS, false, false);
        let m = row_mixer(&two(), FACTS, (least, false), false);
        assert_eq!(m.layout, Layout::Compact);
        assert!(m.strip_height(&two(), FACTS) <= m.room, "nothing hangs out");
        let full_least = strip_least(Layout::Full, Channel::default(), FACTS);
        assert!(
            least < full_least + CARD_MARGINS,
            "the row is not made taller"
        );
    }

    #[test]
    fn the_fader_goes_beside_the_eq_when_less_than_40_px_are_left_under_it() {
        let eq = eq_height(Layout::Full, Channel::default(), FACTS);
        let outer = outer_height(Layout::Full, Channel::default(), FACTS);
        assert!(outer > eq + FADER_GAP, "the outer column is the taller");
        let room = (eq + FADER_GAP + SIDE_FADER_BELOW - 1.0).max(outer);
        let height = (room + CARD_MARGINS).max(COMPACT_BELOW);
        let m = row_mixer(&two(), FACTS, (height, false), false);
        let left = m.room - eq_height(m.layout, Channel::default(), FACTS) - FADER_GAP;
        assert_eq!(m.side, left < SIDE_FADER_BELOW, "{m:?}");
        let wide = row_mixer(&two(), FACTS, (600.0, false), false);
        assert!(!wide.side);
        let side = RowMixer { side: true, ..wide };
        assert_eq!(
            side.strip_height(&two(), FACTS),
            side.fader,
            "as tall as the strip"
        );
        assert!(
            row_width(Layout::Full, true, 2) > row_width(Layout::Full, false, 2),
            "the mixer gets wider"
        );
    }

    #[test]
    fn a_row_of_any_form_fits_in_its_least_height() {
        let channels = [
            Channel {
                levels: Levels::StemKnobs,
                ..Channel::default()
            },
            Channel {
                param: true,
                ..Channel::default()
            },
        ];
        for crossfader in [false, true] {
            for height in (150..700).step_by(7).map(|h| h as f32) {
                for mini in [false, true] {
                    let form = pick(&channels, FACTS, (height, crossfader), mini);
                    let least = least_height_in(&channels, FACTS, crossfader, form);
                    let what = format!("{height} {crossfader} {mini}: {form:?}");
                    if height >= least_height(&channels, FACTS, crossfader, mini) {
                        assert!(least <= height, "{what}: needs {least}");
                    }
                    // At its least height the form's strips fit, the fader
                    // keeps its least room under the EQ.
                    let m = row_mixer_in(&channels, (least, crossfader), form);
                    let strips = m.strip_height(&channels, FACTS);
                    assert!(strips <= m.room + 0.01, "{what}: {strips} in {}", m.room);
                    if !form.side {
                        let eq = tallest_eq(&channels, FACTS, form.layout);
                        assert!(m.fader_under(eq) >= SIDE_FADER_BELOW, "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn mini_strips_lay_four_columns_side_by_side_and_stay_short() {
        let mini = least_height(&two(), FACTS, false, true);
        let compact = least_height(&two(), FACTS, false, false);
        assert!(mini < compact, "{mini} < {compact}");
        let m = row_mixer(&two(), FACTS, (mini, false), true);
        assert_eq!((m.layout, m.side), (Layout::Mini, true));
        assert_eq!(m.strip_height(&two(), FACTS), m.room);
        assert_eq!(
            strip_width(Layout::Mini, true),
            3.0 * column_width(true) + FADER_WIDTH + METER_WIDTH + 4.0 * STRIP_SPACING
        );
    }

    #[test]
    fn what_a_channel_shows_counts_in_its_height() {
        let plain = Channel::default();
        let param = Channel {
            param: true,
            ..plain
        };
        let knob = knob_row(false);
        assert_eq!(
            gain_fx_height(Layout::Full, param, FACTS) - gain_fx_height(Layout::Full, plain, FACTS),
            knob + COLUMN_SPACING
        );
        let four = Facts {
            fx_units: 4,
            four_band: true,
        };
        assert_eq!(
            eq_height(Layout::Full, plain, four) - eq_height(Layout::Full, plain, FACTS),
            knob + COLUMN_SPACING
        );
        assert_eq!(
            gain_fx_height(Layout::Full, plain, four) - gain_fx_height(Layout::Full, plain, FACTS),
            2.0 * TOGGLE_GRID_ROW - ROUTING_ROW
        );
        let stems = Channel {
            levels: Levels::StemKnobs,
            ..plain
        };
        assert_eq!(
            eq_height(Layout::Full, stems, FACTS),
            eq_height(Layout::Full, plain, four)
        );
    }
}
