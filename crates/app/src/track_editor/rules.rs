//! The Track Editor's rules, without drawing: what the big waveform shows
//! and how it zooms and scrolls, the bars, the tempo curve, what the
//! pointer takes, the helpers' kinds and how far the grid strays from one
//! tempo.

use fades_formats::tempo::{Beats, HelperKind, TempoMap, is_bar_one};
use fades_library::grid_versions::{GridVersions, InUse};

/// The narrowest the big waveform shows, s: zoomed in all the way, a beat
/// or two, drawn from the samples themselves.
pub const MIN_SPAN_S: f64 = 0.5;
/// The widest it shows while the track's length is not known, s; once it
/// is, the whole track ([`widest_span_s`]).
pub const MAX_SPAN_S: f64 = 900.0;
/// What it shows of a track just loaded, s.
pub const DEFAULT_SPAN_S: f64 = 16.0;
/// One zoom step (a wheel notch or − / +).
pub const ZOOM_STEP: f64 = 1.25;
/// How near the pointer (px) a mark must be to be taken.
pub const REACH_PX: f32 = 7.0;
/// Room left before the start of the track and after its end, as a share
/// of the span shown.
const MARGIN: f64 = 0.1;
/// While the track plays, the view moves on when the playhead passes this
/// share of it.
const FOLLOW_AT: f64 = 0.9;
/// Grid lines of one kind this far apart (px) or more show fully; closer,
/// they fade, and at [`GRID_GONE_PX`] apart they are gone.
pub const GRID_FULL_PX: f32 = 24.0;
pub const GRID_GONE_PX: f32 = 8.0;
/// A phrase of the grid, in beats: eight bars.
pub const PHRASE_BEATS: f64 = 32.0;

/// The widest the big waveform shows a track `duration_s` long: the whole
/// track across the width, no further.
pub fn widest_span_s(duration_s: f64) -> f64 {
    if duration_s.is_finite() && duration_s > 0.0 {
        duration_s.max(MIN_SPAN_S)
    } else {
        MAX_SPAN_S
    }
}

/// The seconds the big waveform shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub start_s: f64,
    pub span_s: f64,
}

impl Default for View {
    fn default() -> Self {
        Self {
            start_s: -DEFAULT_SPAN_S * MARGIN,
            span_s: DEFAULT_SPAN_S,
        }
    }
}

impl View {
    pub fn window(self) -> (f64, f64) {
        (self.start_s, self.start_s + self.span_s)
    }

    /// Zoomed by `factor` (above 1: out) around `around_s`, which stays
    /// under the pointer.
    #[must_use]
    pub fn zoomed(self, factor: f64, around_s: f64, duration_s: f64) -> Self {
        if !(factor.is_finite() && factor > 0.0 && around_s.is_finite()) {
            return self;
        }
        let span_s = (self.span_s * factor).clamp(MIN_SPAN_S, widest_span_s(duration_s));
        let share = ((around_s - self.start_s) / self.span_s).clamp(0.0, 1.0);
        Self {
            start_s: around_s - share * span_s,
            span_s,
        }
        .clamped(duration_s)
    }

    /// Moved so that `at_s` is in the middle.
    #[must_use]
    pub fn centred(self, at_s: f64, duration_s: f64) -> Self {
        Self {
            start_s: at_s - self.span_s / 2.0,
            ..self
        }
        .clamped(duration_s)
    }

    /// Moved on, a page at a time, to keep a playing playhead in sight.
    #[must_use]
    pub fn following(self, playhead_s: f64, duration_s: f64) -> Self {
        let (from, to) = self.window();
        if playhead_s >= from && playhead_s <= from + FOLLOW_AT * (to - from) {
            return self;
        }
        Self {
            start_s: playhead_s - MARGIN * self.span_s,
            ..self
        }
        .clamped(duration_s)
    }

    /// Within the track, never wider than it, with a margin either side
    /// that shrinks to nothing as the whole track comes into view.
    #[must_use]
    pub fn clamped(self, duration_s: f64) -> Self {
        let duration_s = duration_s.max(0.0);
        let span_s = self.span_s.min(widest_span_s(duration_s));
        let margin = (MARGIN * span_s).min(duration_s - span_s).max(0.0);
        let last = (duration_s - span_s + margin).max(-margin);
        Self {
            start_s: self.start_s.clamp(-margin, last),
            span_s,
        }
    }
}

