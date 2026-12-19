//! A track's section map: consecutive parts that start on bars, each with
//! a kind (intro, groove, build, drop…).
//!
//! The audio is first reduced to a few levels per bar ([`BarLevels`]: the
//! kick, the bass, the rest of the drums, the other instruments, the voice
//! when the track has stems, and the whole), from the track's stems when it
//! has them, else from bands of the mix (`levels`). The rules ([`parts`])
//! work on those levels alone:
//!
//! - Boundaries fall on 4-bar phrases: the phrase grid's offset is the one
//!   where the levels change most, and a phrase line becomes a boundary
//!   where the levels of the four bars after it differ enough from the four
//!   bars before it.
//! - Each part's kind comes from what plays in it (see [`PartKind`]).
//!   Neighbours of one kind are one part, unless the change between them is
//!   a strong one ([`KEEP`]).
//!
//! Bars come from [`bar_starts`], the one place the map reads the grid.

mod levels;
#[cfg(test)]
mod tests;

use fades_formats::tempo::TempoMap;

pub use levels::{from_mix, from_stems, low_end};

/// What a part of a track is. Stored by [`PartKind::key`]; the list is
/// open: a later version may add kinds, and an unknown key is kept as text
/// by whoever stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartKind {
    /// Before the first full part (kick and bass together).
    Intro,
    /// A full part that does not follow a lower one: the body of the track.
    Groove,
    /// A part without the full beat whose level rises towards its end, or
    /// one without it right before a drop.
    Build,
    /// The first full part after a lower one (down, build or break), and
    /// the full parts that go straight on from it.
    Drop,
    /// A part of more than four bars without the full beat, that does not
    /// rise: the breakdown.
    Down,
    /// Four bars or fewer without the full beat, between full parts.
    Break,
    /// A part where the voice sings (needs stems).
    Vocal,
    /// A sung part clearly louder than the other sung parts (needs stems).
    Chorus,
    /// A full part without the voice between two sung parts (needs stems).
    Bridge,
    /// After the last full part.
    Outro,
}

impl PartKind {
    pub const ALL: [Self; 10] = [
        Self::Intro,
        Self::Groove,
        Self::Build,
        Self::Drop,
        Self::Down,
        Self::Break,
        Self::Vocal,
        Self::Chorus,
        Self::Bridge,
        Self::Outro,
    ];

    /// The stored word of the kind; never changes once released.
    pub fn key(self) -> &'static str {
        match self {
            Self::Intro => "intro",
            Self::Groove => "groove",
            Self::Build => "build",
            Self::Drop => "drop",
            Self::Down => "down",
            Self::Break => "break",
            Self::Vocal => "vocal",
            Self::Chorus => "chorus",
            Self::Bridge => "bridge",
            Self::Outro => "outro",
        }
    }

    /// The kind of a stored word, whatever its case; `None` for a word of a
    /// later version or one typed by hand.
    pub fn from_key(key: &str) -> Option<Self> {
        let key = key.trim();
        Self::ALL
            .into_iter()
            .find(|k| k.key().eq_ignore_ascii_case(key))
    }
}

/// One part: from bar `start` (an index into the track's bars) for `bars`
/// bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub start: usize,
    pub bars: usize,
    pub kind: PartKind,
}

/// The levels of one bar, each from 0 up. Only how they compare within a
/// track counts: [`parts`] scales each to the track's own.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BarLevels {
    pub kick: f32,
    /// The low end, the kick's included: with stems, wherever the separator
    /// put it (see `levels`).
    pub bass: f32,
    /// The drums apart from the kick: hats, snares, rolls.
    pub drums: f32,
    /// Everything that is not drums, bass or voice.
    pub other: f32,
    /// The voice; `None` when it cannot be told apart (no stems). On the
    /// same scale as `loud`, so how much of the whole it is shows.
    pub vocal: Option<f32>,
    /// The whole.
    pub loud: f32,
}

