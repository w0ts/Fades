//! Where and how the automatic transition runs, from both tracks'
//! structure: the incoming track's first drop lands on the outgoing
//! track's landing point (its last break when its outro has no bass, else
//! the end of its music), where the bass swaps. The length comes from the
//! incoming intro and the room in the outgoing outro; the style from a rule
//! (or the one forced in Preferences ▸ Next). A track without drops or
//! breaks gets the plain two-phase fade, placed so it ends with the music.
//!
//! All positions of the plan are bars of the outgoing track, except
//! `cue_bar`, a bar of the incoming one.

use serde::{Deserialize, Serialize};

use super::shape::{Intro, Landing, PHRASE_BARS, Shape};

/// The lengths the automatic choice rounds down to, in bars.
pub const LENGTHS: [u32; 4] = [4, 8, 16, 32];
/// An intro shorter than this is almost none: the drop swap.
pub const SHORT_INTRO_BARS: f64 = 4.0;
/// The long blend fades the outgoing track out over this many bars.
pub const BLEND_TAIL_BARS: f64 = 4.0;
/// The drop swap's rise and fade.
pub const SWAP_BARS: f64 = 1.0;
/// The filter out fades over the rest of the outro, at most this.
pub const FILTER_TAIL_BARS: f64 = 8.0;
/// A start needs this much time ahead to cue the incoming track.
pub const AHEAD_BARS: f64 = 0.5;

/// How the transition sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    /// The incoming track rises over the whole length, bass killed; the
    /// bass swaps at the landing; the outgoing one fades over 4 bars.
    #[serde(rename = "long_blend")]
    LongBlend,
    /// The incoming track comes up in the bar before the landing, the
    /// outgoing one leaves in the bar after it.
    #[serde(rename = "drop_swap")]
    DropSwap,
    /// As the long blend, then the outgoing track's filter sweeps up while
    /// it fades over the rest of its outro.
    #[serde(rename = "filter_out")]
    FilterOut,
    /// Two equal phases: the rise, the bass swap, the fade.
    #[serde(rename = "fade")]
    Fade,
}

impl Style {
    pub const ALL: [Self; 4] = [Self::LongBlend, Self::DropSwap, Self::FilterOut, Self::Fade];

    pub fn name(self) -> &'static str {
        match self {
            Self::LongBlend => "Long blend",
            Self::DropSwap => "Drop swap",
            Self::FilterOut => "Filter out",
            Self::Fade => "Fade",
        }
    }
}

/// The settings a plan follows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setup {
    /// The length from the tracks' structure, else `fixed_bars`.
    pub auto_length: bool,
    pub fixed_bars: u32,
    /// A style forced in the preferences.
    pub style: Option<Style>,
    /// The outgoing channel's filter knob is the plain filter.
    pub filter_ok: bool,
}

/// The outgoing track as the plan sees it.
#[derive(Debug, Clone, Copy)]
pub struct Outgoing<'a> {
    pub shape: &'a Shape,
    /// Its bar now.
    pub now: f64,
    /// The user's mix-out point (fade out cue, last hotcue), in its bars:
    /// the transition starts there.
    pub cue: Option<f64>,
}

/// When the transition may start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timing {
    /// On the structure (Auto DJ), or on the next phrase when that has passed.
    Planned,
    /// On the outgoing track's next phrase (a track loaded from Next).
    Next,
}

/// One transition, ready to run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixPlan {
    pub style: Style,
    /// Its length, in bars.
    pub bars: u32,
    /// Where the incoming track starts, in its bars; `None`: where it is.
    pub cue_bar: Option<f64>,
    /// The incoming track plays from here.
    pub start: f64,
    /// Its fader rises from here to the swap.
    pub rise_from: f64,
    /// The bass swaps here: the incoming track at full, the outgoing killed.
    pub swap: f64,
    /// The outgoing track fades over this many bars after the swap.
    pub tail: f64,
    /// Its filter sweeps up while it fades.
    pub filter: bool,
    pub why: &'static str,
}

/// The length from the intro and the room in the outro: the shorter,
/// rounded down to 4, 8, 16 or 32 bars, never under 4.
pub fn length(intro_bars: f64, room_bars: f64) -> u32 {
    let fit = intro_bars.min(room_bars);
    LENGTHS
        .iter()
        .rev()
        .copied()
        .find(|&l| f64::from(l) <= fit + 1e-9)
        .unwrap_or(LENGTHS[0])
}

/// The style for a transition of `bars` with both tracks' structure known.
pub fn style(bars: u32, intro_bars: f64, bassless_outro: bool) -> Style {
    if bars <= LENGTHS[0] || intro_bars < SHORT_INTRO_BARS {
        Style::DropSwap
    } else if bassless_outro {
        Style::FilterOut
    } else {
        Style::LongBlend
    }
}