/// How wide (px) a beat of `map` is in the middle of `window` drawn
/// `width` px wide.
pub fn beat_px(map: &TempoMap, (from_s, to_s): (f64, f64), width: f32) -> f32 {
    let span_s = to_s - from_s;
    if span_s <= 0.0 {
        return f32::INFINITY;
    }
    let period_s = map.period_at(f64::midpoint(from_s, to_s));
    (f64::from(width) * period_s / span_s) as f32
}

/// How strongly lines `spacing_px` apart show: 1 from [`GRID_FULL_PX`],
/// 0 at [`GRID_GONE_PX`] and closer, evenly between.
pub fn crowd_alpha(spacing_px: f32) -> f32 {
    let share = (spacing_px - GRID_GONE_PX) / (GRID_FULL_PX - GRID_GONE_PX);
    if share.is_nan() {
        0.0
    } else {
        share.clamp(0.0, 1.0)
    }
}

/// Which line of the grid a beat draws: the first of a phrase, of a bar,
/// or any other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridLine {
    Beat,
    Bar,
    Phrase,
}

impl GridLine {
    /// The line of beat number `beat` (beat 0 starts bar 1 and a phrase).
    pub fn of(beat: f64) -> Self {
        if beat.rem_euclid(PHRASE_BEATS) == 0.0 {
            Self::Phrase
        } else if is_bar_one(beat) {
            Self::Bar
        } else {
            Self::Beat
        }
    }

    /// Beats from one line of this kind to the next.
    fn beats(self) -> f32 {
        match self {
            Self::Beat => 1.0,
            Self::Bar => 4.0,
            Self::Phrase => PHRASE_BEATS as f32,
        }
    }

    /// How strongly the line shows when a beat is `beat_px` wide: from the
    /// room between lines of its kind, so zooming out the beats fade first,
    /// then the bars, then the phrases.
    pub fn alpha(self, beat_px: f32) -> f32 {
        crowd_alpha(beat_px * self.beats())
    }
}

/// The bar a beat is in (bar 1 starts at beat 0).
pub fn bar_of(beat: f64) -> i64 {
    (beat / 4.0).floor() as i64 + 1
}

/// The bar a "bar N" helper at `t_s` offers: the bar of the nearest bar
/// start on the grid.
pub fn bar_near(map: &TempoMap, t_s: f64) -> i64 {
    bar_of((map.beat_at(t_s) / 4.0).round() * 4.0)
}

/// What the next helper placed says about its point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HelperChoice {
    #[default]
    Beat,
    Downbeat,
    /// The first beat of a bar given by number.
    Bar,
}

impl HelperChoice {
    pub const ALL: [Self; 3] = [Self::Beat, Self::Downbeat, Self::Bar];

    pub fn name(self) -> &'static str {
        match self {
            Self::Beat => "Beat",
            Self::Downbeat => "Downbeat",
            Self::Bar => "Bar N",
        }
    }

    /// The helper's kind, bar `bar` for a bar number.
    pub fn kind(self, bar: i64) -> HelperKind {
        match self {
            Self::Beat => HelperKind::Beat,
            Self::Downbeat => HelperKind::Downbeat,
            Self::Bar => HelperKind::Bar(bar),
        }
    }
}

/// A helper's tag on the waveform.
pub fn helper_label(kind: HelperKind) -> String {
    match kind {
        HelperKind::Beat => "beat".to_owned(),
        HelperKind::Downbeat => "down".to_owned(),
        HelperKind::Bar(n) => format!("bar {n}"),
    }
}

/// The stretches of one tempo within `window`: start, end and tempo.
pub fn tempo_steps(map: &TempoMap, (from_s, to_s): (f64, f64)) -> Vec<(f64, f64, f64)> {
    if to_s <= from_s {
        return Vec::new();
    }
    let mut edges = vec![from_s];
    edges.extend(
        map.anchors()
            .iter()
            .map(|a| a.time_s)
            .filter(|&t| t > from_s && t < to_s),
    );
    edges.push(to_s);
    edges
        .windows(2)
        .map(|w| (w[0], w[1], map.local_bpm(f64::midpoint(w[0], w[1]))))
        .collect()
}

