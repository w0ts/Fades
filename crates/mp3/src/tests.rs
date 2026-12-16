use super::*;

fn sine(rate: u32, seconds: f32) -> Vec<f32> {
    let n = (rate as f32 * seconds) as usize;
    (0..n)
        .flat_map(|i| {
            let t = i as f32 / rate as f32;
            [
                (t * 440.0 * std::f32::consts::TAU).sin() * 0.5,
                (t * 660.0 * std::f32::consts::TAU).sin() * 0.5,
            ]
        })
        .collect()
}

#[test]
fn rates_map_to_ones_mp3_has() {
    assert_eq!(file_rate(44_100), 44_100);
    assert_eq!(file_rate(48_000), 48_000);
    assert_eq!(file_rate(32_000), 32_000);
    assert_eq!(file_rate(88_200), 44_100);
    assert_eq!(file_rate(96_000), 48_000);
}

#[test]
fn both_bit_rates_decode_back_at_the_right_length_and_rate() {
    let dir = std::env::temp_dir().join(format!("fades-mp3-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (kbps, rate) in [(Kbps::K256, 44_100), (Kbps::K320, 48_000)] {
        let path = dir.join(format!("{}.mp3", kbps.value()));
        let mut w = Mp3Writer::create(&path, rate, kbps).unwrap();
        let samples = sine(rate, 2.0);
        // Feed it in the recorder's irregular pieces.
        for piece in samples.chunks(2 * 1000 + 6) {
            w.write(piece, 1.0).unwrap();
        }
        assert!(w.data_bytes() > 0);
        w.finish().unwrap();
        let bytes = std::fs::metadata(&path).unwrap().len() - id3::ROOM as u64;
        let kbit_s = bytes as f64 * 8.0 / 2.0 / 1000.0;
        assert!(
            (kbit_s - f64::from(kbps.value())).abs() < 12.0,
            "{kbps:?}: {kbit_s} kbit/s"
        );
        let track = fades_decode::decode_file(&path).unwrap();
        assert_eq!(track.sample_rate(), rate, "{kbps:?}");
        let seconds = track.frames() as f64 / f64::from(rate);
        assert!((seconds - 2.0).abs() < 0.05, "{kbps:?}: {seconds} s");
        assert_eq!(track.samples().len() as u64, track.frames() as u64 * 2);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A finished file of 3 s with two chapters.
fn with_list(path: &Path) {
    let mut w = Mp3Writer::create(path, 44_100, Kbps::K320).unwrap();
    w.write(&sine(44_100, 3.0), 1.0).unwrap();
    w.finish().unwrap();
    let chapter = |start_s, end_s, name: &str| Chapter {
        start_s,
        end_s,
        name: name.into(),
    };
    let chapters = [
        chapter(0.0, 1.2504, "Ann - Piñata 東京"),
        chapter(1.2504, 3.0, "Bob - Two"),
    ];
    let whole = w.embed(&chapters, "0:00 Ann - Piñata 東京\n0:01 Bob - Two");
    assert!(whole.unwrap());
}

#[test]
fn another_reader_finds_the_chapters_the_text_and_the_length() {
    use lofty::config::{ParseOptions, ParsingMode};
    use lofty::file::AudioFile;
    use lofty::id3::v2::Frame;

    let path = std::env::temp_dir().join(format!("fades-mp3-list-{}.mp3", std::process::id()));
    with_list(&path);
    let mut file = File::open(&path).unwrap();
    let strict = ParseOptions::new().parsing_mode(ParsingMode::Strict);
    let mp3 = lofty::mpeg::MpegFile::read_from(&mut file, strict).unwrap();
    let mut chapters = Vec::new();
    let (mut contents, mut text) = (Vec::new(), String::new());
    for frame in mp3.id3v2().unwrap() {
        match frame {
            Frame::Chapter(c) => chapters.push((
                c.id.to_string(),
                c.times.clone(),
                c.title().unwrap().to_owned(),
            )),
            Frame::TableOfContents(c) => contents.extend(c.entries.iter().map(ToString::to_string)),
            Frame::UnsynchronizedText(t) => text = t.content.to_string(),
            _ => {}
        }
    }
    assert_eq!(
        chapters,
        [
            ("c0".to_owned(), 0..1250, "Ann - Piñata 東京".to_owned()),
            ("c1".to_owned(), 1250..3000, "Bob - Two".to_owned())
        ]
    );
    assert_eq!(contents, ["c0", "c1"]);
    assert_eq!(text, "0:00 Ann - Piñata 東京\n0:01 Bob - Two");
    let seconds = mp3.properties().duration().as_secs_f64();
    assert!((seconds - 3.0).abs() < 0.06, "{seconds}");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn the_music_and_its_header_frame_follow_the_room_for_the_list() {
    let path = std::env::temp_dir().join(format!("fades-mp3-room-{}.mp3", std::process::id()));
    with_list(&path);
    let bytes = std::fs::read(&path).unwrap();
    // The header frame: a frame sync, and its name after the side info.
    assert_eq!(bytes[id3::ROOM], 0xff);
    assert_eq!(bytes[id3::ROOM + 36..id3::ROOM + 40], *b"Info");
    // With the encoder's delay and padding trimmed as it says, all that was
    // recorded is there, each sample in its place.
    let track = fades_decode::decode_file(&path).unwrap();
    assert_eq!(track.frames(), 3 * 44_100);
    let recorded = sine(44_100, 3.0);
    for (got, x) in track.samples().iter().zip(&recorded).skip(4000).take(4000) {
        assert!((got - x).abs() < 0.01, "{got} vs {x}");
    }
    std::fs::remove_file(path).unwrap();
}
