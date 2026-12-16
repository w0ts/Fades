use super::*;
use crate::anlz::{Cue as WrittenCue, beats_from_grid, make_dat, make_ext};
use crate::key_read::NoAnalysis;

fn written(time_ms: i64, hot_cue: u32) -> WrittenCue {
    WrittenCue {
        time_ms,
        hot_cue,
        ..WrittenCue::default()
    }
}

#[test]
fn files_read_back_in_the_library_timeline_with_their_own_colours_only() {
    let cues = vec![
        written(995, 1),
        WrittenCue {
            comment: "Vocal".into(),
            rgb: Some((255, 128, 0)),
            ..written(4995, 2)
        },
        WrittenCue {
            loop_end_ms: Some(11_995),
            ..written(9995, 3)
        },
        written(14_995, 0),
    ];
    let beats = beats_from_grid(128.0, 1000.0 - 5.0, 10_000.0);
    let dat = make_dat("/Contents/a.mp3", &beats, &cues, &[]).expect("dat");
    let ext = make_ext("/Contents/a.mp3", &cues, None).expect("ext");
    let marks = FileMarks::parse(&dat, &ext);
    assert!(!marks.is_empty());
    let a = marks.analysis(-5.0);
    assert_eq!(a.bpm, Some(128.0));
    let first = a.first_beat_ms.expect("grid");
    assert!((first - 1000.0).abs() < 1.0, "beat 1 of a bar, not {first}");
    let got: Vec<_> = a
        .cues
        .iter()
        .map(|c| (c.start_ms, c.hotcue, c.len_ms, c.name.as_str(), c.rgb))
        .collect();
    assert_eq!(
        got,
        vec![
            (1000.0, Some(0), 0.0, "", None),
            (5000.0, Some(1), 0.0, "Vocal", Some((255, 128, 0))),
            (10_000.0, Some(2), 2000.0, "", None),
            (15_000.0, None, 0.0, "", None),
        ],
        "a slot's stock colour is no colour of its own"
    );
    let guest = marks.guest_marks(-5.0);
    assert_eq!(guest.cues[1].color.as_deref(), Some("#FF8000"));
    assert_eq!(guest.cues[2].kind, CuePoint::LOOP);
    assert!((guest.cues[2].len_s - 2.0).abs() < 1e-9);
    let grid = guest.grid.expect("grid");
    assert!((grid.anchor_s - 1.0).abs() < 0.001);
    assert!(FileMarks::parse(&[], &[]).is_empty());
}

#[test]
fn cues_named_drop_or_break_read_back_as_those_types_unless_loops() {
    use crate::cue_types::{CUE_BREAK, CUE_DROP};
    let named = |comment: &str, cue: WrittenCue| WrittenCue {
        comment: comment.into(),
        ..cue
    };
    let cues = vec![
        named("Drop", written(995, 1)),
        named("Break", written(4995, 0)),
        named(
            "Drop",
            WrittenCue {
                loop_end_ms: Some(11_995),
                ..written(9995, 3)
            },
        ),
    ];
    let dat = make_dat("/Contents/a.mp3", &[], &cues, &[]).expect("dat");
    let ext = make_ext("/Contents/a.mp3", &cues, None).expect("ext");
    let guest = FileMarks::parse(&dat, &ext).guest_marks(-5.0);
    let got: Vec<_> = guest
        .cues
        .iter()
        .map(|c| (c.kind, c.hotcue, c.name.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            (CUE_DROP, Some(0), ""),
            (CUE_BREAK, None, ""),
            (CuePoint::LOOP, Some(2), "Drop"),
        ]
    );
}

#[test]
fn the_analysis_file_is_where_the_row_says_else_where_a_player_looks() {
    let key = tempfile::tempdir().expect("key");
    let root = key.path();
    let hashed = root.join(anlz_dir("/Contents/a.mp3")).join(BASIC_FILE);
    assert_eq!(basic_path(root, "/Contents/a.mp3", ""), hashed);
    assert_eq!(
        basic_path(root, "/Contents/a.mp3", "/PIONEER/USBANLZ/x/ANLZ0000.DAT"),
        hashed,
        "listed but not there"
    );
    let listed = root.join("PIONEER/USBANLZ/x/ANLZ0000.DAT");
    std::fs::create_dir_all(listed.parent().expect("dir")).expect("dir");
    std::fs::write(&listed, b"").expect("file");
    assert_eq!(
        basic_path(root, "/Contents/a.mp3", "/PIONEER/USBANLZ/x/ANLZ0000.DAT"),
        listed
    );
}

#[test]
fn the_first_source_that_knows_a_track_answers() {
    let key = tempfile::tempdir().expect("key");
    let files = KeyFiles::new(key.path(), &Manifest::new());
    let t = KeyTrack {
        device_path: "/Contents/none.mp3".into(),
        ..KeyTrack::default()
    };
    assert_eq!(files.analysis(&t), None, "no files, nothing known");
    assert_eq!(FirstOf(&NoAnalysis, &files).analysis(&t), None);
    assert!(files.offset("/Contents/none.mp3").abs() < f64::EPSILON);
}
