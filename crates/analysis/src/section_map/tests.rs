use super::*;
use fades_decode::Track as Audio;

/// Levels of a bar: kick, bass, drums, other, voice, whole.
fn bar(kick: f32, bass: f32, drums: f32, other: f32, vocal: Option<f32>, loud: f32) -> BarLevels {
    BarLevels {
        kick,
        bass,
        drums,
        other,
        vocal,
        loud,
    }
}

/// `bars` bars of the same levels.
fn hold(bars: usize, level: BarLevels) -> Vec<BarLevels> {
    vec![level; bars]
}

/// `bars` bars rising from half of `top` to `top` in the drums, the other
/// instruments and the whole, without kick or bass: a roll that starts and
/// grows.
fn rising(bars: usize, top: f32) -> Vec<BarLevels> {
    (0..bars)
        .map(|i| {
            let x = top * (0.5 + 0.5 * (i + 1) as f32 / bars as f32);
            bar(0.0, 0.0, x, x, None, x)
        })
        .collect()
}

fn kinds(parts: &[Part]) -> Vec<(PartKind, usize)> {
    parts.iter().map(|p| (p.kind, p.bars)).collect()
}

const FULL: BarLevels = BarLevels {
    kick: 1.0,
    bass: 1.0,
    drums: 1.0,
    other: 0.8,
    vocal: None,
    loud: 1.0,
};
const KICK_ONLY: BarLevels = BarLevels {
    kick: 1.0,
    bass: 0.05,
    drums: 0.6,
    other: 0.2,
    vocal: None,
    loud: 0.5,
};
const PADS: BarLevels = BarLevels {
    kick: 0.0,
    bass: 0.05,
    drums: 0.05,
    other: 0.7,
    vocal: None,
    loud: 0.35,
};

fn club() -> Vec<BarLevels> {
    [
        hold(16, KICK_ONLY),
        hold(32, FULL),
        hold(16, PADS),
        rising(8, 0.9),
        hold(32, FULL),
        hold(16, KICK_ONLY),
    ]
    .concat()
}

#[test]
fn a_club_track_reads_intro_groove_down_build_drop_outro() {
    let parts = parts(&club());
    assert_eq!(
        kinds(&parts),
        [
            (PartKind::Intro, 16),
            (PartKind::Groove, 32),
            (PartKind::Down, 16),
            (PartKind::Build, 8),
            (PartKind::Drop, 32),
            (PartKind::Outro, 16),
        ]
    );
    let starts: Vec<usize> = parts.iter().map(|p| p.start).collect();
    assert_eq!(starts, [0, 16, 48, 64, 72, 104]);
}

#[test]
fn parts_cover_every_bar_in_order() {
    let levels = club();
    let parts = parts(&levels);
    assert_eq!(parts.iter().map(|p| p.bars).sum::<usize>(), levels.len());
    assert!(
        parts
            .windows(2)
            .all(|w| w[0].start + w[0].bars == w[1].start)
    );
    assert!(parts.windows(2).all(|w| w[0].kind != w[1].kind), "merged");
}

#[test]
fn a_pickup_bar_shifts_the_phrases_and_stays_in_the_intro() {
    let levels = [hold(1, PADS), club()].concat();
    let parts = parts(&levels);
    let starts: Vec<usize> = parts.iter().map(|p| p.start).collect();
    assert_eq!(starts, [0, 17, 49, 65, 73, 105]);
    assert_eq!(parts[0].bars, 17);
}

#[test]
fn a_strong_change_between_two_full_parts_stays_a_section_start() {
    let with = |drums: f32, other: f32| BarLevels {
        drums,
        other,
        ..FULL
    };
    let grooves = |before, after| {
        let levels = [hold(32, before), hold(32, after)].concat();
        kinds(&parts(&levels))
    };
    let (bare, all) = (with(0.1, 0.1), with(1.0, 1.0));
    let two = [(PartKind::Groove, 32), (PartKind::Groove, 32)];
    assert_eq!(grooves(bare, all), two, "hats and chords come in");
    assert_eq!(grooves(all, bare), two, "and go out");
    let one = [(PartKind::Groove, 64)];
    assert_eq!(grooves(with(0.1, 1.0), all), one, "the hats alone do not");
}

#[test]
fn four_bars_out_between_full_parts_are_a_break() {
    let levels = [hold(32, FULL), hold(4, PADS), hold(32, FULL)].concat();
    assert_eq!(
        kinds(&parts(&levels)),
        [
            (PartKind::Groove, 32),
            (PartKind::Break, 4),
            (PartKind::Drop, 32)
        ]
    );
}