/// The earliest bar of the outgoing track the transition may start on,
/// and why: Auto DJ loads the next track before it.
pub fn mix_in_bar(out: &Shape, cue: Option<f64>, setup: Setup) -> (f64, &'static str) {
    if let Some(cue) = cue {
        return (cue, "at its mix-out cue");
    }
    let longest = if setup.auto_length {
        f64::from(LENGTHS[LENGTHS.len() - 1])
    } else {
        f64::from(setup.fixed_bars)
    };
    match out.landing() {
        Some(l) => (
            (l.bar - longest).max(l.room_from),
            "before its landing point",
        ),
        None => (
            out.music_end - 2.0 * f64::from(setup.fixed_bars),
            "to end with its music",
        ),
    }
}

/// The transition with nothing to mix out of: the track comes up at once
/// over `bars`.
pub fn solo(bars: u32) -> MixPlan {
    let length = f64::from(bars.max(1));
    MixPlan {
        style: Style::Fade,
        bars,
        cue_bar: None,
        start: 0.0,
        rise_from: 0.0,
        swap: length,
        tail: 0.0,
        filter: false,
        why: "nothing playing",
    }
}

/// The plan for mixing `incoming` into `out`.
pub fn plan(out: &Outgoing, incoming: &Shape, setup: Setup, timing: Timing) -> MixPlan {
    let intro = incoming.intro();
    let landing = out.shape.landing();
    let bars = choose_bars(out, intro, landing, setup);
    let style = setup.style.unwrap_or(match (intro, landing) {
        (Some(i), Some(l)) => style(bars, i.bars(), l.bassless),
        _ => Style::Fade,
    });
    let length = f64::from(bars);
    let (rise, mut tail) = match style {
        Style::LongBlend => (length, BLEND_TAIL_BARS.min(length)),
        Style::DropSwap => (SWAP_BARS, SWAP_BARS),
        Style::FilterOut => (length, FILTER_TAIL_BARS),
        Style::Fade => (length, length),
    };
    let (cue_bar, lead) = match intro {
        Some(i) => {
            let cue = (i.drop - length).max(0.0);
            (Some(cue), i.drop - cue)
        }
        None => (None, rise),
    };
    let rise = rise.min(lead);
    let (mut swap, why) = place(out, landing, style, lead, tail);
    if style == Style::FilterOut {
        tail = (out.shape.music_end - swap).clamp(SWAP_BARS, FILTER_TAIL_BARS);
    }
    if swap + tail > out.shape.end {
        swap = (out.shape.end - tail).floor();
    }
    let mut plan = MixPlan {
        style,
        bars,
        cue_bar,
        start: swap - lead,
        rise_from: swap - rise,
        swap,
        tail,
        filter: style == Style::FilterOut && setup.filter_ok,
        why,
    };
    if timing == Timing::Next || plan.start < out.now + AHEAD_BARS {
        plan = on_next_phrase(plan, out);
    }
    plan
}

fn choose_bars(
    out: &Outgoing,
    intro: Option<Intro>,
    landing: Option<Landing>,
    setup: Setup,
) -> u32 {
    let room = match (out.cue, landing) {
        (Some(cue), _) => out.shape.music_end - cue,
        (None, Some(l)) => l.room(),
        (None, None) => return setup.fixed_bars,
    };
    match intro {
        Some(i) if setup.auto_length => length(i.bars(), room),
        _ => setup.fixed_bars,
    }
}

/// Where the bass swaps: after the user's cue, on the landing point, or
/// early enough that the fade ends with the music.
fn place(
    out: &Outgoing,
    landing: Option<Landing>,
    style: Style,
    lead: f64,
    tail: f64,
) -> (f64, &'static str) {
    if let Some(cue) = out.cue {
        return (cue.round() + lead, "from its mix-out cue");
    }
    match landing {
        Some(l) if style != Style::Fade => (
            l.bar,
            if l.bassless {
                "lands on its last break"
            } else {
                "lands where its music ends"
            },
        ),
        _ => ((out.shape.music_end - tail).floor(), "ends with its music"),
    }
}

/// `plan` moved to start on the outgoing track's next phrase line, or its
/// next bar when the phrase leaves too little room before its end.
fn on_next_phrase(plan: MixPlan, out: &Outgoing) -> MixPlan {
    let earliest = out.now + AHEAD_BARS;
    let phrase = (earliest / PHRASE_BARS).ceil() * PHRASE_BARS;
    let span = plan.swap - plan.start + plan.tail;
    let (start, why) = if phrase + span <= out.shape.end {
        (phrase, "on its next phrase")
    } else {
        (earliest.ceil(), "on its next bar")
    };
    let shift = start - plan.start;
    MixPlan {
        start,
        rise_from: plan.rise_from + shift,
        swap: plan.swap + shift,
        why,
        ..plan
    }
}