/// A part's start in seconds and its kind, as the app keeps it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub start_s: f64,
    pub kind: PartKind,
}

/// The bars of a track of `duration` seconds on `map`: the start of each
/// bar, and the end of the last. The one source of bars for the section
/// map (today the grid's; downbeats found apart can take its place here).
pub fn bar_starts(map: &TempoMap, duration: f64) -> Vec<f64> {
    crate::sections::bar_bounds(map, duration)
}

/// The parts placed on `bars` ([`bar_starts`]).
pub fn place(parts: &[Part], bars: &[f64]) -> Vec<Placed> {
    parts
        .iter()
        .filter_map(|p| {
            Some(Placed {
                start_s: *bars.get(p.start)?,
                kind: p.kind,
            })
        })
        .collect()
}

/// Bars in a phrase: boundaries fall on multiples of this.
pub const PHRASE: usize = 4;
/// Fewer bars than this make no map.
const MIN_BARS: usize = 2 * PHRASE;
/// How much the levels must change across a phrase line to start a part
/// (the weighted sum of the changes, each level scaled to 1).
const BOUNDARY: f32 = 0.35;
/// How much clearer a change must be on a line halfway through an 8-bar
/// phrase.
const HALF_LINE: f32 = 1.5;
/// How much the levels must change between two parts of the same kind for
/// them to stay two. Chosen on the User's tracks against rekordbox's phrases
/// (Fades Plus, docs/algorithm-benchmark.md).
const KEEP: f32 = 0.7;
/// How much each level counts in a change.
const WEIGHTS: Weights = Weights {
    kick: 1.0,
    bass: 1.0,
    drums: 0.5,
    other: 0.5,
    vocal: 0.8,
    loud: 0.4,
};
/// A level at least this high (scaled) is on.
const ON: f32 = 0.45;
/// A part's level rising at least this much from its first third to its
/// last is a build.
const RISE: f32 = 0.12;
/// Bars of the track with the voice on for it to count as sung.
const SUNG_SHARE: f32 = 0.2;
/// How far apart the quietest and the loudest sung parts must be for
/// choruses to stand out.
const CHORUS_LIFT: f32 = 0.2;
/// The voice counts only where it is at least this share of the whole at
/// its loudest: a voice stem holding only effects and tails is no voice.
const VOCAL_SHARE: f32 = 0.12;
/// Bars of the track with a level on for that level to count at all.
const PRESENT_SHARE: f32 = 0.2;

struct Weights {
    kick: f32,
    bass: f32,
    drums: f32,
    other: f32,
    vocal: f32,
    loud: f32,
}

/// The parts of a track from its bar levels, in order, covering every bar.
/// Empty for a track shorter than eight bars.
pub fn parts(levels: &[BarLevels]) -> Vec<Part> {
    if levels.len() < MIN_BARS {
        return Vec::new();
    }
    let scaled = scale(levels);
    let bounds = boundaries(&scaled);
    let spans: Vec<(usize, usize)> = bounds
        .iter()
        .zip(bounds.iter().skip(1).chain([&scaled.len()]))
        .map(|(&a, &b)| (a, b))
        .collect();
    let kinds = label(&scaled, &spans);
    let labelled = spans
        .iter()
        .zip(kinds)
        .map(|(&(a, b), kind)| Part {
            start: a,
            bars: b - a,
            kind,
        })
        .collect();
    merge(&scaled, absorb_short(&scaled, merge(&scaled, labelled)))
}

/// Whether a part this short stands on its own: a break and a build are
/// short by nature, the intro and the outro are where the track says.
fn may_be_short(part: &Part) -> bool {
    part.bars >= MIN_BARS
        || matches!(
            part.kind,
            PartKind::Break | PartKind::Build | PartKind::Intro | PartKind::Outro
        )
}