#[test]
fn the_voice_tells_verses_choruses_and_a_bridge_apart() {
    let sung = |vocal: f32, loud: f32| BarLevels {
        vocal: Some(vocal),
        loud,
        ..FULL
    };
    let verse = BarLevels {
        other: 0.5,
        ..sung(0.8, 0.6)
    };
    let chorus = sung(1.0, 1.0);
    let bare = BarLevels {
        other: 0.3,
        ..sung(0.0, 0.7)
    };
    let levels = [
        hold(16, verse),
        hold(8, chorus),
        hold(16, verse),
        hold(8, chorus),
        hold(8, bare),
        hold(16, verse),
        hold(8, chorus),
    ]
    .concat();
    assert_eq!(
        kinds(&parts(&levels)),
        [
            (PartKind::Vocal, 16),
            (PartKind::Chorus, 8),
            (PartKind::Vocal, 16),
            (PartKind::Chorus, 8),
            (PartKind::Bridge, 8),
            (PartKind::Vocal, 16),
            (PartKind::Chorus, 8),
        ]
    );
}

#[test]
fn without_stems_the_voice_is_not_guessed() {
    let levels = [hold(16, FULL), hold(16, FULL)].concat();
    assert_eq!(kinds(&parts(&levels)), [(PartKind::Groove, 32)]);
}

#[test]
fn a_track_without_beat_is_one_groove_and_a_short_one_has_no_map() {
    assert_eq!(kinds(&parts(&hold(40, PADS))), [(PartKind::Groove, 40)]);
    assert_eq!(parts(&hold(7, FULL)), []);
    assert_eq!(parts(&[]), []);
}

#[test]
fn a_rising_intro_before_the_first_drop_is_a_build() {
    let levels = [hold(16, PADS), rising(8, 0.9), hold(32, FULL)].concat();
    assert_eq!(
        kinds(&parts(&levels)),
        [
            (PartKind::Intro, 16),
            (PartKind::Build, 8),
            (PartKind::Groove, 32)
        ]
    );
}

#[test]
fn kinds_keep_their_stored_words() {
    for kind in PartKind::ALL {
        assert_eq!(PartKind::from_key(kind.key()), Some(kind));
    }
    assert_eq!(PartKind::from_key(" Drop "), Some(PartKind::Drop));
    assert_eq!(PartKind::from_key("riser"), None);
}

#[test]
fn parts_land_on_the_bars_they_start_on() {
    let bars: Vec<f64> = (0..=10).map(|b| f64::from(b) * 2.0).collect();
    let placed = place(
        &[
            Part {
                start: 0,
                bars: 4,
                kind: PartKind::Intro,
            },
            Part {
                start: 4,
                bars: 6,
                kind: PartKind::Drop,
            },
        ],
        &bars,
    );
    assert_eq!(
        placed,
        [
            Placed {
                start_s: 0.0,
                kind: PartKind::Intro
            },
            Placed {
                start_s: 8.0,
                kind: PartKind::Drop
            }
        ]
    );
}

/// A mix whose kick (a low sine dying away on each beat) plays in bars
/// where `on`, at 120 BPM.
fn bass_mix(on: &[bool]) -> Audio {
    let rate = crate::signal::ANALYSIS_RATE;
    let bar_s = 2.0;
    let samples: Vec<f32> = (0..(on.len() as f64 * bar_s * f64::from(rate)) as usize)
        .flat_map(|i| {
            let t = i as f64 / f64::from(rate);
            let level = if on[(t / bar_s) as usize] { 1.0 } else { 0.02 };
            let hit = (-(t % 0.5) * 12.0).exp();
            let s = (level * hit * (std::f64::consts::TAU * 55.0 * t).sin() * 0.5) as f32;
            [s, s]
        })
        .collect();
    Audio::from_stereo(rate, samples)
}

#[test]
fn from_a_mix_the_bass_coming_and_going_marks_the_parts() {
    let on: Vec<bool> = (0..64).map(|b| !(24..40).contains(&b)).collect();
    let track = bass_mix(&on);
    let map = TempoMap::constant(120.0, 0.0).unwrap();
    let bars = bar_starts(&map, 128.0);
    let levels = from_mix(&track, &bars);
    assert_eq!(levels.len(), 64);
    assert!(levels.iter().all(|l| l.vocal.is_none()));
    let starts: Vec<f64> = place(&parts(&levels), &bars)
        .iter()
        .map(|p| p.start_s)
        .collect();
    assert_eq!(starts, [0.0, 48.0, 80.0]);
}