/// The tempo range the curve shows: the steps' lowest and highest, with
/// room above and below.
pub fn bpm_scale(steps: &[(f64, f64, f64)]) -> (f64, f64) {
    let (lo, hi) = steps
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), s| {
            (lo.min(s.2), hi.max(s.2))
        });
    if !lo.is_finite() {
        return (119.0, 121.0);
    }
    let room = ((hi - lo) * 0.2).max(1.0);
    (lo - room, hi + room)
}

/// The height of `bpm` between `top` and `bottom` on the scale `(lo, hi)`.
pub fn y_of_bpm(top: f32, bottom: f32, (lo, hi): (f64, f64), bpm: f64) -> f32 {
    let share = ((bpm - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
    bottom - share * (bottom - top)
}

/// The tempo a drag of `dy` points makes of `bpm` on that scale (up:
/// faster).
pub fn bpm_dragged(top: f32, bottom: f32, (lo, hi): (f64, f64), bpm: f64, dy: f32) -> f64 {
    let per_point = (hi - lo) / f64::from((bottom - top).max(1.0));
    (bpm - f64::from(dy) * per_point).max(1.0)
}

/// What the pointer can take on the marks' strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Anchor(usize),
    Helper(usize),
    Cue(u32),
}

/// The mark nearest `x` within [`REACH_PX`], of those at `marks`.
pub fn nearest_mark(marks: impl IntoIterator<Item = (Mark, f32)>, x: f32) -> Option<Mark> {
    marks
        .into_iter()
        .map(|(mark, at)| (mark, (at - x).abs()))
        .filter(|(_, d)| *d <= REACH_PX)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(mark, _)| mark)
}

/// How far (s) the grid's beats stray, at most, from one tempo: the main
/// tempo from the first bar, beat for beat, up to `end_s`.
pub fn drift_s(map: &TempoMap, end_s: f64) -> f64 {
    if map.is_constant() || end_s <= 0.0 {
        return 0.0;
    }
    let period = 60.0 / map.main_bpm(end_s);
    let first_s = map.first_bar_s();
    let first_beat = map.beat_at(first_s).round();
    let last = map.beat_at(end_s).floor();
    let mut beat = map.beat_at(0.0).ceil();
    let mut worst = 0.0f64;
    while beat <= last {
        let constant = first_s + (beat - first_beat) * period;
        worst = worst.max((map.time_of(beat) - constant).abs());
        beat += 1.0;
    }
    worst
}

/// Where a helper goes for a click at `t_s`: on the onset in reach
/// (`fades_analysis::refit::snap`) when snapping, else where clicked.
pub fn placed(novelty: Option<&[f32]>, t_s: f64, snap: bool) -> f64 {
    novelty
        .filter(|_| snap)
        .and_then(|n| fades_analysis::refit::snap(n, t_s))
        .unwrap_or(t_s)
}

/// The switch between a track's analysed grid and the grid it had before
/// (`versions`), for the grid it has now: the button's text and the grid
/// it gives. None when the grid is neither (edited since) or there is no
/// pair.
pub fn grid_switch(
    versions: Option<&GridVersions>,
    current: Option<&TempoMap>,
) -> Option<(&'static str, TempoMap)> {
    let versions = versions?;
    match versions.in_use(current?) {
        InUse::Analysed => Some(("Use previous grid", versions.previous.clone())),
        InUse::Previous => Some(("Use analysed grid", versions.analysed.clone())),
        InUse::Other => None,
    }
}

#[cfg(test)]
mod tests {
    use fades_formats::tempo::Anchor;

    use super::*;

    /// 120 BPM for 16 beats, then 128 for 16, which goes on.
    fn steps() -> TempoMap {
        let pin = |time_s, beat| Anchor { time_s, beat };
        TempoMap::new(vec![pin(0.0, 0), pin(8.0, 16), pin(15.5, 32)], 120.0).unwrap()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let view = View {
            start_s: 10.0,
            span_s: 20.0,
        };
        let zoomed = view.zoomed(0.5, 15.0, 300.0);
        assert!(near(zoomed.span_s, 10.0));
        assert!(near(zoomed.start_s, 12.5), "15 s stays a quarter in");
        assert!(near(view.zoomed(1e-6, 15.0, 300.0).span_s, MIN_SPAN_S));
        assert!(near(view.zoomed(1e6, 15.0, 3000.0).span_s, 3000.0));
        assert!(
            near(view.zoomed(1e6, 15.0, 0.0).span_s, MAX_SPAN_S),
            "length unknown"
        );
        assert_eq!(view.zoomed(f64::NAN, 15.0, 300.0), view);
    }

