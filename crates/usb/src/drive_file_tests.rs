use super::*;

fn analysis(bpm: f64) -> TrackAnalysis {
    TrackAnalysis {
        bpm: Some(bpm),
        genre: "Techno".into(),
        ..TrackAnalysis::default()
    }
}

#[test]
fn usb_drive_file_keys_each_track_by_where_the_export_put_it() {
    let key = tempfile::tempdir().expect("key");
    let placed = key.path().join("Contents/A/a.mp3");
    std::fs::create_dir_all(placed.parent().expect("folder")).expect("folder");
    std::fs::write(&placed, b"audio").expect("write");
    let tracks = [
        DeviceTrack {
            source: "/m/a.mp3".into(),
            device_path: "/Contents/A/a.mp3".into(),
            ..DeviceTrack::default()
        },
        DeviceTrack {
            source: "/m/not placed.mp3".into(),
            ..DeviceTrack::default()
        },
    ];
    let analyses: Analyses = [
        (PathBuf::from("/m/a.mp3"), analysis(124.0)),
        (PathBuf::from("/m/not placed.mp3"), analysis(90.0)),
    ]
    .into_iter()
    .collect();
    assert_eq!(write(key.path(), &tracks, &analyses), Ok(1));
    let read = drive_analysis::read_trusted(key.path())
        .expect("read")
        .expect("a file");
    assert_eq!(read.entries.len(), 1);
    assert_eq!(read.entries[0].path, "Contents/A/a.mp3");
    assert_eq!(read.entries[0].analysis.bpm, Some(124.0));
    assert_eq!(write(key.path(), &tracks, &Analyses::new()), Ok(0));
}
