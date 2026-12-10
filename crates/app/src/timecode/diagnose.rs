//! What the record detection saw, for finding out why it named a record:
//! one log line per detection with every format's reading, and the last
//! seconds of the input it heard written to a WAV next to the log. Runs on
//! the timecode worker thread, never on the audio thread; best effort.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fades_engine::timecode::{Candidate, Detection, Format};

/// Seconds of input kept for the WAV.
const KEEP_S: usize = 4;
/// The same record named again is logged (and written) at most this often.
const REPEAT: Duration = Duration::from_secs(2);

/// The input one deck's detection heard lately, and what it last said.
#[derive(Debug, Default)]
pub(super) struct Recent {
    /// Interleaved stereo frames, oldest first.
    frames: VecDeque<f32>,
    last: Option<((Format, bool), Instant)>,
}

impl Recent {
    /// Keeps the newest `KEEP_S` seconds at `rate`.
    pub(super) fn push(&mut self, frames: &[f32], rate: u32) {
        let keep = 2 * KEEP_S * rate as usize;
        self.frames.extend(frames.iter().copied());
        let extra = self.frames.len().saturating_sub(keep);
        self.frames.drain(..extra);
    }

    /// A detection: whether it is worth a line and a WAV now (a new
    /// record, or the same one after `REPEAT`).
    pub(super) fn worth_noting(&mut self, detection: &Detection, now: Instant) -> bool {
        let named = (detection.format, detection.rpm_45);
        let noted = match self.last {
            Some((last, at)) => last != named || now.duration_since(at) >= REPEAT,
            None => true,
        };
        if noted {
            self.last = Some((named, now));
        }
        noted
    }

    pub(super) fn forget(&mut self) {
        self.frames.clear();
    }
}

/// The line logged for a detection on deck `deck` (0-based) reading the
/// input pair `routing` (0-based channels).
pub(super) fn detection_line(
    deck: usize,
    detection: &Detection,
    routing: Option<(u16, u16)>,
    candidates: &[Candidate],
) -> String {
    let def = detection.format.definition();
    let input = routing.map_or_else(
        || "none".to_owned(),
        |(l, r)| format!("IN {}-{}", l + 1, r + 1),
    );
    let needle = candidates
        .iter()
        .find(|c| c.format == detection.format)
        .and_then(|c| c.cycle)
        .map_or_else(
            || "unknown".to_owned(),
            |cycle| {
                format!(
                    "cycle {cycle} ({:.2} s of code)",
                    f64::from(cycle) / f64::from(def.resolution)
                )
            },
        );
    let each: Vec<String> = candidates.iter().map(candidate_text).collect();
    format!(
        "deck {}: detection named {} at {} rpm: pitch {:.4} (of 33 rpm), polarity {}, input {input}, \
         needle {needle}; formats: {}",
        deck + 1,
        def.name,
        if detection.rpm_45 { 45 } else { 33 },
        detection.pitch,
        if detection.inverted {
            "inverted"
        } else {
            "as wired"
        },
        each.join("; ")
    )
}

fn candidate_text(c: &Candidate) -> String {
    format!(
        "{} run {} bits {} {} pitch {:.4}{}",
        c.format.definition().name,
        c.run,
        c.valid_bits,
        c.cycle
            .map_or_else(|| "no position".to_owned(), |p| format!("at {p}")),
        c.pitch,
        if c.inverted { " inverted" } else { "" }
    )
}

/// Where deck `deck`'s (0-based) detection input goes: beside the log.
pub(super) fn wav_path(deck: usize) -> PathBuf {
    crate::support::log::path().with_file_name(format!("timecode-detect-deck{}.wav", deck + 1))
}

/// Writes the input kept in `recent` as a 16-bit stereo WAV at `rate`.
/// Errors are logged, not returned: the detection goes on regardless.
pub(super) fn write_wav(path: &Path, recent: &Recent, rate: u32) {
    // Tests never write into the User's data folder.
    if cfg!(test) {
        return;
    }
    let written = (|| {
        let mut wav =
            crate::recorder::wav::WavWriter::create(path, crate::recorder::wav::Pcm::Pcm16, rate)?;
        let (a, b) = recent.frames.as_slices();
        wav.write(a, 1.0)?;
        wav.write(b, 1.0)?;
        wav.finish()
    })();
    if let Err(e) = written {
        log::warn!("cannot write {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(format: Format, run: u32, cycle: Option<u32>) -> Candidate {
        Candidate {
            format,
            run,
            valid_bits: if cycle.is_some() { 200 } else { 3 },
            cycle,
            pitch: 1.4502,
            inverted: format == Format::TraktorB,
        }
    }

    #[test]
    fn a_detection_line_names_the_record_the_input_and_every_format_s_reading() {
        let detection = Detection {
            format: Format::TraktorB,
            rpm_45: true,
            inverted: true,
            pitch: 1.4502,
        };
        let candidates = [
            candidate(Format::TraktorA, 0, None),
            candidate(Format::TraktorB, 10, Some(46_000)),
        ];
        let line = detection_line(0, &detection, Some((2, 3)), &candidates);
        assert_eq!(
            line,
            "deck 1: detection named traktor_b at 45 rpm: pitch 1.4502 (of 33 rpm), polarity inverted, \
             input IN 3-4, needle cycle 46000 (23.00 s of code); formats: \
             traktor_a run 0 bits 3 no position pitch 1.4502; \
             traktor_b run 10 bits 200 at 46000 pitch 1.4502 inverted"
        );
        let unrouted = detection_line(3, &detection, None, &[]);
        assert!(
            unrouted.starts_with("deck 4: ") && unrouted.contains("input none, needle unknown")
        );
    }

    #[test]
    fn the_same_record_is_noted_again_only_after_a_while_and_a_new_one_at_once() {
        let a = Detection {
            format: Format::TraktorA,
            rpm_45: true,
            inverted: false,
            pitch: 1.45,
        };
        let b = Detection {
            format: Format::TraktorB,
            ..a
        };
        let mut recent = Recent::default();
        let t = Instant::now();
        assert!(recent.worth_noting(&a, t));
        assert!(!recent.worth_noting(&a, t + Duration::from_millis(500)));
        assert!(
            recent.worth_noting(&b, t + Duration::from_millis(600)),
            "a new record"
        );
        assert!(recent.worth_noting(&b, t + Duration::from_secs(3)));
    }

    #[test]
    fn the_last_seconds_are_kept() {
        let mut recent = Recent::default();
        recent.push(&[0.5; 2 * 10], 1);
        recent.push(&[0.1, 0.2], 1);
        assert_eq!(recent.frames.len(), 2 * KEEP_S);
        assert_eq!(recent.frames.back(), Some(&0.2));
    }
}
