mod format;
pub(crate) mod wav;
mod wav_marks;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fades_engine::{Command, RecordFeed, record_tap};
use fades_library::clock::LocalTime;

use fades_mp3::Mp3Writer;
pub use format::Format;
use format::Kind;
use wav::WavWriter;

use crate::track_list::embedded::Embedded;
use crate::track_list::{self, ListedTrack, TrackList};

const RING_SECONDS: f64 = 4.0;
const POLL: Duration = Duration::from_millis(50);
/// How often the open file's track list is written while it records: what a
/// crash can lose of it.
const LIST_EVERY: Duration = Duration::from_secs(10);
/// How often the open file says how long it is: what a crash can lose of the
/// recording.
const MARK_EVERY: Duration = Duration::from_secs(1);
const MB: u64 = 1024 * 1024;
const WAV_LIMIT: u64 = u32::MAX as u64 - 64 * MB;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub dir: PathBuf,
    pub prefix: String,
    pub split_mb: u32,
    pub format: Format,
}

/// A WAV file cannot pass 4 GB; an MP3 has no such limit.
fn split_bytes(options: &Options) -> u64 {
    let wanted = u64::from(options.split_mb.max(1)) * MB;
    match options.format.kind() {
        Kind::Wav(_) => wanted.min(WAV_LIMIT),
        Kind::Mp3(_) => wanted,
    }
}

pub fn gain(knob: f32) -> f32 {
    (2.0 * (2.0 * knob.clamp(0.0, 1.0) - 1.0)).exp2()
}

fn file_safe(text: &str) -> String {
    text.chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect()
}