    #[test]
    fn zoomed_all_the_way_out_the_whole_track_fills_the_width() {
        let view = View {
            start_s: 100.0,
            span_s: 20.0,
        };
        let out = view.zoomed(1e6, 150.0, 300.0);
        assert_eq!(out.window(), (0.0, 300.0), "no room before or after");
        let nearly = view.zoomed(14.0, 150.0, 300.0);
        assert!(near(nearly.span_s, 280.0));
        let (from, to) = nearly.window();
        assert!(
            from >= -20.0 && to <= 320.0,
            "the margin shrinks: {from} {to}"
        );
        assert!(near(widest_span_s(0.2), MIN_SPAN_S));
        assert!(near(widest_span_s(f64::NAN), MAX_SPAN_S));
    }

    #[test]
    fn grid_lines_fade_as_they_crowd() {
        assert!(near(crowd_alpha(GRID_FULL_PX).into(), 1.0));
        assert!(near(crowd_alpha(100.0).into(), 1.0));
        assert!(near(crowd_alpha(GRID_GONE_PX).into(), 0.0));
        assert!(near(crowd_alpha(1.0).into(), 0.0));
        assert!(near(crowd_alpha(16.0).into(), 0.5));
        assert!(near(crowd_alpha(f32::NAN).into(), 0.0));
        assert!(near(crowd_alpha(f32::INFINITY).into(), 1.0));
    }

    #[test]
    fn zooming_out_the_beats_fade_first_then_the_bars_then_the_phrases() {
        assert_eq!(GridLine::of(0.0), GridLine::Phrase);
        assert_eq!(GridLine::of(64.0), GridLine::Phrase);
        assert_eq!(GridLine::of(4.0), GridLine::Bar);
        assert_eq!(GridLine::of(-4.0), GridLine::Bar);
        assert_eq!(GridLine::of(5.0), GridLine::Beat);
        let all = |px: f32| GridLine::of(1.0).alpha(px) + GridLine::of(4.0).alpha(px);
        // Zoomed in: every line shows.
        assert!(near(GridLine::Beat.alpha(GRID_FULL_PX).into(), 1.0));
        // A beat 3 px wide: the beats are gone, the bars (12 px) fading in.
        assert!(near(GridLine::Beat.alpha(3.0).into(), 0.0));
        assert!(near(GridLine::Bar.alpha(3.0).into(), 0.25));
        assert!(near(GridLine::Phrase.alpha(3.0).into(), 1.0));
        // Six minutes in 1000 px at 120 BPM: only the phrases are left.
        assert!(near(all(1000.0 * 0.5 / 360.0).into(), 0.0));
        assert!(near(
            GridLine::Phrase.alpha(1000.0 * 0.5 / 360.0).into(),
            1.0
        ));
    }

    #[test]
    fn a_beat_is_as_wide_as_its_share_of_the_window() {
        let map = TempoMap::constant(120.0, 0.0).unwrap();
        assert!(near(beat_px(&map, (0.0, 10.0), 1000.0).into(), 50.0));
        assert!(beat_px(&map, (5.0, 5.0), 1000.0).is_infinite());
    }

    #[test]
    fn the_view_stays_on_the_track() {
        let view = View {
            start_s: -50.0,
            span_s: 20.0,
        };
        assert!(near(view.clamped(300.0).start_s, -2.0));
        assert!(near(view.centred(299.0, 300.0).start_s, 282.0));
        assert!(near(view.centred(100.0, 300.0).start_s, 90.0));
        let short = view.clamped(5.0);
        assert_eq!(short.window(), (0.0, 5.0), "a short track, whole");
        let unknown = view.clamped(0.0);
        assert!(near(unknown.span_s, 20.0) && near(unknown.start_s, 0.0));
    }

