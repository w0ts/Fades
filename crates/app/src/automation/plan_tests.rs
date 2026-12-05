use super::plan::{MixPlan, Outgoing, Setup, Style, Timing, length, mix_in_bar, plan, style};
use super::shape::{Found, Shape};

fn shape(at: &[(f64, bool)], levels: &[f32], end: f64) -> Shape {
    let found: Vec<Found> = at
        .iter()
        .map(|&(bar, drop)| Found {
            bar,
            drop,
            strength: 1.0,
        })
        .collect();
    Shape::new(&found, levels, end)
}

fn flat(bars: usize) -> Vec<f32> {
    vec![0.8; bars]
}

/// Ends on a break at bar 112: a bass-less outro of 16 bars.
fn ends_on_break() -> Shape {
    shape(
        &[(16.0, true), (64.0, false), (80.0, true), (112.0, false)],
        &flat(128),
        128.0,
    )
}

/// Its last drop at bar 96 runs to the music's end at 120 (a faded tail
/// to 128).
fn ends_with_bass() -> Shape {
    let mut levels = flat(128);
    levels[120..].fill(0.1);
    shape(&[(16.0, true), (64.0, false), (96.0, true)], &levels, 128.0)
}

fn drop_at(bar: f64) -> Shape {
    shape(&[(bar, true)], &flat(128), 128.0)
}

fn auto() -> Setup {
    Setup {
        auto_length: true,
        fixed_bars: 4,
        style: None,
        filter_ok: true,
    }
}

