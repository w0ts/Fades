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
/// Between two widgets of a column (touch: room for a finger between the
/// knobs and the KILL and ON buttons).
pub const COLUMN_SPACING: f32 = if cfg!(target_os = "ios") { 5.0 } else { 2.0 };
/// Between the EQ and the fader under it: the column's spacing and a
/// space of its own.
pub const FADER_GAP: f32 = COLUMN_SPACING + 6.0;
/// Between the columns (and the meter) of a strip.
pub const STRIP_SPACING: f32 = 3.0;
/// The room between the three columns of a strip in the `Three` layout.
pub const THREE_SPACING: f32 = 10.0;
/// Between two strips.
pub const STRIP_GAP: f32 = 10.0;
/// Between the strips and the crossfader.
pub const ROW_SPACING: f32 = 6.0;
pub const METER_WIDTH: f32 = 4.0;
/// The FX routing row: at least as tall as a button row.
pub const ROUTING_ROW: f32 = if cfg!(target_os = "ios") { 38.0 } else { 24.0 };
pub const STEM_SWITCH: f32 = if cfg!(target_os = "ios") { 30.0 } else { 16.0 };
/// The headphone cue and the crossfader side buttons, and the space above.
pub const CUE_BUTTON: f32 = if cfg!(target_os = "ios") { 34.0 } else { 20.0 };
pub const CUE_SPACE: f32 = 2.0;
/// The crossfader under the strips, its spacing included.
pub const CROSSFADER: f32 = ROW_SPACING + 2.0 + FADER_WIDTH;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Full,
    Compact,
    /// Four columns per channel, for Micro decks.
    Mini,
    /// Three columns per channel, with the compact knobs, for a wide touch
    /// screen: the fader with its meter, then gain and EQ, then the FX
    /// knob and routing, key, cue and the crossfader side.
    Three,
    /// Two columns per channel, for a tall screen: all the buttons and
    /// knobs in one column (gain, the EQ, the FX knob and routing, key, cue
    /// and the crossfader side), the fader with its meter beside it.
    Single,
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
    pub levels: Levels,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            param: false,
            levels: Levels::Eq,
        }
    }
}

/// What every channel shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub fx_units: usize,
    pub four_band: bool,
    /// A column of the stem volumes stands beside the EQ (`Layout::Three`).
    pub stem_column: bool,
    /// An external mixer does the EQ, the filter and the limiter: the strips
    /// have no EQ and no filter / FX knob.
    pub external: bool,
}

/// Whether `channel`'s strip has no levels column: the EQ is what stands
/// there, and an external mixer takes it away.
pub fn eq_gone(channel: Channel, facts: Facts) -> bool {
    facts.external && channel.levels == Levels::Eq
}

/// How many of `channels` have no levels column.
pub fn gone_count(channels: &[Channel], facts: Facts) -> usize {
    channels.iter().filter(|&&c| eq_gone(c, facts)).count()
}

/// The gap between an EQ `eq` tall and the fader under it: none without EQ.
fn fader_gap(eq: f32) -> f32 {
    if eq > 0.0 { FADER_GAP } else { 0.0 }
}

/// Knob size in the mixer: smaller in the compact layouts.
pub fn diameter(compact: bool) -> f32 {
    match (cfg!(target_os = "ios"), compact) {
        (true, true) => 38.0,
        (true, false) => 44.0,
        (false, true) => 30.0,
        (false, false) => 36.0,
    }
}

/// On a touch device the kill (or on) switch of a knob is a pill on a line
/// of its own under the knob's name, a finger wide; elsewhere a small lamp
/// beside the knob.
pub const KILL_ROW: f32 = if cfg!(target_os = "ios") { 30.0 } else { 0.0 };

/// A knob with its name and, on a touch device, its pill.
pub fn switched_row(compact: bool) -> f32 {
    knob_row(compact)
        + if KILL_ROW > 0.0 {
            KILL_ROW + COLUMN_SPACING
        } else {
            0.0
        }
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
    if eq_gone(channel, facts) {
        return 0.0;
    }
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
    let row = match channel.levels {
        // A stem knob has its mute switch under it, as an EQ band its kill.
        Levels::StemKnobs | Levels::Eq | Levels::StemFaders => switched_row(layout.compact()),
    };
    stack(&vec![row; knobs])
}

/// The column of the four stem volumes beside the EQ.
pub fn stem_column_height(layout: Layout) -> f32 {
    stack(&[switched_row(layout.compact()); fades_engine::STEMS])
}

