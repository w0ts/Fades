//! The track list inside a finished recording, as another program finds it,
//! and what Fades itself still reads of such a file.

use super::*;
use crate::track_list::file;

const RATE: u32 = 44_100;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let name = format!("fades-embed-{name}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn listed(title: &str, in_s: f64, out_s: f64) -> ListedTrack {
    ListedTrack {
        artist: "Ann".into(),
        title: title.into(),
        in_s,
        out_s,
        ..ListedTrack::default()
    }
}

fn two_tracks() -> TrackList {
    TrackList {
        length_s: 3.0,
        tracks: vec![
            listed("Piñata 東京", 0.0, 2.0),
            // Comes in over the first.
            listed("Energy 7", 1.5, 3.0),
        ],
    }
}

/// A recording of 3 s, with `list` in it.
fn record(path: &Path, format: Format, list: &TrackList) {
    let samples: Vec<f32> = (0..RATE * 3)
        .flat_map(|i| [(i as f32 * 0.05).sin() * 0.5; 2])
        .collect();
    let mut w = Writer::create(path, format, RATE).unwrap();
    w.write(&samples, 1.0).unwrap();
    w.finish().unwrap();
    embed(&mut w, path, list);
}

type Chunk = ([u8; 4], Vec<u8>);

/// The chunks of `bytes`, which must be whole, each on an even byte, up to
/// the end.
fn chunks(bytes: &[u8]) -> Vec<Chunk> {
    let mut at = 0;
    let mut out = Vec::new();
    while at < bytes.len() {
        let id = bytes[at..at + 4].try_into().unwrap();
        let len = word(bytes, at + 4) as usize;
        out.push((id, bytes[at + 8..at + 8 + len].to_vec()));
        at += 8 + len + len % 2;
    }
    assert_eq!(at, bytes.len());
    out
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn ended_text(body: &[u8]) -> String {
    let (end, text) = body.split_last().unwrap();
    assert_eq!(*end, 0);
    String::from_utf8(text.to_vec()).unwrap()
}

/// The markers (frame and name) and the text of a WAV file.
fn wav_list(path: &Path) -> (Vec<(u32, String)>, String) {
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(bytes[..4], *b"RIFF");
    assert_eq!(word(&bytes, 4) as usize, bytes.len() - 8);
    let all = chunks(&bytes[12..]);
    let ids: Vec<_> = all.iter().map(|(id, _)| id).collect();
    let after: Vec<_> = ids.iter().skip_while(|id| **id != b"data").collect();
    assert_eq!(after, [&b"data", &b"cue ", &b"LIST", &b"LIST"]);
    let [(_, cue), (_, names), (_, info)] = &all[all.len() - 3..] else {
        panic!("no list");
    };
    assert_eq!(names[..4], *b"adtl");
    let names = chunks(&names[4..]);
    assert_eq!(word(cue, 0) as usize, names.len());
    let points = cue[4..].as_chunks::<24>().0.iter().zip(&names);
    let markers = points.map(|(point, (id, label))| {
        assert_eq!(id, b"labl");
        assert_eq!(point[..4], label[..4], "the same marker");
        assert_eq!(point[8..12], *b"data");
        assert_eq!(point[4..8], point[20..]);
        (word(point, 20), ended_text(&label[4..]))
    });
    assert_eq!(info[..4], *b"INFO");
    let info = chunks(&info[4..]);
    let (_, text) = info.iter().find(|(id, _)| id == b"ICMT").unwrap();
    (markers.collect(), ended_text(text))
}

#[test]
fn a_wav_recording_has_its_markers_and_its_text_after_the_audio() {
    let dir = Dir::new("wav");
    for format in [Format::Pcm16, Format::Pcm24, Format::Float32] {
        let path = dir.0.join("mix.wav");
        record(&path, format, &two_tracks());
        let (markers, text) = wav_list(&path);
        assert_eq!(
            markers,
            [
                (0, "Ann - Piñata 東京".to_owned()),
                (RATE * 3 / 2, "Ann - Energy 7".to_owned())
            ]
        );
        assert_eq!(text, "0:00 Ann - Piñata 東京\n0:01 Ann - Energy 7");
    }
}

#[test]
fn fades_reads_a_recording_the_same_with_and_without_its_list() {
    let dir = Dir::new("same");
    for format in Format::ALL {
        let name = |kind| {
            dir.0
                .join(format!("{kind} {format:?}.{}", format.extension()))
        };
        let (with, without) = (name("with"), name("without"));
        record(&with, format, &two_tracks());
        record(&without, format, &TrackList::default());
        assert_ne!(
            std::fs::read(&with).unwrap(),
            std::fs::read(&without).unwrap()
        );
        let hash = |path| fades_library::audio_hash(path).unwrap();
        assert_eq!(hash(&with), hash(&without), "{format:?}");
        let length = |path| fades_library::audio_hash::audio_len(path).unwrap();
        assert_eq!(length(&with), length(&without), "{format:?}");
        let decode = |path| fades_decode::decode_file(path).unwrap();
        assert!(decode(&with) == decode(&without), "{format:?}");
        let stated = fades_decode::stated_duration_s(&with).unwrap();
        assert!((stated - 3.0).abs() < 0.001, "{format:?}: {stated}");

        let tags = fades_library::tags::read(&with).unwrap();
        assert_eq!(tags, fades_library::tags::read(&without).unwrap());
        assert_eq!((tags.title, tags.artist), Default::default());
        assert_eq!(tags.comment, "", "{format:?}");
        let read = tags.duration_s.unwrap();
        assert!((read - 3.0).abs() < 0.06, "{format:?}: {read}");
    }
}

#[test]
fn a_recording_without_tracks_has_nothing_after_its_audio() {
    let dir = Dir::new("none");
    let path = dir.0.join("mix.wav");
    record(&path, Format::Pcm16, &TrackList::default());
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.len(), 44 + RATE as usize * 3 * 4);
    assert_eq!(word(&bytes, 4) as usize, bytes.len() - 8);
}