    #[test]
    fn a_playing_view_turns_the_page_near_its_end() {
        let view = View {
            start_s: 0.0,
            span_s: 10.0,
        };
        assert_eq!(view.following(5.0, 300.0), view);
        assert!(near(view.following(9.5, 300.0).start_s, 8.5));
        assert!(near(view.following(40.0, 300.0).start_s, 39.0));
    }

    #[test]
    fn bars_count_from_one_at_beat_zero() {
        assert_eq!(bar_of(0.0), 1);
        assert_eq!(bar_of(3.9), 1);
        assert_eq!(bar_of(4.0), 2);
        assert_eq!(bar_of(-1.0), 0);
        assert_eq!(bar_near(&steps(), 8.1), 5, "beat 16 starts bar 5");
        assert_eq!(bar_near(&steps(), 0.9), 1);
    }

    #[test]
    fn helper_choices_give_their_kinds_and_tags() {
        assert_eq!(HelperChoice::Beat.kind(9), HelperKind::Beat);
        assert_eq!(HelperChoice::Downbeat.kind(9), HelperKind::Downbeat);
        assert_eq!(HelperChoice::Bar.kind(9), HelperKind::Bar(9));
        assert_eq!(helper_label(HelperKind::Bar(9)), "bar 9");
        assert_eq!(helper_label(HelperKind::Downbeat), "down");
    }

    #[test]
    fn the_tempo_curve_has_a_step_per_stretch_in_the_window() {
        let shown = tempo_steps(&steps(), (4.0, 12.0));
        assert_eq!(shown.len(), 2);
        assert!(near(shown[0].0, 4.0) && near(shown[0].1, 8.0) && near(shown[0].2, 120.0));
        assert!(near(shown[1].2, 128.0));
        assert_eq!(tempo_steps(&steps(), (5.0, 5.0)), Vec::new());
        let (lo, hi) = bpm_scale(&shown);
        assert!(lo < 120.0 && hi > 128.0);
        assert!(near(
            y_of_bpm(0.0, 100.0, (100.0, 200.0), 150.0).into(),
            50.0
        ));
        assert!(near(
            bpm_dragged(0.0, 100.0, (100.0, 200.0), 150.0, -10.0),
            160.0
        ));
    }

    #[test]
    fn the_nearest_mark_in_reach_is_taken() {
        let marks = [
            (Mark::Anchor(0), 100.0),
            (Mark::Helper(2), 104.0),
            (Mark::Cue(7), 130.0),
        ];
        assert_eq!(nearest_mark(marks, 103.0), Some(Mark::Helper(2)));
        assert_eq!(nearest_mark(marks, 99.0), Some(Mark::Anchor(0)));
        assert_eq!(nearest_mark(marks, 120.0), None);
    }

    #[test]
    fn drift_is_how_far_the_beats_stray_from_one_tempo() {
        let constant = TempoMap::constant(120.0, 0.3).unwrap();
        assert!(near(drift_s(&constant, 60.0), 0.0));
        // Main tempo 128 from 0 s: beat 16 is at 8 s, not at 7.5 s.
        let drift = drift_s(&steps(), 60.0);
        assert!(near(drift, 0.5), "{drift}");
    }

    #[test]
    fn a_helper_lands_where_clicked_without_snapping() {
        assert!(near(placed(None, 3.25, true), 3.25));
        assert!(near(placed(Some(&[0.0; 10]), 3.25, false), 3.25));
    }

    #[test]
    fn the_grid_switch_goes_to_the_other_grid_of_the_pair() {
        let previous = TempoMap::constant(106.667, 0.54).unwrap();
        let analysed = TempoMap::constant(80.0, 0.1).unwrap();
        let versions = GridVersions {
            previous: previous.clone(),
            analysed: analysed.clone(),
        };
        let switch = |current: &TempoMap| grid_switch(Some(&versions), Some(current));
        assert_eq!(
            switch(&analysed),
            Some(("Use previous grid", previous.clone()))
        );
        assert_eq!(switch(&previous), Some(("Use analysed grid", analysed)));
        let edited = TempoMap::constant(81.0, 0.1).unwrap();
        assert_eq!(switch(&edited), None, "edited since");
        assert_eq!(grid_switch(None, Some(&previous)), None);
    }
}