fn mix(out: &Shape, now: f64, incoming: &Shape, setup: Setup) -> MixPlan {
    let out = Outgoing {
        shape: out,
        now,
        cue: None,
    };
    plan(&out, incoming, setup, Timing::Planned)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn the_length_is_the_shorter_side_rounded_down_and_at_least_four_bars() {
    assert_eq!(length(40.0, 100.0), 32);
    assert_eq!(length(31.0, 100.0), 16);
    assert_eq!(length(12.0, 9.0), 8);
    assert_eq!(length(3.0, 10.0), 4);
    assert_eq!(length(16.0, 16.0), 16);
}

#[test]
fn the_style_follows_the_length_the_intro_and_the_outro() {
    assert_eq!(style(4, 16.0, true), Style::DropSwap);
    assert_eq!(style(8, 3.0, false), Style::DropSwap);
    assert_eq!(style(16, 16.0, true), Style::FilterOut);
    assert_eq!(style(16, 16.0, false), Style::LongBlend);
    assert_eq!(style(8, 8.0, false), Style::LongBlend);
}

#[test]
fn a_bassless_outro_takes_the_first_drop_on_its_last_break() {
    let p = mix(&ends_on_break(), 50.0, &drop_at(16.0), auto());
    assert_eq!((p.style, p.bars), (Style::FilterOut, 16));
    assert!(near(p.swap, 112.0), "{p:?}");
    assert!(near(p.start, 96.0) && near(p.rise_from, 96.0));
    assert_eq!(p.cue_bar, Some(0.0), "16 bars before its drop");
    assert!(near(p.tail, 8.0), "the rest of the outro, at most 8 bars");
    assert!(p.filter);
    assert_eq!(p.why, "lands on its last break");
}

#[test]
fn an_outro_with_bass_takes_the_drop_where_its_music_ends() {
    let p = mix(&ends_with_bass(), 50.0, &drop_at(32.0), auto());
    // 24 bars of room after the last drop: 16.
    assert_eq!((p.style, p.bars), (Style::LongBlend, 16));
    assert!(near(p.swap, 120.0), "{p:?}");
    assert!(near(p.start, 104.0));
    assert_eq!(
        p.cue_bar,
        Some(16.0),
        "an intro longer than the room cues later"
    );
    assert!(near(p.tail, 4.0));
    assert!(!p.filter);
}

#[test]
fn a_short_intro_gives_the_drop_swap() {
    let p = mix(&ends_on_break(), 50.0, &drop_at(2.0), auto());
    assert_eq!((p.style, p.bars), (Style::DropSwap, 4));
    assert_eq!(p.cue_bar, Some(0.0));
    assert!(near(p.start, 110.0), "the 2 bars of intro there are");
    assert!(near(p.rise_from, 111.0) && near(p.swap, 112.0));
    assert!(near(p.tail, 1.0));
}

#[test]
fn a_weak_first_drop_is_skipped() {
    let found = [
        Found {
            bar: 4.0,
            drop: true,
            strength: 0.2,
        },
        Found {
            bar: 16.0,
            drop: true,
            strength: 0.9,
        },
    ];
    let incoming = Shape::new(&found, &flat(128), 128.0);
    let p = mix(&ends_on_break(), 50.0, &incoming, auto());
    assert_eq!(p.bars, 16);
    assert_eq!(p.cue_bar, Some(0.0));
}

#[test]
fn without_sections_the_fade_ends_with_the_music() {
    let plain = shape(&[], &flat(128), 128.0);
    let p = mix(&plain, 50.0, &drop_at(16.0), auto());
    assert_eq!((p.style, p.bars), (Style::Fade, 4), "today's length");
    assert!(near(p.swap, 124.0) && near(p.start, 120.0), "{p:?}");
    assert!(near(p.tail, 4.0));
    assert_eq!(p.why, "ends with its music");
    let mut levels = flat(128);
    levels[120..].fill(0.0);
    let faded = shape(&[], &levels, 128.0);
    let p = mix(&faded, 50.0, &plain, auto());
    assert_eq!(p.cue_bar, None, "the incoming track starts where it is");
    assert!(near(p.swap + p.tail, 120.0), "a faded tail ends it earlier");
    assert!(near(p.start, 112.0));
}

#[test]
fn the_transition_never_runs_past_the_end() {
    let late = shape(&[(16.0, true), (120.0, true)], &flat(128), 128.0);
    let p = mix(&late, 50.0, &drop_at(16.0), auto());
    assert_eq!(p.style, Style::LongBlend);
    assert!(p.swap + p.tail <= 128.0, "{p:?}");
    assert!(near(p.swap, 124.0));
}

#[test]
fn the_mix_out_cue_still_wins() {
    let out = ends_on_break();
    let with_cue = Outgoing {
        shape: &out,
        now: 50.0,
        cue: Some(100.3),
    };
    let p = plan(&with_cue, &drop_at(16.0), auto(), Timing::Planned);
    assert!(near(p.start, 100.0), "{p:?}");
    assert!(near(p.swap, 116.0));
    assert_eq!(p.why, "from its mix-out cue");
}

#[test]
fn a_track_from_next_starts_on_the_next_phrase() {
    let out = ends_on_break();
    let now = Outgoing {
        shape: &out,
        now: 50.2,
        cue: None,
    };
    let p = plan(&now, &drop_at(16.0), auto(), Timing::Next);
    assert!(near(p.start, 56.0) && near(p.swap, 72.0), "{p:?}");
    assert_eq!(p.why, "on its next phrase");
}

#[test]
fn a_planned_start_already_passed_moves_to_the_next_phrase_or_bar() {
    let out = ends_on_break();
    let p = mix(&out, 100.0, &drop_at(16.0), auto());
    assert!(near(p.start, 104.0), "{p:?}");
    let p = mix(&out, 110.0, &drop_at(16.0), auto());
    assert!(near(p.start, 111.0), "no room for the phrase: {p:?}");
    assert_eq!(p.why, "on its next bar");
}

#[test]
fn a_forced_style_and_a_fixed_length_are_followed() {
    let forced = Setup {
        style: Some(Style::DropSwap),
        ..auto()
    };
    let p = mix(&ends_on_break(), 50.0, &drop_at(16.0), forced);
    assert_eq!(p.style, Style::DropSwap);
    assert!(near(p.rise_from, 111.0) && near(p.tail, 1.0));
    let fixed = Setup {
        auto_length: false,
        fixed_bars: 8,
        ..auto()
    };
    let p = mix(&ends_on_break(), 50.0, &drop_at(16.0), fixed);
    assert_eq!(p.bars, 8);
    assert_eq!(p.cue_bar, Some(8.0));
    let no_filter = Setup {
        filter_ok: false,
        ..auto()
    };
    let p = mix(&ends_on_break(), 50.0, &drop_at(16.0), no_filter);
    assert_eq!(p.style, Style::FilterOut);
    assert!(!p.filter, "another effect on the knob: no sweep");
}

#[test]
fn auto_dj_loads_before_the_longest_transition_could_start() {
    let setup = auto();
    assert_eq!(
        mix_in_bar(&ends_on_break(), None, setup),
        (80.0, "before its landing point")
    );
    assert_eq!(
        mix_in_bar(&ends_on_break(), Some(90.0), setup),
        (90.0, "at its mix-out cue")
    );
    let plain = shape(&[], &flat(128), 128.0);
    assert_eq!(mix_in_bar(&plain, None, setup).0, 120.0);
}