/// Gain, the FX knob (and its parameter), the stem switch and the FX
/// routing. The stem switch keeps its room on every channel, with stems
/// or not, so the strips line up row for row.
pub fn gain_fx_height(layout: Layout, channel: Channel, facts: Facts) -> f32 {
    let knob = knob_row(layout.compact());
    let mut parts = vec![knob];
    if !facts.external {
        parts.push(switched_row(layout.compact()));
        if channel.param {
            parts.push(knob);
        }
    }
    parts.push(STEM_SWITCH);
    let rows = facts.fx_units.div_ceil(2) as f32;
    if matches!(layout, Layout::Three | Layout::Single) {
        // The routing buttons one over the other, as wide as the column.
        parts.push(stack(&vec![CUE_BUTTON; facts.fx_units.max(1)]));
    } else {
        parts.push((rows * TOGGLE_GRID_ROW).max(ROUTING_ROW));
    }
    stack(&parts)
}

/// The key knob, the cue and the crossfader side. A live input's strip
/// has no key, but keeps its room: a strip is as tall live or not.
pub fn key_cue_height(layout: Layout) -> f32 {
    knob_row(layout.compact()) + COLUMN_SPACING + CUE_SPACE + stack(&[CUE_BUTTON, CUE_BUTTON])
}

/// The outer column of the full and compact strips.
pub fn outer_height(layout: Layout, channel: Channel, facts: Facts) -> f32 {
    gain_fx_height(layout, channel, facts) + COLUMN_SPACING + key_cue_height(layout)
}

/// The FX knob with its parameter, the stem switch and the routing, the
/// key, the cue and the crossfader side: the third column of `Layout::Three`.
pub fn fx_key_height(layout: Layout, channel: Channel, facts: Facts) -> f32 {
    gain_fx_height(layout, channel, facts) - knob_row(layout.compact())
        + key_cue_height(layout)
        + COLUMN_SPACING * 2.0
}

/// Gain over the EQ: the second column of `Layout::Three`.
pub fn gain_eq_height(layout: Layout, channel: Channel, facts: Facts) -> f32 {
    let eq = eq_height(layout, channel, facts);
    if eq == 0.0 {
        return knob_row(layout.compact());
    }
    knob_row(layout.compact()) + COLUMN_SPACING + eq
}

/// What a strip needs, its fader aside.
pub fn strip_least(layout: Layout, channel: Channel, facts: Facts) -> f32 {
    let eq = eq_height(layout, channel, facts);
    if layout == Layout::Single {
        gain_eq_height(layout, channel, facts)
            + COLUMN_SPACING
            + fx_key_height(layout, channel, facts)
    } else if layout == Layout::Three {
        let stems = if facts.stem_column {
            stem_column_height(layout)
        } else {
            0.0
        };
        if eq_gone(channel, facts) {
            // The gain joins the one column left.
            return outer_height(layout, channel, facts).max(stems);
        }
        gain_eq_height(layout, channel, facts)
            .max(fx_key_height(layout, channel, facts))
            .max(stems)
    } else if layout == Layout::Mini {
        eq.max(gain_fx_height(layout, channel, facts))
            .max(key_cue_height(layout))
    } else {
        eq.max(outer_height(layout, channel, facts))
    }
}

/// A strip's width.
pub fn strip_width(layout: Layout, side: bool) -> f32 {
    strip_width_of(layout, side, false)
}

/// A strip's width, `gone`: it has no levels column (see `eq_gone`). The
/// fader then stands where the EQ was, so a full or compact strip has it
/// under, never beside.
pub fn strip_width_of(layout: Layout, side: bool, gone: bool) -> f32 {
    let column = column_width(layout.compact());
    if layout == Layout::Single {
        return column + FADER_WIDTH + METER_WIDTH + 4.0 * THREE_SPACING;
    }
    if layout == Layout::Three {
        let columns = if gone { 1.0 } else { 2.0 };
        return columns * column
            + FADER_WIDTH
            + METER_WIDTH
            + (3.0 + columns - 1.0) * THREE_SPACING;
    }
    if layout == Layout::Mini {
        let columns = if gone { 2.0 } else { 3.0 };
        return columns * column + FADER_WIDTH + METER_WIDTH + (columns + 1.0) * STRIP_SPACING;
    }
    let side = side && !gone;
    let fader = if side {
        STRIP_SPACING + FADER_WIDTH
    } else {
        0.0
    };
    2.0 * column + METER_WIDTH + 2.0 * STRIP_SPACING + fader
}

/// A row of `count` strips.
pub fn row_width(layout: Layout, side: bool, count: usize) -> f32 {
    row_width_of(layout, side, (count, 0))
}

