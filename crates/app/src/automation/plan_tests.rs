use super::plan::{MixPlan, Outgoing, Setup, Style, Timing, length, plan, style};
use super::shape::{Shape, Start};
use fades_analysis::section_map::PartKind::{self, Down, Drop, Intro, Outro};

fn shape(at: &[(f64, Option<PartKind>)], levels: &[f32], end: f64) -> Shape {
    let starts: Vec<Start> = at.iter().map(|&(bar, kind)| Start { bar, kind }).collect();
    Shape::new(&starts, levels, end)
}

fn flat(bars: usize) -> Vec<f32> {
    vec![0.8; bars]
}

/// Its outro starts at bar 112: 16 bars without the bass.
fn ends_on_break() -> Shape {
    shape(
        &[
            (0.0, Some(Intro)),
            (16.0, Some(Drop)),
            (64.0, Some(Down)),
            (80.0, Some(Drop)),
            (112.0, Some(Outro)),
        ],
        &flat(128),
        128.0,
    )
}

/// Its last drop at bar 96 runs to the music's end at 120 (a faded tail
/// to 128).
fn ends_with_bass() -> Shape {
    let mut levels = flat(128);
    levels[120..].fill(0.1);
    shape(
        &[
            (0.0, Some(Intro)),
            (16.0, Some(Drop)),
            (64.0, Some(Down)),
            (96.0, Some(Drop)),
        ],
        &levels,
        128.0,
    )
}

/// An intro, then the drop at `bar`.
fn drop_at(bar: f64) -> Shape {
    shape(&[(0.0, Some(Intro)), (bar, Some(Drop))], &flat(128), 128.0)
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
    assert_eq!(p.why, "lands on its outro");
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
fn a_section_of_unknown_bass_does_not_end_the_intro() {
    let incoming = shape(
        &[(0.0, Some(Intro)), (4.0, None), (16.0, Some(Drop))],
        &flat(128),
        128.0,
    );
    let p = mix(&ends_on_break(), 50.0, &incoming, auto());
    assert_eq!(p.bars, 16);
    assert_eq!(p.cue_bar, Some(0.0));
}

#[test]
fn the_outro_where_the_user_put_it_takes_the_drop() {
    let moved = shape(
        &[
            (0.0, Some(Intro)),
            (16.0, Some(Drop)),
            (64.0, Some(Down)),
            (80.0, Some(Drop)),
            (104.0, Some(Outro)),
        ],
        &flat(128),
        128.0,
    );
    let p = mix(&moved, 50.0, &drop_at(16.0), auto());
    assert_eq!((p.style, p.bars), (Style::FilterOut, 16));
    assert!(near(p.swap, 104.0) && near(p.start, 88.0), "{p:?}");
    assert!(near(p.tail, 8.0));
    // Its last section a break of the user's, after a drop: the same.
    let down = shape(
        &[(0.0, Some(Intro)), (16.0, Some(Drop)), (96.0, Some(Down))],
        &flat(128),
        128.0,
    );
    let p = mix(&down, 50.0, &drop_at(16.0), auto());
    assert!(near(p.swap, 96.0), "{p:?}");
    assert_eq!(p.why, "lands where its bass goes out");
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
    let late = shape(
        &[
            (0.0, Some(Intro)),
            (16.0, Some(Drop)),
            (112.0, Some(Down)),
            (120.0, Some(Drop)),
        ],
        &flat(128),
        128.0,
    );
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