/// `parts` with each part shorter than a phrase pair (and not short by
/// nature) taken into the neighbour it sounds most like.
fn absorb_short(levels: &[BarLevels], parts: Vec<Part>) -> Vec<Part> {
    let Some(at) = parts.iter().position(|p| !may_be_short(p)) else {
        return parts;
    };
    let span = |p: &Part| mean(levels, p.start, p.start + p.bars);
    let short = span(&parts[at]);
    let distance = |n: Option<usize>| n.map_or(f32::INFINITY, |n| change(&short, &span(&parts[n])));
    let before = at.checked_sub(1);
    let after = (at + 1 < parts.len()).then_some(at + 1);
    let into = if distance(before) <= distance(after) {
        before
    } else {
        after
    };
    let Some(into) = into else {
        return parts;
    };
    let (from, to) = (at.min(into), at.max(into));
    let joined = Part {
        start: parts[from].start,
        bars: parts[from].bars + parts[to].bars,
        kind: parts[into].kind,
    };
    let next: Vec<Part> = parts[..from]
        .iter()
        .copied()
        .chain([joined])
        .chain(parts[to + 1..].iter().copied())
        .collect();
    absorb_short(levels, next)
}

/// Each level over the track's own high mark (its 95th percentile), so a
/// level at 1 is as loud as it gets in this track.
fn scale(levels: &[BarLevels]) -> Vec<BarLevels> {
    let top = |f: &dyn Fn(&BarLevels) -> f32| {
        let mut v: Vec<f32> = levels.iter().map(f).filter(|x| x.is_finite()).collect();
        v.sort_by(f32::total_cmp);
        let at = ((v.len() as f32 * 0.95) as usize).min(v.len().saturating_sub(1));
        v.get(at).copied().unwrap_or(0.0)
    };
    let tops = BarLevels {
        kick: top(&|l| l.kick),
        bass: top(&|l| l.bass),
        drums: top(&|l| l.drums),
        other: top(&|l| l.other),
        vocal: None,
        loud: top(&|l| l.loud),
    };
    let vocal_top = top(&|l| l.vocal.unwrap_or(0.0));
    let tops = BarLevels {
        vocal: (levels.iter().any(|l| l.vocal.is_some()) && vocal_top >= VOCAL_SHARE * tops.loud)
            .then_some(vocal_top),
        ..tops
    };
    let by = |x: f32, top: f32| {
        if top > 1e-9 && x.is_finite() {
            (x / top).min(1.5)
        } else {
            0.0
        }
    };
    levels
        .iter()
        .map(|l| BarLevels {
            kick: by(l.kick, tops.kick),
            bass: by(l.bass, tops.bass),
            drums: by(l.drums, tops.drums),
            other: by(l.other, tops.other),
            vocal: tops.vocal.map(|t| by(l.vocal.unwrap_or(0.0), t)),
            loud: by(l.loud, tops.loud),
        })
        .collect()
}

/// The mean levels of bars `from..to`.
fn mean(levels: &[BarLevels], from: usize, to: usize) -> BarLevels {
    let span = &levels[from.min(levels.len())..to.min(levels.len())];
    let n = span.len().max(1) as f32;
    let sum = |f: &dyn Fn(&BarLevels) -> f32| span.iter().map(f).sum::<f32>() / n;
    BarLevels {
        kick: sum(&|l| l.kick),
        bass: sum(&|l| l.bass),
        drums: sum(&|l| l.drums),
        other: sum(&|l| l.other),
        vocal: span
            .first()
            .and_then(|l| l.vocal)
            .map(|_| sum(&|l| l.vocal.unwrap_or(0.0))),
        loud: sum(&|l| l.loud),
    }
}