#[test]
fn stems_give_the_voice_and_need_all_four() {
    let quiet = bass_mix(&[false; 16]);
    let loud = bass_mix(&[true; 16]);
    let map = TempoMap::constant(120.0, 0.0).unwrap();
    let bars = bar_starts(&map, 32.0);
    let four = [quiet.clone(), loud.clone(), quiet.clone(), loud.clone()];
    let levels = from_stems(&four, &bars).expect("four stems");
    assert_eq!(levels.len(), 16);
    // The voice, one of two loud stems, is about half of the whole.
    assert!(
        levels.iter().all(|l| l
            .vocal
            .is_some_and(|v| v > 0.3 * l.loud && v < 0.7 * l.loud)),
        "{levels:?}"
    );
    assert!(from_stems(&four[..3], &bars).is_none());
}

/// A low note held at 120 BPM, each bar at its own level.
fn low_note(levels: &[f64]) -> Audio {
    let rate = crate::signal::ANALYSIS_RATE;
    let bar_s = 2.0;
    let samples: Vec<f32> = (0..(levels.len() as f64 * bar_s * f64::from(rate)) as usize)
        .flat_map(|i| {
            let t = i as f64 / f64::from(rate);
            let level = levels[(t / bar_s) as usize];
            let s = (level * (std::f64::consts::TAU * 55.0 * t).sin()) as f32;
            [s, s]
        })
        .collect();
    Audio::from_stereo(rate, samples)
}

#[test]
fn a_low_end_left_in_the_drums_stem_is_still_the_bass() {
    // Hard techno: the separator keeps the rumble with the kick, and the
    // bass stem holds only a little spill that comes and goes.
    let on: Vec<bool> = (0..64).map(|b| !(24..40).contains(&b)).collect();
    let spill: Vec<f64> = (0..64)
        .map(|b| if on[b] && b / 8 % 2 == 0 { 0.02 } else { 0.001 })
        .collect();
    let silent = low_note(&[0.0; 64]);
    let four = [bass_mix(&on), low_note(&spill), silent.clone(), silent];
    let map = TempoMap::constant(120.0, 0.0).unwrap();
    let bars = bar_starts(&map, 128.0);
    let levels = from_stems(&four, &bars).expect("four stems");
    assert_eq!(
        kinds(&parts(&levels)),
        [
            (PartKind::Groove, 24),
            (PartKind::Build, 16),
            (PartKind::Drop, 24)
        ]
    );
}

#[test]
fn a_bass_line_in_its_own_stem_marks_where_it_comes_in() {
    let kick = bass_mix(&[true; 48]);
    let line: Vec<f64> = (0..48).map(|b| if b < 16 { 0.0 } else { 0.4 }).collect();
    let silent = low_note(&[0.0; 48]);
    let four = [kick, low_note(&line), silent.clone(), silent];
    let map = TempoMap::constant(120.0, 0.0).unwrap();
    let bars = bar_starts(&map, 96.0);
    let levels = from_stems(&four, &bars).expect("four stems");
    assert_eq!(
        kinds(&parts(&levels)),
        [(PartKind::Intro, 16), (PartKind::Groove, 32)]
    );
}

/// Bar levels written by the app's opt-in real-data test
/// (`FADES_SECTIONS_DUMP`): one track a line, `id|label|bar seconds|source|`
/// then the bars.
fn read_dump(text: &str) -> Vec<(String, f64, Vec<BarLevels>)> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(5, '|');
            let (id, label, bar_s, source, bars) = (
                fields.next()?,
                fields.next()?,
                fields.next()?.parse().ok()?,
                fields.next()?,
                fields.next()?,
            );
            let levels = bars
                .split(';')
                .filter_map(|bar| {
                    let v: Vec<&str> = bar.split(',').collect();
                    let num = |i: usize| v.get(i).and_then(|x| x.parse::<f32>().ok());
                    Some(BarLevels {
                        kick: num(0)?,
                        bass: num(1)?,
                        drums: num(2)?,
                        other: num(3)?,
                        vocal: num(4),
                        loud: num(5)?,
                    })
                })
                .collect();
            Some((format!("#{id} {label} ({source})"), bar_s, levels))
        })
        .collect()
}

#[test]
#[ignore = "needs a levels dump of real tracks: FADES_SECTIONS_LEVELS"]
fn print_the_maps_of_a_levels_dump() {
    let Ok(path) = std::env::var("FADES_SECTIONS_LEVELS") else {
        return;
    };
    let text = std::fs::read_to_string(path).expect("the dump reads");
    for (label, bar_s, levels) in read_dump(&text) {
        let parts = parts(&levels);
        let map: Vec<String> = parts
            .iter()
            .map(|p| format!("{} {}", p.kind.key(), p.bars))
            .collect();
        println!(
            "{label} {:.0} bars of {bar_s:.2} s\n  {}",
            levels.len(),
            map.join(" / ")
        );
    }
}