/// A row of `count` strips, `gone` of which have no levels column.
pub fn row_width_of(layout: Layout, side: bool, (count, gone): (usize, usize)) -> f32 {
    let gaps = count.saturating_sub(1) as f32;
    let gone = gone.min(count);
    (count - gone) as f32 * strip_width_of(layout, side, false)
        + gone as f32 * strip_width_of(layout, side, true)
        + gaps * STRIP_GAP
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
    /// Of that width, what is spare room the strips are spread over (their
    /// own width is `width - extra`).
    pub extra: f32,
    /// Of the spare width, what each strip takes into itself, spread between
    /// its fader, meter and columns (the `Single` and `Three` layouts; the
    /// other layouts spread it round their strips).
    pub grow: f32,
    pub crossfader: bool,
    /// The crossfader has a card of its own under the strips' (the touch hub).
    pub xf_card: bool,
    /// Where the stem volumes are.
    pub stems: StemPlace,
}

/// Where a strip has the stem volumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StemPlace {
    /// Where the strip's STEM switch puts them.
    Switch,
    /// A column of their own beside the EQ, always (the touch hub's Mixer
    /// page, where there is room for both).
    Beside,
}

impl RowMixer {
    /// The same mixer given `extra` more points of width, spread over its strips.
    pub fn widened(self, extra: f32, strips: usize) -> Self {
        let extra = extra.max(0.0);
        Self {
            width: self.width + extra,
            extra,
            grow: extra / strips.max(1) as f32,
            ..self
        }
    }

    /// The fader under an EQ `eq` tall: all the room left under it.
    pub fn fader_under(&self, eq: f32) -> f32 {
        (self.room - eq - fader_gap(eq)).clamp(MIN_FADER, MAX_FADER)
    }

    /// How tall the strips (and their meters) are.
    pub fn strip_height(&self, channels: &[Channel], facts: Facts) -> f32 {
        let tallest = channels
            .iter()
            .map(|&c| {
                let least = strip_least(self.layout, c, facts);
                if matches!(self.layout, Layout::Single | Layout::Three) {
                    least.max(self.room)
                } else if self.side {
                    least.max(self.fader)
                } else {
                    let eq = eq_height(self.layout, c, facts);
                    least.max(eq + fader_gap(eq) + self.fader_under(eq))
                }
            })
            .fold(0.0, f32::max);
        tallest.max(MIN_FADER)
    }
}

/// The crossfader's share of the card, when the row has it.
/// The room between the strips' card and the crossfader's.
pub const CROSSFADER_GAP: f32 = 6.0;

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
    let eq = tallest_eq(channels, facts, layout);
    let under = room - eq - fader_gap(eq);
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
        let eq = tallest_eq(channels, facts, form.layout);
        eq + fader_gap(eq) + SIDE_FADER_BELOW
    };
    strips.max(under) + around
}

/// The mixer of a row `height` tall, in the form `form` (at least
/// `least_height_in` tall).
pub fn row_mixer_in(
    (channels, facts): (&[Channel], Facts),
    (height, crossfader): (f32, bool),
    form: Form,
) -> RowMixer {
    let room = height - CARD_MARGINS - crossfader_height(crossfader);
    RowMixer {
        layout: form.layout,
        side: form.side,
        room,
        fader: room.clamp(MIN_FADER, MAX_FADER),
        width: row_width_of(
            form.layout,
            form.side,
            (channels.len(), gone_count(channels, facts)),
        ),
        extra: 0.0,
        grow: 0.0,
        crossfader,
        xf_card: false,
        stems: StemPlace::Switch,
    }
}

/// The room between the columns of a `Layout::Three` strip that has the
/// stem volumes' column too (five gaps, counting the one before the fader):
/// a little less, to fit four strips in a tablet.
pub const BESIDE_SPACING: f32 = 6.0;

/// What the stem volumes' column adds to a `Layout::Three` strip.
pub fn stem_column_width() -> f32 {
    let column = column_width(true);
    (3.0 * column + FADER_WIDTH + METER_WIDTH + 5.0 * BESIDE_SPACING)
        - strip_width(Layout::Three, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACTS: Facts = Facts {
        fx_units: 2,
        four_band: false,
        stem_column: false,
        external: false,
    };

    /// The mixer of a row `height` tall in the form `pick` gives it.
    fn row_mixer(
        channels: &[Channel],
        facts: Facts,
        (height, crossfader): (f32, bool),
        mini: bool,
    ) -> RowMixer {
        let form = pick(channels, facts, (height, crossfader), mini);
        row_mixer_in((channels, facts), (height, crossfader), form)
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
                    let m = row_mixer_in((&channels, FACTS), (least, crossfader), form);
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
            stem_column: false,
            external: false,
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