/// How much the levels change from `a` to `b`, weighted.
fn change(a: &BarLevels, b: &BarLevels) -> f32 {
    let weights = &WEIGHTS;
    let vocal = match (a.vocal, b.vocal) {
        (Some(from), Some(to)) => (from - to).abs() * weights.vocal,
        _ => 0.0,
    };
    (a.kick - b.kick).abs() * weights.kick
        + (a.bass - b.bass).abs() * weights.bass
        + (a.drums - b.drums).abs() * weights.drums
        + (a.other - b.other).abs() * weights.other
        + (a.loud - b.loud).abs() * weights.loud
        + vocal
}

/// The change across the line before bar `at`: the phrase after it
/// against the phrase before it.
fn novelty(levels: &[BarLevels], at: usize) -> f32 {
    let before = mean(levels, at.saturating_sub(PHRASE), at);
    let after = mean(levels, at, at + PHRASE);
    change(&before, &after)
}

/// The bars where parts start: 0, then the phrase lines (on the offset
/// where the levels change most) where they change enough. A line halfway
/// through an 8-bar phrase needs a clearer change ([`HALF_LINE`]).
fn boundaries(levels: &[BarLevels]) -> Vec<usize> {
    let n = levels.len();
    let lines = |offset: usize, step: usize| (offset..n).step_by(step).filter(|&b| b >= PHRASE);
    // Squared, so a change caught whole outweighs the same change caught
    // in halves by two lines.
    let total = |offset: usize, step: usize| {
        lines(offset, step)
            .map(|b| novelty(levels, b).powi(2))
            .sum::<f32>()
    };
    let best = |offsets: &mut dyn Iterator<Item = usize>, step: usize| {
        offsets
            .max_by(|&a, &b| total(a, step).total_cmp(&total(b, step)).then(b.cmp(&a)))
            .unwrap_or(0)
    };
    let offset = best(&mut (0..PHRASE), PHRASE);
    let long = best(&mut [offset, offset + PHRASE].into_iter(), 2 * PHRASE);
    std::iter::once(0)
        .chain(lines(offset, PHRASE).filter(|&b| {
            let needed = if (b + 2 * PHRASE - long % (2 * PHRASE)).is_multiple_of(2 * PHRASE) {
                BOUNDARY
            } else {
                BOUNDARY * HALF_LINE
            };
            b + PHRASE / 2 <= n && novelty(levels, b) >= needed
        }))
        .collect()
}

/// What the whole track holds: which levels play in enough of it to count.
struct Track {
    kick: bool,
    bass: bool,
    sung: bool,
}

impl Track {
    fn of(levels: &[BarLevels]) -> Self {
        let share = |f: &dyn Fn(&BarLevels) -> bool| {
            levels.iter().filter(|l| f(l)).count() as f32 / levels.len().max(1) as f32
        };
        Self {
            kick: share(&|l| l.kick >= ON) >= PRESENT_SHARE,
            bass: share(&|l| l.bass >= ON) >= PRESENT_SHARE,
            sung: share(&|l| l.vocal.is_some_and(|v| v >= ON)) >= SUNG_SHARE,
        }
    }

    /// Whether a part with mean levels `m` has the track's full beat: the
    /// kick and the bass where the track has them, else its loudest level.
    fn full(&self, m: &BarLevels) -> bool {
        if !self.kick && !self.bass {
            return m.loud >= ON + 0.1;
        }
        (m.kick >= ON || !self.kick) && (m.bass >= ON || !self.bass)
    }
}

/// Whether bars `from..to` rise: the build's sign.
fn rises(levels: &[BarLevels], (from, to): (usize, usize)) -> bool {
    let third = ((to - from) / 3).max(1);
    let lift = |m: BarLevels| (m.drums + m.other + m.loud) / 3.0;
    let first = lift(mean(levels, from, from + third));
    let last = lift(mean(levels, to - third, to));
    last - first >= RISE
}

