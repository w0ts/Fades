//! The set recorder's thread: empties a capture's rings every few
//! milliseconds, so they never fill, and appends what it stamps to the
//! recording's part file (`codec` records), flushed every few seconds: a
//! crash loses those seconds at most.

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::codec::{self, MoveWriter};
use super::{Capture, CaptureError, Checkpoint, Stamped};
use crate::CommandSender;

/// How often the thread empties the rings: the tap holds many seconds of
/// the busiest controls at this pace.
const PACE: Duration = Duration::from_millis(10);
/// How often what was written reaches the disk.
const FLUSH_EVERY: Duration = Duration::from_secs(2);
/// How long a stop waits for the audio thread to take the journal off
/// (a stream gone stops the callbacks: the moves stamped before are kept).
const STOP_WAIT: Duration = Duration::from_secs(2);

/// Where a recording's records go: the part file, or memory in tests.
pub type Sink = Box<dyn Write + Send>;

/// What a recording did, once stopped.
#[derive(Debug, Default)]
pub struct Recorded {
    /// Moves written.
    pub moves: u64,
    /// The frames the recording ran.
    pub frames: u64,
    pub rate: Option<u32>,
    /// The renderer's frame the recording started at.
    pub start: Option<u64>,
    /// Moves or counts lost to a full ring: the recording misses some.
    pub dropped: u64,
    /// The stop was not seen by the audio thread in time (no stream):
    /// the last moves may be missing.
    pub cut_short: bool,
    /// Writing failed: what the system said (the part file holds what
    /// went before).
    pub write_error: Option<String>,
}

/// A running recording.
#[derive(Debug)]
pub struct Recorder {
    sender: CommandSender,
    stop: Arc<AtomicBool>,
    /// Records the app adds (a track's description), written in turn.
    side: mpsc::Sender<(u64, Vec<u8>)>,
    frames: Arc<AtomicU64>,
    thread: Option<JoinHandle<Recorded>>,
}

/// Writes records to the sink, remembering the first failure.
struct Writer {
    sink: Sink,
    buffer: Vec<u8>,
    moves: MoveWriter,
    outside: MoveWriter,
    written: u64,
    error: Option<String>,
    flushed: Instant,
}

impl Writer {
    fn moves(&mut self, moves: &[Stamped]) {
        for m in moves {
            self.moves.put(&mut self.buffer, m);
        }
        self.written += moves.len() as u64;
    }

    fn outside(&mut self, moves: &[Stamped]) {
        for m in moves {
            self.outside.put_as(&mut self.buffer, codec::OUTSIDE, m);
        }
        self.written += moves.len() as u64;
    }

    fn checkpoints(&mut self, checkpoints: &[Checkpoint]) {
        for c in checkpoints {
            codec::put_checkpoint(&mut self.buffer, c);
        }
    }

    fn write_out(&mut self, flush: bool) {
        if self.error.is_none()
            && !self.buffer.is_empty()
            && let Err(e) = self.sink.write_all(&self.buffer)
        {
            log::warn!("set recorder: cannot write: {e}");
            self.error = Some(e.to_string());
        }
        self.buffer.clear();
        if flush && self.error.is_none() {
            if let Err(e) = self.sink.flush() {
                log::warn!("set recorder: cannot flush: {e}");
                self.error = Some(e.to_string());
            }
            self.flushed = Instant::now();
        }
    }
}

impl Recorder {
    /// Starts capturing what goes through `sender`, on a thread of its own
    /// that writes to `sink` (which may already hold the set's header and
    /// its state at the start). The noise starts again from `seed` with
    /// the recording's first move.
    ///
    /// # Errors
    /// The queue is full, a capture already runs, or the thread cannot
    /// start.
    pub fn start(sender: &CommandSender, sink: Sink, seed: u32) -> Result<Self, CaptureError> {
        Self::start_with(sender, sink, Some(crate::Command::Reseed(seed)))
    }

    /// [`Recorder::start`], `first` its first move (none for an overdub:
    /// the noise goes on as the set's playback has it).
    ///
    /// # Errors
    /// The queue is full, a capture already runs, or the thread cannot
    /// start.
    pub fn start_with(
        sender: &CommandSender,
        sink: Sink,
        first: Option<crate::Command>,
    ) -> Result<Self, CaptureError> {
        let capture = Capture::start_with(sender, first)?;
        Self::with_capture(sender, capture, sink)
    }

