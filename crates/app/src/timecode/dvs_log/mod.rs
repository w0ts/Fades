//! The DVS log: what the timecode decks go through (jumps, the lock, the
//! signal), written to a file of its own per session in a `DVS` folder
//! beside the app's log, with the decks' raw input around each problem as
//! WAV files when audio clips are on. The engine notices and sends
//! (`fades_engine::timecode::log`); a thread of its own writes
//! (`writer`). Both switches take effect at once (`App::steer_dvs_log`).

pub(crate) mod clips;
pub(crate) mod format;
mod writer;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

use fades_engine::timecode::log::dvs_tap;
use fades_engine::{Command, DECKS, StreamInfo};

use super::Record;
use crate::App;
use writer::{Logger, Msg};

/// The DVS log's folder: `DVS` beside the app's log file.
pub fn folder() -> PathBuf {
    let log = crate::support::log::path();
    log.parent()
        .map_or_else(|| PathBuf::from("DVS"), |p| p.join("DVS"))
}

/// The log while the app runs.
#[derive(Default)]
pub struct LogRun {
    logger: Option<Logger>,
    /// The engine's tap: whether it sends clips; `None` without one.
    tap: Option<bool>,
    /// The log could not start for this clips setting: not tried again
    /// until the settings change.
    failed: Option<bool>,
    /// Where the files go instead of `folder()` (tests).
    pub(crate) dir: Option<PathBuf>,
}

impl std::fmt::Debug for LogRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogRun")
            .field("on", &self.logger.is_some())
            .field("tap", &self.tap)
            .finish_non_exhaustive()
    }
}

/// What the log should do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Nothing changes.
    Keep,
    /// The log ends: the tap comes off and the file closes.
    Stop,
    /// A tap goes in (clips or not); `start` opens a new file first.
    Tap { clips: bool, start: bool },
}

/// What to do, from the switches (`want`: the log on, with clips or
/// not), whether there is an engine, what runs, and a failed start.
pub fn step(
    want: Option<bool>,
    engine: bool,
    running: bool,
    tap: Option<bool>,
    failed: Option<bool>,
) -> Step {
    match want {
        None if running || tap.is_some() => Step::Stop,
        None => Step::Keep,
        Some(clips) if failed == Some(clips) || !engine || tap == Some(clips) => Step::Keep,
        Some(clips) => Step::Tap {
            clips,
            start: !running,
        },
    }
}

impl LogRun {
    /// The engine was replaced: its tap went with it.
    pub fn forget(&mut self) {
        self.tap = None;
    }

    /// Ends the log and waits until its files are written (tests).
    #[cfg(test)]
    pub(crate) fn finish(&mut self) {
        self.tap = None;
        if let Some(logger) = self.logger.take() {
            logger.finish();
        }
    }
}

impl App {
    /// Each frame: the log and its tap as the settings want them.
    pub(crate) fn steer_dvs_log(&mut self) {
        let want = self.settings.dvs_log.then_some(self.settings.dvs_clips);
        let run = &self.timecode.log;
        if want != run.failed {
            self.timecode.log.failed = None;
        }
        let run = &self.timecode.log;
        let info = self.engine.as_ref().ok().map(fades_engine::Engine::info);
        match step(
            want,
            info.is_some(),
            run.logger.is_some(),
            run.tap,
            run.failed,
        ) {
            Step::Keep => {}
            Step::Stop => {
                if self.timecode.log.tap.take().is_some() {
                    self.outbox.push(Command::DvsLog(None));
                }
                self.timecode.log.logger = None;
            }
            Step::Tap { clips, start } => {
                let Some(info) = info.cloned() else {
                    return;
                };
                let lines = self.dvs_context(&info);
                if start && !self.start_dvs_log(clips, &lines) {
                    return;
                }
                let (tap, feed) = dvs_tap(info.sample_rate, clips);
                if let Some(logger) = &self.timecode.log.logger {
                    logger.send(Msg::Feed {
                        feed,
                        rate: info.sample_rate,
                        lines: if start { Vec::new() } else { lines },
                    });
                }
                self.outbox.push(Command::DvsLog(Some(tap)));
                self.timecode.log.tap = Some(clips);
            }
        }
    }