/// The kind of each span.
fn label(levels: &[BarLevels], spans: &[(usize, usize)]) -> Vec<PartKind> {
    let track = Track::of(levels);
    let means: Vec<BarLevels> = spans.iter().map(|&(a, b)| mean(levels, a, b)).collect();
    let full: Vec<bool> = means.iter().map(|m| track.full(m)).collect();
    let sung: Vec<bool> = means
        .iter()
        .map(|m| track.sung && m.vocal.is_some_and(|v| v >= ON))
        .collect();
    let (Some(first), Some(last)) = (full.iter().position(|&f| f), full.iter().rposition(|&f| f))
    else {
        // Nothing full: sung parts where the voice is, the rest a groove.
        return sung
            .iter()
            .map(|&s| if s { PartKind::Vocal } else { PartKind::Groove })
            .collect();
    };
    let mut kinds: Vec<PartKind> = (0..spans.len())
        .map(|i| {
            if i < first {
                return PartKind::Intro;
            }
            if i > last {
                return PartKind::Outro;
            }
            if full[i] {
                if i > first && !full[i - 1] {
                    PartKind::Drop
                } else if sung[i] {
                    PartKind::Vocal
                } else {
                    PartKind::Groove
                }
            } else if rises(levels, spans[i]) || full.get(i + 1) == Some(&true) && i < last {
                // Lower than the beat and rising, or the last part before
                // the beat comes back: the build towards it.
                if spans[i].1 - spans[i].0 <= PHRASE && !rises(levels, spans[i]) {
                    PartKind::Break
                } else {
                    PartKind::Build
                }
            } else if sung[i] {
                PartKind::Vocal
            } else {
                PartKind::Down
            }
        })
        .collect();
    // The beat going on straight after a drop is still the drop.
    for i in 1..kinds.len() {
        if kinds[i] == PartKind::Groove && kinds[i - 1] == PartKind::Drop {
            kinds[i] = PartKind::Drop;
        }
    }
    // A full part without the voice between two sung ones.
    for i in 1..kinds.len().saturating_sub(1) {
        let between =
            kinds[..i].contains(&PartKind::Vocal) && kinds[i + 1..].contains(&PartKind::Vocal);
        if kinds[i] == PartKind::Groove && between && track.sung {
            kinds[i] = PartKind::Bridge;
        }
    }
    choruses(&means, &mut kinds);
    if intro_rises(levels, spans, first) {
        kinds[first - 1] = PartKind::Build;
    }
    kinds
}

/// Whether the last intro part (before the first full part `first`) rises
/// into it, and is not the track's first part.
fn intro_rises(levels: &[BarLevels], spans: &[(usize, usize)], first: usize) -> bool {
    first >= 2 && rises(levels, spans[first - 1])
}

/// The sung parts clearly louder than the quieter ones become choruses
/// (over halfway between the quietest and the loudest, when those are
/// [`CHORUS_LIFT`] apart), when there are three sung parts or more.
fn choruses(means: &[BarLevels], kinds: &mut [PartKind]) {
    let sung: Vec<usize> = (0..kinds.len())
        .filter(|&i| kinds[i] == PartKind::Vocal)
        .collect();
    if sung.len() < 3 {
        return;
    }
    let louds = sung.iter().map(|&i| means[i].loud);
    let low = louds.clone().fold(f32::INFINITY, f32::min);
    let high = louds.fold(f32::NEG_INFINITY, f32::max);
    if high - low < CHORUS_LIFT {
        return;
    }
    let middle = f32::midpoint(low, high);
    for i in sung {
        if means[i].loud > middle {
            kinds[i] = PartKind::Chorus;
        }
    }
}

/// Neighbours of the same kind as one part, unless the levels change by
/// [`KEEP`] or more between them.
fn merge(levels: &[BarLevels], parts: Vec<Part>) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::with_capacity(parts.len());
    for p in parts {
        match out.last_mut() {
            Some(last) if last.kind == p.kind && novelty(levels, p.start) < KEEP => {
                last.bars += p.bars;
            }
            _ => out.push(p),
        }
    }
    out
}
