use fades_engine::journal::DeckMark;
use fades_engine::{MixerCommand, journal::codec};

use super::*;

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fades-set-file-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn stamped(frame: u64, origin: Origin, event: SetEvent, note: u64) -> Stamped {
    Stamped {
        frame,
        seq: 0,
        origin,
        event,
        note,
    }
}

/// A part file's bytes: a header, a track, the state at the start, two
/// checkpoints and two moves.
fn part_bytes() -> Vec<u8> {
    let mut w = Vec::new();
    let header = SetHeader {
        title: "Set".into(),
        rate: 48_000,
        block: 256,
        ..SetHeader::default()
    };
    codec::put_record(&mut w, codec::HEADER, &serde_json::to_vec(&header).unwrap());
    let track = TrackRecord {
        index: 0,
        entry: TrackEntry {
            uid: Some("abc".into()),
            title: "One".into(),
            artist: "Someone".into(),
            length_s: 300.0,
            stems: None,
        },
    };
    codec::put_record(&mut w, codec::TRACK, &serde_json::to_vec(&track).unwrap());
    let mut moves = MoveWriter::default();
    let snap = [
        SetEvent::Mixer(MixerCommand::Fader(0, 0.8)),
        SetEvent::Material(1, MaterialKind::Load),
    ];
    for (i, e) in snap.into_iter().enumerate() {
        moves.put(&mut w, &stamped(0, Origin::Snapshot, e, u64::from(i == 1)));
    }
    let mut first = Checkpoint::default();
    first.decks[1] = DeckMark {
        generation: 1,
        loaded: true,
        position_s: 12.5,
        tempo: 1.0,
        playing: true,
    };
    first.clock_bpm = 124.0;
    first.clock_beat = 3.5;
    codec::put_checkpoint(&mut w, &first);
    moves.put(
        &mut w,
        &stamped(
            0,
            Origin::Gesture,
            SetEvent::Mixer(MixerCommand::Crossfader(0.1)),
            0,
        ),
    );
    moves.put(
        &mut w,
        &stamped(
            48_000,
            Origin::Gesture,
            SetEvent::Mixer(MixerCommand::Crossfader(0.9)),
            0,
        ),
    );
    // A record's drive, on its own stream of frames.
    let mut outside = MoveWriter::default();
    outside.put_as(
        &mut w,
        codec::OUTSIDE,
        &stamped(
            48_256,
            Origin::Gesture,
            SetEvent::Drive(0, fades_engine::DriveMove::default()),
            0,
        ),
    );
    codec::put_checkpoint(
        &mut w,
        &Checkpoint {
            frame: 48_128,
            ..first
        },
    );
    w
}

#[test]
fn a_part_becomes_a_set_with_its_start_first_and_the_decks_placed() {
    let set = compose(codec::read_stream(&part_bytes()));
    assert_eq!(set.header.title, "Set");
    assert_eq!(set.header.tracks.len(), 1);
    assert_eq!(set.header.tracks[0].uid.as_deref(), Some("abc"));
    assert_eq!(set.header.length_frames, 48_256, "to the last drive");
    assert_eq!(set.outside.len(), 1);
    let events: Vec<String> = set
        .moves
        .iter()
        .map(|m| format!("{} {:?}", m.frame, m.event))
        .collect();
    assert_eq!(
        events,
        [
            "0 Mixer(Fader(0, 0.8))",
            "0 Material(1, Load)",
            "0 Sync(SetClock { bpm: 124.0, beat: 3.5 })",
            "0 Deck(1, Seek { seconds: 12.5 })",
            "0 Deck(1, Play)",
            "0 Mixer(Crossfader(0.1))",
            "48000 Mixer(Crossfader(0.9))",
        ]
    );
    assert_eq!(set.moves[1].note, 1, "the load names its track");
}

#[test]
fn a_set_written_reads_back_and_its_part_goes() {
    let dir = dir("round");
    let part = dir.join("Set 2026-12-13 21-04.fset.part");
    std::fs::write(&part, part_bytes()).unwrap();
    assert_eq!(leftover_parts(&dir), std::slice::from_ref(&part));
    let path = finish_part(&part, |h| h.flags.recovered = true).unwrap();
    assert_eq!(path, dir.join("Set 2026-12-13 21-04.fset"));
    assert!(!part.exists());
    assert_eq!(leftover_parts(&dir).len(), 0);
    assert_eq!(sets_in(&dir), std::slice::from_ref(&path));
    let set = read(&path).unwrap();
    assert!(set.header.flags.recovered);
    assert_eq!(set.moves.len(), 7);
    assert_eq!(set.checkpoints.len(), 2);
    assert_eq!(set.moves[6].frame, 48_000);
    assert_eq!(set.outside.len(), 1);
    assert_eq!(set.outside[0].frame, 48_256);
    assert!(matches!(set.outside[0].event, SetEvent::Drive(0, _)));
    assert!(!set.newer);
    assert_eq!(read_header(&path).unwrap(), set.header);
    drop(std::fs::remove_dir_all(dir));
}