fn hms(seconds: u64) -> String {
    format!(
        "{:02}h{:02}m{:02}s",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

pub fn first_name(prefix: &str, now: LocalTime) -> String {
    let prefix = if prefix.trim().is_empty() {
        "Recording".to_owned()
    } else {
        file_safe(prefix.trim())
    };
    format!(
        "{prefix}_{}-{:02}-{:02}_{}",
        now.year,
        now.month,
        now.day,
        hms(u64::from(now.seconds))
    )
}

pub fn split_name(first: &str, recorded_s: u64) -> String {
    format!("{first}_{}", hms(recorded_s))
}

fn free_path(dir: &Path, name: &str, extension: &str) -> PathBuf {
    let mut path = dir.join(format!("{name}.{extension}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{name} {n}.{extension}"));
        n += 1;
    }
    path
}

/// The open file: WAV, or MP3 encoded here on the writer thread as the
/// samples arrive (never in the audio callback).
enum Writer {
    Wav(WavWriter),
    Mp3(Mp3Writer),
}

impl Writer {
    fn create(path: &Path, format: Format, rate: u32) -> std::io::Result<Self> {
        Ok(match format.kind() {
            Kind::Wav(pcm) => Self::Wav(WavWriter::create(path, pcm, rate)?),
            Kind::Mp3(kbps) => Self::Mp3(Mp3Writer::create(path, rate, kbps)?),
        })
    }

    fn write(&mut self, samples: &[f32], gain: f32) -> std::io::Result<()> {
        match self {
            Self::Wav(w) => w.write(samples, gain),
            Self::Mp3(w) => w.write(samples, gain),
        }
    }

    fn data_bytes(&self) -> u64 {
        match self {
            Self::Wav(w) => w.data_bytes(),
            Self::Mp3(w) => w.data_bytes(),
        }
    }

    /// Makes the file play up to here, should nothing more come. An MP3 does
    /// by itself.
    fn mark(&mut self) -> std::io::Result<()> {
        match self {
            Self::Wav(w) => w.finish(),
            Self::Mp3(_) => Ok(()),
        }
    }

    fn finish(&mut self) -> std::io::Result<()> {
        match self {
            Self::Wav(w) => w.finish(),
            Self::Mp3(w) => w.finish(),
        }
    }

    /// Puts the track list into the finished file; `false` when not all of
    /// it fitted.
    fn embed(&mut self, list: &Embedded) -> std::io::Result<bool> {
        match self {
            Self::Wav(w) => w.embed(list).map(|()| true),
            Self::Mp3(w) => w.embed(&list.chapters, &list.text),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    pub recording: bool,
    pub seconds: f64,
    pub file: Option<PathBuf>,
    pub peak: [f32; 2],
    pub error: Option<String>,
}

#[derive(Default)]
struct Shared {
    status: Mutex<Status>,
    finished: Mutex<Vec<PathBuf>>,
    /// The tracks in the master out since the recording started.
    tracks: Mutex<Vec<ListedTrack>>,
    stop: AtomicBool,
    cut: AtomicBool,
    gain: AtomicU32,
}

impl Shared {
    fn status(&self) -> std::sync::MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Recorder {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    pub last: Option<PathBuf>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("recording", &self.recording())
            .finish_non_exhaustive()
    }
}

impl Default for Recorder {
    fn default() -> Self {
        let shared = Shared::default();
        shared.gain.store(1f32.to_bits(), Ordering::Relaxed);
        Self {
            shared: Arc::new(shared),
            worker: None,
            last: None,
        }
    }
}

impl Recorder {
    pub fn recording(&self) -> bool {
        self.worker.is_some()
    }

    /// Whether the recording ended by itself (a write failed): REC is
    /// still on, but nothing is written any more.
    pub fn ended(&self) -> bool {
        self.worker.as_ref().is_some_and(JoinHandle::is_finished)
    }

    /// Has the writing end as a failed write would.
    #[cfg(test)]
    pub fn fail(&self, why: &str) {
        self.shared.status().error = Some(why.to_owned());
        self.shared.stop.store(true, Ordering::Relaxed);
    }

    pub fn set_gain(&self, knob: f32) {
        self.shared
            .gain
            .store(gain(knob).to_bits(), Ordering::Relaxed);
    }

    pub fn start(&mut self, rate: u32, options: &Options) -> anyhow::Result<Command> {
        if self.recording() {
            anyhow::bail!("already recording");
        }
        std::fs::create_dir_all(&options.dir)?;
        let first = first_name(&options.prefix, LocalTime::now());
        let path = free_path(&options.dir, &first, options.format.extension());
        let writer = Writer::create(&path, options.format, rate)?;
        let (tap, feed) = record_tap(rate, RING_SECONDS);
        self.shared.stop.store(false, Ordering::Relaxed);
        self.shared.cut.store(false, Ordering::Relaxed);
        self.set_tracks(Vec::new());
        *self.shared.status() = Status {
            recording: true,
            file: Some(path.clone()),
            ..Status::default()
        };
        let job = Job {
            shared: Arc::clone(&self.shared),
            feed,
            rate,
            dir: options.dir.clone(),
            format: options.format,
            first,
            split_bytes: split_bytes(options),
            writer: Some((writer, path)),
            frames: 0,
            file_start: 0,
            listed: Instant::now(),
            marked: Instant::now(),
        };
        self.worker = Some(
            std::thread::Builder::new()
                .name("mix-recorder".into())
                .spawn(move || job.run())?,
        );
        Ok(Command::RecordTap(Some(tap)))
    }

    pub fn stop(&mut self) -> Command {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            drop(worker.join());
        }
        Command::RecordTap(None)
    }

    pub fn cut(&self) {
        if self.recording() {
            self.shared.cut.store(true, Ordering::Relaxed);
        }
    }

    /// How long the recording is, in all its files, as written.
    pub fn seconds(&self) -> f64 {
        self.shared.status().seconds
    }

    /// The tracks in the master out so far, in seconds from the
    /// recording's start: each file's list is made of them.
    pub fn set_tracks(&self, tracks: Vec<ListedTrack>) {
        *self
            .shared
            .tracks
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = tracks;
    }

    pub fn set_error(&self, error: String) {
        self.shared.status().error = Some(error);
    }

    pub fn status(&self) -> Status {
        let mut s = self.shared.status();
        let out = s.clone();
        s.peak = [0.0; 2];
        out
    }

    pub fn take_finished(&mut self) -> Vec<PathBuf> {
        let files: Vec<PathBuf> = std::mem::take(
            &mut *self
                .shared
                .finished
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        if let Some(f) = files.last() {
            self.last = Some(f.clone());
        }
        files
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.recording() {
            drop(self.stop());
        }
    }
}

struct Job {
    shared: Arc<Shared>,
    feed: RecordFeed,
    rate: u32,
    dir: PathBuf,
    format: Format,
    first: String,
    split_bytes: u64,
    writer: Option<(Writer, PathBuf)>,
    frames: u64,
    /// The frame the open file starts at.
    file_start: u64,
    /// When its track list was last written.
    listed: Instant,
    /// When its length was last written into it.
    marked: Instant,
}

impl Job {
    fn run(mut self) {
        let mut buf = Vec::new();
        loop {
            let stopping = self.shared.stop.load(Ordering::Relaxed);
            buf.clear();
            self.feed.drain(&mut buf);
            if let Err(e) = self.write(&buf) {
                self.shared.status().error = Some(e.to_string());
                break;
            }
            if stopping {
                break;
            }
            if self.listed.elapsed() >= LIST_EVERY {
                self.write_track_list(&self.track_list(), false);
                self.listed = Instant::now();
            }
            std::thread::sleep(POLL);
        }
        self.close();
        let mut s = self.shared.status();
        s.recording = false;
        s.file = None;
    }

    fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        let gain = f32::from_bits(self.shared.gain.load(Ordering::Relaxed));
        let cut = self.shared.cut.swap(false, Ordering::Relaxed);
        let full = self
            .writer
            .as_ref()
            .is_some_and(|(w, _)| w.data_bytes() >= self.split_bytes);
        if cut || full {
            self.next_file()?;
        }
        if let Some((w, _)) = &mut self.writer {
            w.write(samples, gain)?;
            if self.marked.elapsed() >= MARK_EVERY {
                w.mark()?;
                self.marked = Instant::now();
            }
        }
        self.frames += samples.len() as u64 / 2;
        let mut peak = [0.0f32; 2];
        for [l, r] in samples.as_chunks::<2>().0 {
            peak[0] = peak[0].max((l * gain).abs());
            peak[1] = peak[1].max((r * gain).abs());
        }
        let mut s = self.shared.status();
        s.seconds = self.frames as f64 / f64::from(self.rate);
        s.peak = [s.peak[0].max(peak[0]), s.peak[1].max(peak[1])];
        Ok(())
    }

    fn next_file(&mut self) -> std::io::Result<()> {
        self.close();
        let name = split_name(&self.first, self.frames / u64::from(self.rate));
        let path = free_path(&self.dir, &name, self.format.extension());
        self.writer = Some((Writer::create(&path, self.format, self.rate)?, path.clone()));
        self.file_start = self.frames;
        self.shared.status().file = Some(path);
        Ok(())
    }

    /// The open file's track list so far.
    fn track_list(&self) -> TrackList {
        let seconds = |frames: u64| frames as f64 / f64::from(self.rate);
        let tracks = self
            .shared
            .tracks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        track_list::part(&tracks, seconds(self.file_start), seconds(self.frames))
    }

    /// Writes the open file's track list beside it. Failing only leaves
    /// the file without one: the recording goes on.
    fn write_track_list(&self, list: &TrackList, last: bool) {
        let Some((_, path)) = &self.writer else {
            return;
        };
        if let Err(e) = track_list::file::write(path, list, last) {
            log::warn!("cannot write the track list of {}: {e}", path.display());
        }
    }

    fn close(&mut self) {
        let list = self.track_list();
        self.write_track_list(&list, true);
        if let Some((mut w, path)) = self.writer.take() {
            match w.finish() {
                Ok(()) => embed(&mut w, &path, &list),
                // The file still plays up to its last mark: it is listed too.
                Err(e) => self.shared.status().error = Some(e.to_string()),
            }
            self.shared
                .finished
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(path);
        }
    }
}

/// Puts the track list into the finished recording at `path`. Failing only
/// leaves it without one.
fn embed(recording: &mut Writer, path: &Path, list: &TrackList) {
    match recording.embed(&Embedded::of(list)) {
        Ok(true) => {}
        Ok(false) => log::warn!(
            "the track list of {} is too long to fit whole in it",
            path.display()
        ),
        Err(e) => log::warn!("cannot put the track list into {}: {e}", path.display()),
    }
}

#[cfg(test)]
mod embed_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u32, m: u32, s: u32) -> LocalTime {
        LocalTime {
            year: 2026,
            month: 10,
            day: 2,
            seconds: h * 3600 + m * 60 + s,
        }
    }

    #[test]
    fn names_are_right() {
        assert_eq!(
            first_name("", at(14, 5, 33)),
            "Recording_2026-10-02_14h05m33s"
        );
        assert_eq!(
            first_name("My: set", at(0, 0, 0)),
            "My_ set_2026-10-02_00h00m00s"
        );
        assert_eq!(
            split_name("Recording_2026-10-02_14h05m33s", 3725),
            "Recording_2026-10-02_14h05m33s_01h02m05s"
        );
    }

    #[test]
    fn gain_is_twelve_db_each_way() {
        assert!((gain(0.5) - 1.0).abs() < 1e-6);
        assert!((gain(1.0) - 4.0).abs() < 1e-6);
        assert!((gain(0.0) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn a_recording_is_cut_and_closed() {
        let dir = std::env::temp_dir().join(format!("fades-rec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut rec = Recorder::default();
        let options = Options {
            dir: dir.clone(),
            prefix: "t".into(),
            split_mb: 650,
            format: Format::Pcm16,
        };
        let Command::RecordTap(Some(mut tap)) = rec.start(1000, &options).unwrap() else {
            panic!("no tap");
        };
        assert!(tap.push(&[0.5; 2000]));
        std::thread::sleep(POLL * 3);
        rec.cut();
        std::thread::sleep(POLL * 3);
        assert!(tap.push(&[0.25; 1000]));
        std::thread::sleep(POLL * 3);
        assert!(matches!(rec.stop(), Command::RecordTap(None)));
        let files = rec.take_finished();
        assert_eq!(files.len(), 2, "{files:?}");
        assert!(files[1].to_string_lossy().ends_with("_00h00m01s.wav"));
        assert_eq!(rec.last.as_ref(), files.last());
        let first = fades_decode::decode_file(&files[0]).unwrap();
        assert_eq!(first.frames(), 1000);
        assert!(!rec.status().recording);
        // No track was played: each has its list, an empty one.
        let lengths = files
            .iter()
            .map(|f| track_list::file::read(f).unwrap().unwrap());
        let lengths: Vec<_> = lengths.map(|l| (l.length_s, l.tracks.len())).collect();
        assert_eq!(lengths, [(1.0, 0), (0.5, 0)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recording_cut_short_by_a_crash_plays() {
        let dir = std::env::temp_dir().join(format!("fades-rec-crash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut rec = Recorder::default();
        let options = Options {
            dir: dir.clone(),
            prefix: "t".into(),
            split_mb: 650,
            format: Format::Pcm24,
        };
        let Ok(Command::RecordTap(Some(mut tap))) = rec.start(44_100, &options) else {
            panic!("no tap");
        };
        assert!(tap.push(&[0.5; 2_000]));
        // The file as a crash would leave it, while the recorder goes on.
        let open = rec.status().file.expect("the open file");
        let left = dir.join("left.wav");
        let began = Instant::now();
        let frames = loop {
            std::fs::copy(&open, &left).unwrap();
            let frames = fades_decode::decode_file(&left).map_or(0, |t| t.frames());
            if frames > 0 || began.elapsed() > Duration::from_secs(60) {
                break frames;
            }
            std::thread::sleep(POLL);
        };
        assert!(rec.recording());
        assert_eq!(frames, 1_000);
        rec.stop();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn each_file_of_a_split_recording_gets_its_own_track_list() {
        let dir = std::env::temp_dir().join(format!("fades-rec-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut rec = Recorder::default();
        let options = Options {
            dir: dir.clone(),
            prefix: "t".into(),
            split_mb: 650,
            format: Format::Pcm16,
        };
        let Command::RecordTap(Some(mut tap)) = rec.start(100, &options).unwrap() else {
            panic!("no tap");
        };
        let listed = |title: &str, in_s, out_s| ListedTrack {
            title: title.into(),
            in_s,
            out_s,
            ..ListedTrack::default()
        };
        rec.set_tracks(vec![
            listed("One", 0.0, 6.0),
            listed("Two", 3.0, f64::INFINITY),
        ]);
        // The ring holds 4 s: 4 s, the cut, 4 s more.
        assert!(tap.push(&[0.5; 800]));
        std::thread::sleep(POLL * 3);
        assert!((rec.seconds() - 4.0).abs() < 1e-9, "{}", rec.seconds());
        rec.cut();
        std::thread::sleep(POLL * 3);
        assert!(tap.push(&[0.5; 800]));
        std::thread::sleep(POLL * 3);
        drop(rec.stop());
        let files = rec.take_finished();
        let times = |file: &Path| -> Vec<(String, f64, f64)> {
            let list = track_list::file::read(file).unwrap().unwrap();
            let tracks = list.tracks.into_iter();
            tracks.map(|t| (t.title, t.in_s, t.out_s)).collect()
        };
        // What the cut leaves under 3 s of is not listed there: Two's first
        // second, One's last two.
        assert_eq!(times(&files[0]), [("One".to_owned(), 0.0, 4.0)]);
        assert_eq!(times(&files[1]), [("Two".to_owned(), 0.0, 4.0)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_mp3_recording_is_encoded_while_recording() {
        let dir = std::env::temp_dir().join(format!("fades-rec-mp3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut rec = Recorder::default();
        let options = Options {
            dir: dir.clone(),
            prefix: "t".into(),
            split_mb: 650,
            format: Format::Mp3At256,
        };
        let Command::RecordTap(Some(mut tap)) = rec.start(44_100, &options).unwrap() else {
            panic!("no tap");
        };
        let samples: Vec<f32> = (0..88_200 * 2)
            .map(|i| ((i / 2) as f32 * 0.05).sin() * 0.5)
            .collect();
        for piece in samples.chunks(8820) {
            assert!(tap.push(piece));
            std::thread::sleep(POLL * 2);
        }
        assert!(matches!(rec.stop(), Command::RecordTap(None)));
        let files = rec.take_finished();
        assert_eq!(files.len(), 1, "{files:?}");
        assert_eq!(files[0].extension().and_then(|e| e.to_str()), Some("mp3"));
        let track = fades_decode::decode_file(&files[0]).unwrap();
        assert_eq!(track.sample_rate(), 44_100);
        assert!(
            (track.frames() as f64 / 44_100.0 - 2.0).abs() < 0.05,
            "{}",
            track.frames()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_files_are_kept() {
        let dir = std::env::temp_dir().join(format!("fades-rec-free-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.wav"), b"x").unwrap();
        assert_eq!(free_path(&dir, "a", "wav"), dir.join("a 2.wav"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
