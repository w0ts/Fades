use super::*;
use crate::cue_types::CUE_LOOP;

fn cue(time_ms: i64, hot_cue: u32) -> Cue {
    Cue {
        time_ms,
        hot_cue,
        ..Cue::default()
    }
}

fn track() -> DeviceTrack {
    DeviceTrack {
        device_path: "/Contents/A/B/Tune.MP3".into(),
        artist: "A".into(),
        bpm: 120.0,
        first_beat_ms: 510.0,
        duration_s: 60,
        bitrate_kbps: 320,
        rating: 4,
        key: "8A".into(),
        cues: vec![
            Cue {
                comment: "Drop".into(),
                rgb: Some((0xFF, 0x80, 0)),
                ..cue(10_010, 2)
            },
            cue(20_010, 0),
            Cue {
                loop_end_ms: Some(22_010),
                kind: CUE_LOOP,
                ..cue(18_010, 0)
            },
            Cue {
                loop_end_ms: Some(32_010),
                kind: CUE_LOOP,
                ..cue(30_010, 3)
            },
        ],
        ..DeviceTrack::default()
    }
}

#[test]
fn keys_follow_the_wheel() {
    assert_eq!(key_code("8B"), Some(0));
    assert_eq!(key_code("8A"), Some(1));
    assert_eq!(key_code("9B"), Some(2));
    assert_eq!(key_code("1B"), Some(10));
    assert_eq!(key_code("7A"), Some(23));
    assert_eq!(key_code("12A"), Some(9));
    assert_eq!(key_code(""), None);
    assert_eq!(key_code("13A"), None);
    assert_eq!(key_code("8C"), None);
}

#[test]
fn the_row_says_the_facts_with_a_path_one_folder_up() {
    let e = engine_track(&track(), 44_100, 10.0, None);
    assert_eq!(e.path, "../Contents/A/B/Tune.MP3");
    assert_eq!(
        (e.filename.as_str(), e.title.as_str()),
        ("Tune.MP3", "Tune")
    );
    assert_eq!(e.file_type, "mp3");
    assert_eq!((e.rating, e.key, e.bitrate), (80, Some(1), Some(320)));
    let d = track_data::decode(&e.track_data).expect("track data");
    assert_eq!((d.sample_rate, d.samples, d.key), (44_100.0, 2_646_000, 1));
}

#[test]
fn cues_and_grid_lose_the_nudge_and_count_in_samples() {
    let e = engine_track(&track(), 48_000, 10.0, None);
    let cues = quick_cues::decode(&e.quick_cues).expect("cues");
    assert_eq!(cues.cues.len(), 8);
    assert_eq!(cues.cues[1].sample, 480_000.0);
    assert_eq!(cues.cues[1].label, "Drop");
    assert_eq!(cues.cues[1].argb, [0xFF, 0xFF, 0x80, 0]);
    // The memory cue has no slot; the main cue is the first beat.
    assert_eq!(cues.cues.iter().filter(|c| c.is_set()).count(), 1);
    assert_eq!((cues.default_main, cues.main_adjusted), (24_000.0, false));
    let grid = beat_data::decode(&e.beat_data).expect("grid");
    assert!(grid.is_set);
    assert_eq!(grid.default_grid, grid.adjusted_grid);
    assert_eq!(grid.default_grid[0].sample, 24_000.0 - 4.0 * 24_000.0);
    let loops = loops::decode(&e.loops).expect("loops");
    assert_eq!(loops.len(), 8);
    // The hot loop keeps its slot (C); the other takes the first free one.
    assert_eq!((loops[2].start, loops[2].end), (1_440_000.0, 1_536_000.0));
    assert_eq!((loops[0].start, loops[0].end), (864_000.0, 1_056_000.0));
    assert_eq!(loops.iter().filter(|l| l.is_set()).count(), 2);
}

#[test]
fn a_load_cue_is_the_main_cue() {
    let mut t = track();
    t.cues.push(Cue {
        kind: CUE_LOAD,
        ..cue(1_010, 0)
    });
    let cues = quick_cues::decode(&engine_track(&t, 44_100, 10.0, None).quick_cues).expect("cues");
    assert_eq!((cues.default_main, cues.main_adjusted), (44_100.0, true));
}

#[test]
fn the_overview_comes_from_the_waveform_handed_in_or_the_outline() {
    let mut t = track();
    assert_eq!(engine_track(&t, 44_100, 0.0, None).overview, None);
    t.waveform = vec![31; 400];
    assert!(engine_track(&t, 44_100, 0.0, None).overview.is_some());
    let w = Waveform {
        preview: vec![1; 400],
        detail: vec![31; 9000],
        colour: vec![(7, 7, 7); 9000],
    };
    let e = engine_track(&t, 44_100, 0.0, Some(&w));
    let o = overview::decode(&e.overview.expect("overview")).expect("decode");
    assert_eq!(o.loudest, [255; 3]);
    assert!((o.samples_per_point - 2_646_000.0 / 1024.0).abs() < 1e-6);
}