    /// Records a capture already started on `sender` (`Capture::start_with`)
    /// to `sink`: what the capture gathered meanwhile is written first.
    ///
    /// # Errors
    /// The thread cannot start (the capture is closed then).
    pub fn with_capture(
        sender: &CommandSender,
        capture: Capture,
        sink: Sink,
    ) -> Result<Self, CaptureError> {
        let stop = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(AtomicU64::new(0));
        let (side, side_rx) = mpsc::channel();
        let writer = Writer {
            sink,
            buffer: Vec::new(),
            moves: MoveWriter::default(),
            outside: MoveWriter::default(),
            written: 0,
            error: None,
            flushed: Instant::now(),
        };
        let flag = Arc::clone(&stop);
        let seen = Arc::clone(&frames);
        let spawned = std::thread::Builder::new()
            .name("set recorder".into())
            .spawn(move || gather(capture, writer, &side_rx, &flag, &seen));
        match spawned {
            Ok(thread) => Ok(Self {
                sender: sender.clone(),
                stop,
                side,
                frames,
                thread: Some(thread),
            }),
            Err(e) => {
                log::warn!("set recorder: the thread cannot start: {e}");
                if let Err(e) = Capture::close(sender) {
                    log::warn!("set recorder: not closed: {e}");
                }
                Err(CaptureError::NoThread)
            }
        }
    }

    /// Adds a record of the app's own (`codec::TRACK`...) to the file.
    pub fn side(&self, tag: u64, payload: Vec<u8>) {
        drop(self.side.send((tag, payload)));
    }

    /// The frame of the last move or checkpoint stamped: how long the
    /// recording runs, in frames.
    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    /// Asks the recording to stop: no command after this one is recorded;
    /// the thread ends once the audio thread took the journal off (or
    /// after a wait, with no stream), see [`Recorder::finished`].
    ///
    /// # Errors
    /// The queue is full: the recording goes on, try again.
    pub fn request_stop(&mut self) -> Result<(), CaptureError> {
        if self.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        Capture::close(&self.sender)?;
        self.stop.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Whether a stop was asked for.
    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Whether the stop asked for went through and the file is complete.
    pub fn finished(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
            && self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Waits for the thread and returns what the recording did; the sink
    /// is flushed and closed. Call after a stop was asked for.
    pub fn join(mut self) -> Recorded {
        let Some(thread) = self.thread.take() else {
            return Recorded::default();
        };
        thread.join().unwrap_or_else(|_| {
            log::warn!("set recorder: the thread panicked");
            Recorded::default()
        })
    }

    /// Stops the recording and waits for it (`request_stop`, `join`).
    ///
    /// # Errors
    /// The queue is full: the recording goes on, try again.
    pub fn stop(mut self) -> Result<Recorded, (Self, CaptureError)> {
        if let Err(e) = self.request_stop() {
            return Err((self, e));
        }
        Ok(self.join())
    }
}

impl Drop for Recorder {
    /// A recording dropped without a stop closes its tap (best effort) and
    /// lets its thread end (it flushes what it has).
    fn drop(&mut self) {
        if self.thread.is_some() && !self.stop.load(Ordering::Relaxed) {
            if let Err(e) = Capture::close(&self.sender) {
                log::warn!("set recorder: not closed on drop: {e}");
            }
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}

/// One pass: what the rings hold goes to the file.
fn pass(
    capture: &mut Capture,
    writer: &mut Writer,
    side: &mpsc::Receiver<(u64, Vec<u8>)>,
    seen: &AtomicU64,
    moves: &mut Vec<Stamped>,
    outside: &mut Vec<Stamped>,
    marks: &mut Vec<Checkpoint>,
) {
    while let Ok((tag, payload)) = side.try_recv() {
        codec::put_record(&mut writer.buffer, tag, &payload);
    }
    capture.drain(moves);
    capture.drain_checkpoints(marks);
    capture.drain_outside(outside);
    let last = moves
        .last()
        .map(|m| m.frame)
        .into_iter()
        .chain(marks.last().map(|c| c.frame))
        .max();
    seen.fetch_max(last.unwrap_or(0).max(capture.length()), Ordering::Relaxed);
    writer.moves(moves);
    writer.outside(outside);
    writer.checkpoints(marks);
    moves.clear();
    outside.clear();
    marks.clear();
    let flush = writer.flushed.elapsed() >= FLUSH_EVERY;
    writer.write_out(flush);
}

fn gather(
    mut capture: Capture,
    mut writer: Writer,
    side: &mpsc::Receiver<(u64, Vec<u8>)>,
    stop: &AtomicBool,
    seen: &AtomicU64,
) -> Recorded {
    let (mut moves, mut outside, mut marks) = (Vec::new(), Vec::new(), Vec::new());
    while !stop.load(Ordering::Relaxed) {
        pass(
            &mut capture,
            &mut writer,
            side,
            seen,
            &mut moves,
            &mut outside,
            &mut marks,
        );
        std::thread::sleep(PACE);
    }
    let waited = Instant::now();
    let mut cut_short = false;
    loop {
        pass(
            &mut capture,
            &mut writer,
            side,
            seen,
            &mut moves,
            &mut outside,
            &mut marks,
        );
        if capture.finished() {
            break;
        }
        if waited.elapsed() > STOP_WAIT {
            log::warn!("set recorder: the audio thread did not take the stop in time");
            cut_short = true;
            break;
        }
        std::thread::sleep(PACE);
    }
    writer.write_out(true);
    Recorded {
        moves: writer.written,
        frames: seen.load(Ordering::Relaxed),
        rate: capture.rate(),
        start: capture.start_frame(),
        dropped: capture.dropped(),
        cut_short,
        write_error: writer.error,
    }
}