#[test]
fn a_recording_cut_short_by_a_crash_still_plays() {
    let dir = Dir::new("crash");
    let path = dir.0.join("mix.mp3");
    let mut w = Writer::create(&path, Format::Mp3At320, RATE).unwrap();
    for _ in 0..300 {
        w.write(&[0.25; 882], 1.0).unwrap();
    }
    // As the file is on the disk while the recording still goes on.
    let copy = dir.0.join("crashed.mp3");
    std::fs::copy(&path, &copy).unwrap();
    let track = fades_decode::decode_file(&copy).unwrap();
    assert!(track.duration_s() > 1.0, "{}", track.duration_s());
}

#[test]
fn each_file_of_a_split_recording_carries_its_own_list() {
    let dir = Dir::new("split");
    let mut rec = Recorder::default();
    let options = Options {
        dir: dir.0.clone(),
        prefix: "t".into(),
        split_mb: 650,
        format: Format::Pcm16,
    };
    let Command::RecordTap(Some(mut tap)) = rec.start(100, &options).unwrap() else {
        panic!("no tap");
    };
    rec.set_tracks(vec![
        listed("One", 0.0, 8.0),
        listed("Two", 1.0, f64::INFINITY),
    ]);
    // The ring holds 4 s.
    assert!(tap.push(&[0.5; 800]));
    std::thread::sleep(POLL * 3);
    rec.cut();
    std::thread::sleep(POLL * 3);
    assert!(tap.push(&[0.5; 800]));
    std::thread::sleep(POLL * 3);
    drop(rec.stop());
    let files = rec.take_finished();
    let (one, two) = ("Ann - One", "Ann - Two");
    assert_eq!(
        wav_list(&files[0]),
        (
            vec![(0, one.to_owned()), (100, two.to_owned())],
            format!("0:00 {one}\n0:01 {two}")
        )
    );
    // Both play already when the second file starts.
    assert_eq!(
        wav_list(&files[1]),
        (
            vec![(0, format!("{one} / {two}"))],
            format!("0:00 {one}\n0:00 {two}")
        )
    );
    assert!(files.iter().all(|f| file::read(f).unwrap().is_some()));
}

#[test]
fn tags_the_user_writes_leave_the_audio_and_the_list() {
    let dir = Dir::new("tags");
    let mut lib = fades_library::Library::open_in_memory().unwrap();
    for format in [Format::Pcm24, Format::Mp3At320] {
        let path = dir.0.join(format!("mix.{}", format.extension()));
        record(&path, format, &two_tracks());
        let id = lib.add_file(&path).unwrap();
        let track = lib.track(id).unwrap().unwrap();
        assert_eq!((track.title.as_str(), track.artist.as_str()), ("mix", ""));
        let before = fades_library::audio_hash(&path).unwrap();
        lib.set_text(id, fades_library::TextField::Title, "Friday")
            .unwrap();
        lib.write_tags(id, fades_formats::nml::KeyNotation::OpenKey)
            .unwrap();
        let tags = fades_library::tags::read(&path).unwrap();
        assert_eq!((tags.title.as_str(), tags.comment.as_str()), ("Friday", ""));
        assert_eq!(fades_library::audio_hash(&path).unwrap(), before);
        assert_eq!(fades_decode::decode_file(&path).unwrap().frames(), 132_300);
        let bytes = std::fs::read(&path).unwrap();
        let count = |id: &[u8]| bytes.windows(4).filter(|w| *w == id).count();
        let marks: &[u8] = if format == Format::Pcm24 {
            b"labl"
        } else {
            b"CHAP"
        };
        assert_eq!(count(marks), 2, "{format:?}");
    }
}