#[test]
fn a_header_reads_field_by_field() {
    let text = br#"{"title": "Friday", "rate": "fast", "version": 9, "later": [1, 2]}"#;
    let header: SetHeader = tolerant(text);
    assert_eq!(header.title, "Friday");
    assert_eq!(header.rate, 0, "unreadable: the default");
    assert_eq!(header.version, 9);
    assert_eq!(header.format, FORMAT);
    let nothing: SetHeader = tolerant(b"not json");
    assert_eq!(nothing, SetHeader::default());
}

#[test]
fn names_and_free_paths() {
    let now = fades_library::clock::LocalTime {
        year: 2026,
        month: 12,
        day: 3,
        seconds: 21 * 3600 + 4 * 60 + 33,
    };
    assert_eq!(name_at(now), "Set 2026-12-03 21-04");
    let dir = dir("names");
    let first = free_path(&dir, "Set");
    assert_eq!(first, dir.join("Set.fset.part"));
    std::fs::write(dir.join("Set.fset"), b"").unwrap();
    assert_eq!(free_path(&dir, "Set"), dir.join("Set (1).fset.part"));
    drop(std::fs::remove_dir_all(dir));
}

/// Size per hour (design 3.4), measured on a synthetic busy hour: 40
/// mixer moves a second, ten minutes of scratching (a move per callback),
/// four decks in the checkpoints. Printed with `--nocapture`.
#[test]
fn an_hour_of_a_busy_set_takes_a_few_megabytes() {
    const RATE: u64 = 48_000;
    const BLOCK: u64 = 256;
    let mut noise = 0x1234_5678u32;
    let mut next = || {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        noise
    };
    let mut set = SetFile::default();
    set.header.rate = 48_000;
    let hour = 3600 * RATE;
    // Mixer moves: a fader or a knob each 25 ms, on the callback's frame.
    let mut frame = 0;
    while frame < hour {
        let r = next();
        let channel = (r % 4) as usize;
        let value = (r >> 8) as f32 / 16_777_216.0;
        let event = match r % 3 {
            0 => SetEvent::Mixer(MixerCommand::Fader(channel, value)),
            1 => SetEvent::Mixer(MixerCommand::Eq(channel, fades_engine::Band::Low, value)),
            _ => SetEvent::Mixer(MixerCommand::Filter(channel, value)),
        };
        set.moves
            .push(stamped(frame / BLOCK * BLOCK, Origin::Gesture, event, 0));
        frame += RATE / 40;
    }
    // Ten minutes of scratching: a move per callback.
    let scratch_from = 1800 * RATE;
    let mut f = scratch_from;
    while f < scratch_from + 600 * RATE {
        let delta = f64::from(next() % 1000) / 100_000.0 - 0.005;
        set.moves.push(stamped(
            f,
            Origin::Gesture,
            SetEvent::Deck(1, DeckCommand::ScratchMove(delta)),
            0,
        ));
        f += BLOCK;
    }
    set.moves.sort_by_key(|m| m.frame);
    for s in 0..3600u64 {
        let mut mark = Checkpoint {
            frame: s * RATE,
            clock_bpm: 124.0,
            clock_beat: s as f64 * 2.07,
            ..Checkpoint::default()
        };
        for (d, deck) in mark.decks.iter_mut().enumerate() {
            *deck = DeckMark {
                generation: s / 300 + d as u64,
                loaded: true,
                position_s: (s % 300) as f64 + 0.013 * d as f64,
                tempo: 1.0 + f64::from(next() % 100) / 10_000.0,
                playing: d < 2,
            };
        }
        set.checkpoints.push(mark);
    }
    let dir = dir("size");
    let path = dir.join("hour.fset");
    write(&path, &set).unwrap();
    let size = std::fs::metadata(&path).unwrap().len();
    let mut raw = Vec::new();
    let mut moves = MoveWriter::default();
    for m in &set.moves {
        moves.put(&mut raw, m);
    }
    let mut marks = Vec::new();
    for c in &set.checkpoints {
        codec::put_checkpoint(&mut marks, c);
    }
    println!(
        "set size per hour: {} moves, raw moves {} KB, raw checkpoints {} KB, file {} KB",
        set.moves.len(),
        raw.len() / 1024,
        marks.len() / 1024,
        size / 1024
    );
    assert!(size < 4 * 1024 * 1024, "{size}");
    drop(std::fs::remove_dir_all(dir));
}