    /// Opens a new session's file with `lines` as its header.
    fn start_dvs_log(&mut self, clips: bool, lines: &[String]) -> bool {
        let dir = self.timecode.log.dir.clone().unwrap_or_else(folder);
        let session = session_name();
        let mut header = vec![
            format!("Fades DVS log, version {}", crate::support::version()),
            format!(
                "started {} {}",
                fades_library::clock::LocalTime::now().date_text(),
                writer::clock()
            ),
        ];
        header.extend_from_slice(lines);
        header.push(format::thresholds());
        match Logger::start(&dir, &session, &header) {
            Ok(logger) => {
                self.timecode.log.logger = Some(logger);
                true
            }
            Err(e) => {
                log::error!("DVS log: cannot start in {}: {e}", dir.display());
                crate::toast::error(format!("Cannot start the DVS log: {e}"));
                self.timecode.log.failed = Some(clips);
                false
            }
        }
    }

    /// The audio and every DVS deck's settings, for the log.
    fn dvs_context(&self, info: &StreamInfo) -> Vec<String> {
        let mut lines = vec![format!(
            "audio: device \"{}\", {} Hz, buffer {}, {} outputs, {} inputs",
            info.device,
            info.sample_rate,
            info.buffer_frames
                .map_or_else(|| "default".into(), |f| format!("{f} frames")),
            info.channels,
            info.inputs,
        )];
        let tc = &self.settings.timecode;
        lines.push(format!(
            "timecode: needle drop {:?}, needle lifted {:?}, tuning {:?}",
            tc.needle_drop,
            tc.lost,
            tc.tuning.engine()
        ));
        for d in 0..DECKS {
            if self.deck_type(d) != crate::status::DeckType::Timecode {
                continue;
            }
            let deck = &tc.decks[d];
            let routing = self.settings.input_routing.decks[d];
            let engine = fades_engine::timecode::DeckTimecode {
                correction: tc.calibrations.get(routing),
                tuning: tc.tuning.engine(),
                ..deck.engine(tc.needle_drop, tc.lost)
            };
            lines.push(format!(
                "deck {}: input {}, {}, {} rpm, {}, polarity {}, {engine:?}",
                fades_control::deck_letter(d),
                routing.map_or_else(|| "none".into(), |(l, r)| format!("{}-{}", l + 1, r + 1)),
                record_text(deck.record(), deck),
                if deck.rpm_45 { 45 } else { 33 },
                if deck.phono { "phono" } else { "line" },
                deck.invert
                    .map_or("detected", |i| if i { "inverted" } else { "normal" }),
            ));
        }
        lines
    }

    /// Shows the DVS log's folder in the file manager (made first, so
    /// there is one to show).
    pub(crate) fn show_dvs_log_folder(&self) {
        let dir = self.timecode.log.dir.clone().unwrap_or_else(folder);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log::error!("cannot make {}: {e}", dir.display());
            crate::toast::error(format!("Cannot open the DVS log folder: {e}"));
            return;
        }
        crate::browser::reveal(&dir.to_string_lossy());
    }
}

/// The record a deck reads, as the log names it (by number).
fn record_text(record: Record, deck: &super::DeckTimecode) -> String {
    match record {
        Record::Format(f) => format::format_text(Some(f)),
        Record::Detect => format!(
            "detected ({})",
            format::format_text(fades_engine::timecode::Format::from_name(&deck.detected))
        ),
        Record::Unknown => "record unknown".into(),
    }
}

/// A session's name: `dvs_` and the date and time it started.
fn session_name() -> String {
    let now = fades_library::clock::LocalTime::now();
    let s = now.seconds;
    format!(
        "dvs_{}-{:02}-{:02}_{:02}-{:02}-{:02}",
        now.year,
        now.month,
        now.day,
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}
