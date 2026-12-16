//! The DVS log's thread: it empties the engine's rings about every 50 ms,
//! writes the lines and, with clips on, the WAV files beside them.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use fades_engine::DECKS;
use fades_engine::timecode::log::{DvsFeed, Record};

use super::clips::{Clips, wav};
use super::format::{self, Line};

/// How often the thread empties the rings.
const POLL: Duration = Duration::from_millis(50);

/// What the app sends the thread.
pub(super) enum Msg {
    /// A new tap's feed (the engine at `rate`), and lines to write first.
    Feed {
        feed: DvsFeed,
        rate: u32,
        lines: Vec<String>,
    },
}

/// The thread, while the log is on. Dropped, the thread writes what is
/// left and ends.
pub(super) struct Logger {
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
}

impl Logger {
    /// Opens `<dir>/<session>.log` with `header`, and starts the thread.
    pub(super) fn start(dir: &Path, session: &str, header: &[String]) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!("{session}.log"));
        let mut file = BufWriter::new(File::create(&path)?);
        for line in header {
            writeln!(file, "{line}")?;
        }
        file.flush()?;
        let (tx, rx) = channel();
        let writer = Writer {
            file,
            dir: dir.to_path_buf(),
            session: session.to_owned(),
            clips: Clips::new(DECKS, 48_000),
            clips_on: false,
            seen: Seen::default(),
            failed: false,
            buf: Vec::new(),
        };
        let thread = std::thread::Builder::new()
            .name("dvs log".into())
            .spawn(move || writer.run(&rx))?;
        log::info!("DVS log: writing {}", path.display());
        Ok(Self {
            tx,
            thread: Some(thread),
        })
    }

    pub(super) fn send(&self, msg: Msg) {
        if self.tx.send(msg).is_err() {
            log::error!("DVS log: its thread stopped");
        }
    }

    /// Ends the thread and waits for it (its files are complete then).
    #[cfg(test)]
    pub(super) fn finish(mut self) {
        let thread = self.thread.take();
        drop(self);
        if let Some(thread) = thread
            && thread.join().is_err()
        {
            log::error!("DVS log: its thread panicked");
        }
    }
}

impl Drop for Logger {
    fn drop(&mut self) {
        // The sender goes with `self`: the thread sees it and ends on its
        // own, without the interface waiting for it.
        let _ = self.thread.take();
    }
}

/// What the lines before saw, per deck.
#[derive(Debug, Default)]
struct Seen {
    xruns: [u64; DECKS],
    overruns: [u64; DECKS],
    dropped: u64,
    clip_dropped: [u64; DECKS],
}

struct Writer {
    file: BufWriter<File>,
    dir: PathBuf,
    session: String,
    clips: Clips,
    clips_on: bool,
    seen: Seen,
    /// A write failed (said once in the app's log).
    failed: bool,
    buf: Vec<f32>,
}

impl Writer {
    fn run(mut self, rx: &Receiver<Msg>) {
        let mut feed: Option<DvsFeed> = None;
        loop {
            match rx.recv_timeout(POLL) {
                Ok(Msg::Feed {
                    feed: new,
                    rate,
                    lines,
                }) => {
                    if let Some(mut old) = feed.take() {
                        self.drain(&mut old);
                    }
                    for clip in self.clips.restart(rate) {
                        self.write_clip(&clip);
                    }
                    self.seen = Seen::default();
                    self.clips_on = new.clips.is_some();
                    for line in lines {
                        self.line(&line);
                    }
                    feed = Some(new);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if let Some(f) = feed.as_mut() {
                self.drain(f);
            }
            self.flush();
        }
        if let Some(mut f) = feed {
            self.drain(&mut f);
        }
        for clip in self.clips.flush() {
            self.write_clip(&clip);
        }
        self.line(&format!("{} log closed", clock()));
        self.flush();
    }

    fn drain(&mut self, feed: &mut DvsFeed) {
        if let Some(rings) = feed.clips.as_mut() {
            for (d, ring) in rings.iter_mut().enumerate() {
                self.buf.clear();
                ring.drain(&mut self.buf);
                self.clips.push(d, &self.buf);
            }
        }
        while let Ok(record) = feed.events.pop() {
            self.record(&record);
        }
        for clip in self.clips.ready() {
            self.write_clip(&clip);
        }
    }

    fn record(&mut self, r: &Record) {
        let clock = clock();
        let d = usize::from(r.deck).min(DECKS - 1);
        if r.dropped > self.seen.dropped {
            let n = r.dropped - self.seen.dropped;
            self.line(&format!(
                "{clock} {n} log entries dropped (the engine's ring was full)"
            ));
            self.seen.dropped = r.dropped;
        }
        if r.clip_dropped > self.seen.clip_dropped[d] {
            let n = r.clip_dropped - self.seen.clip_dropped[d];
            self.line(&format!(
                "{clock} deck {}: {n} frames of input missing from the clips (ring full)",
                format::deck_letter(r.deck)
            ));
            self.seen.clip_dropped[d] = r.clip_dropped;
        }
        let note = (self.clips_on && r.kind.wants_clip()).then(|| {
            let name = clip_name(&self.session, r.deck);
            self.clips.event(d, r.clip_frames, || name).text()
        });
        let text = format::entry(
            r,
            &Line {
                clock: &clock,
                xruns_before: self.seen.xruns[d],
                overruns_before: self.seen.overruns[d],
                clip: note.as_deref(),
            },
        );
        self.seen.xruns[d] = r.snapshot.xruns;
        self.seen.overruns[d] = r.snapshot.overruns;
        self.line(&text);
    }

    fn write_clip(&mut self, clip: &super::clips::Clip) {
        let path = self.dir.join(&clip.name);
        if let Err(e) = std::fs::write(&path, wav(clip)) {
            log::error!("DVS log: cannot write {}: {e}", path.display());
        }
    }

    fn line(&mut self, text: &str) {
        if writeln!(self.file, "{text}").is_err() {
            self.fail();
        }
    }

    fn flush(&mut self) {
        if self.file.flush().is_err() {
            self.fail();
        }
    }

    fn fail(&mut self) {
        if !std::mem::replace(&mut self.failed, true) {
            log::error!(
                "DVS log: cannot write to its file in {}",
                self.dir.display()
            );
        }
    }
}

/// The wall clock, `HH:MM:SS.mmm`.
pub(super) fn clock() -> String {
    let now = fades_library::clock::LocalTime::now();
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_millis());
    let s = now.seconds;
    format!("{:02}:{:02}:{:02}.{ms:03}", s / 3600, s / 60 % 60, s % 60)
}

/// A clip's file name: the session's, the deck and the wall clock.
fn clip_name(session: &str, deck: u8) -> String {
    let s = fades_library::clock::LocalTime::now().seconds;
    format!(
        "{session}_deck-{}_{:02}-{:02}-{:02}.wav",
        format::deck_letter(deck),
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}
