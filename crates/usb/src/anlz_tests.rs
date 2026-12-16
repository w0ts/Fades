use super::*;

fn cue(ms: i64, hot: u32) -> Cue {
    Cue {
        time_ms: ms,
        hot_cue: hot,
        ..Cue::default()
    }
}

fn wave() -> Waveform {
    Waveform {
        preview: (0..400).map(|i| i % 32).collect(),
        detail: (0..3000).map(|i| (i * 7) % 32).collect(),
        colour: (0..3000)
            .map(|i| (i % 8, (i / 8) % 8, (i / 64) % 8))
            .collect(),
    }
}

#[test]
fn files_round_trip_through_the_parser() {
    let cues = [cue(1000, 1), cue(2000, 4), cue(500, 2)];
    let beats = beats_from_grid(128.0, 250.0, 20_000.0);
    let dat = make_dat("/Contents/a.mp3", &beats, &cues, &wave().preview).expect("dat");
    let ext = make_ext("/Contents/a.mp3", &cues, Some(&wave())).expect("ext");
    let two = make_2ex("/Contents/a.mp3", Some(&wave())).expect("2ex");
    for (raw, tags) in [
        (
            &dat,
            vec!["PPTH", "PVBR", "PQTZ", "PWAV", "PWV2", "PCOB", "PCOB"],
        ),
        (
            &ext,
            vec![
                "PPTH", "PWV3", "PCOB", "PCOB", "PCO2", "PCO2", "PWV5", "PWV4",
            ],
        ),
        (&two, vec!["PPTH", "PWV7", "PWV6", "PWVC"]),
    ] {
        let parsed = parse(raw).expect("parses");
        let names: Vec<String> = parsed
            .tags
            .iter()
            .map(|t| String::from_utf8_lossy(&t.fourcc).into_owned())
            .collect();
        assert_eq!(names, tags);
        assert_eq!(&build(&parsed), raw);
    }
    // The .DAT keeps A–C only, highest first.
    let pcob = parse(&dat).expect("dat").tags[5].clone();
    assert_eq!(&pcob.payload()[..4], b"PCPT");
    assert_eq!(
        u32::from_be_bytes(pcob.payload()[12..16].try_into().expect("4")),
        2
    );
}

#[test]
fn the_waveform_reads_back_from_the_files() {
    let dir = tempfile::tempdir().expect("dir");
    let dat = dir.path().join("ANLZ0000.DAT");
    std::fs::write(
        &dat,
        make_dat("/C/a.mp3", &[], &[], &wave().preview).expect("dat"),
    )
    .expect("w");
    std::fs::write(
        dir.path().join("ANLZ0000.EXT"),
        make_ext("/C/a.mp3", &[], Some(&wave())).expect("ext"),
    )
    .expect("w");
    assert_eq!(waveform_from_files(&dat), Some(wave()));
    assert_eq!(waveform_from_files(&dir.path().join("none.DAT")), None);
}

#[test]
fn the_grid_counts_bars_from_the_anchor() {
    let beats = beats_from_grid(120.0, 1250.0, 3000.0);
    // 500 ms a beat: the anchor at 1250 is beat 1; 250 and 750 come before it.
    assert_eq!(
        beats,
        vec![
            (3, 120.0, 250),
            (4, 120.0, 750),
            (1, 120.0, 1250),
            (2, 120.0, 1750),
            (3, 120.0, 2250),
            (4, 120.0, 2750)
        ]
    );
    assert_eq!(beats_from_grid(0.0, 0.0, 1000.0), Vec::new());
}

#[test]
fn a_loop_and_a_colour_are_written() {
    let looped = Cue {
        time_ms: 100,
        hot_cue: 1,
        loop_end_ms: Some(900),
        rgb: Some((1, 2, 3)),
        ..Cue::default()
    };
    assert!(looped.is_loop());
    assert_eq!(cue_colour(&looped), (1, 2, 3));
    assert_eq!(cue_colour(&cue(0, 8)), (0xFF, 0xE8, 0x00));
    let t = cue2_tag(&[looped], true).expect("pco2");
    let e = &t.payload()[12..];
    assert_eq!(e[4], 2);
    assert_eq!(&e[33..36], &[1, 2, 3]);
    assert!(cue_tag(&[cue(-5, 1)], true).is_ok());
}

#[test]
fn a_comment_goes_before_the_colour_and_lengthens_the_entry() {
    let plain = cue2_tag(&[cue(100, 1)], true).expect("pco2");
    assert_eq!(plain.payload().len(), 88, "no comment: the fixed entry");
    let named = Cue {
        comment: "Drop".into(),
        rgb: Some((9, 8, 7)),
        ..cue(100, 1)
    };
    let t = cue2_tag(&[named], true).expect("pco2");
    let entry = t.payload();
    // "Drop" and its NUL in UTF-16BE: 10 bytes.
    assert_eq!(entry.len(), 98);
    assert_eq!(&entry[8..12], &98u32.to_be_bytes());
    assert_eq!(&entry[40..44], &10u32.to_be_bytes());
    assert_eq!(&entry[44..54], b"\0D\0r\0o\0p\0\0");
    assert_eq!(&entry[55..58], &[9, 8, 7]);
}
