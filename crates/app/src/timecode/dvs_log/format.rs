//! The DVS log's text: one line per record, and the session's header.
//! Pure functions; the logger thread (`super::writer`) calls them.

use fades_engine::timecode::log::{Record, Snapshot};
use fades_engine::timecode::policy::{Correction, Motion};
use fades_engine::timecode::watch::{self, Counts, Detail, Kind};
use fades_engine::timecode::{Format, Mode, Signal};

/// What a line needs besides its record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line<'a> {
    /// The wall clock, `HH:MM:SS.mmm`.
    pub clock: &'a str,
    /// The engine's counts at the last line of this deck, to show what
    /// changed since.
    pub xruns_before: u64,
    pub overruns_before: u64,
    /// What became of the audio clip, for a problem.
    pub clip: Option<&'a str>,
}

/// A kind's name in the log.
pub fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Skip => "SKIP",
        Kind::JumpBack => "JUMP BACK",
        Kind::NeedleDrop => "NEEDLE DROP",
        Kind::LockLost => "LOCK LOST",
        Kind::Resync => "RESYNC",
        Kind::LockBack => "LOCK BACK",
        Kind::CodeJump => "CODE JUMP",
        Kind::Weak => "WEAK SIGNAL",
        Kind::Clipped => "CLIPPING",
        Kind::Summary => "summary",
    }
}

/// A record format by its place in the decoder's list and its numbers
/// (the log names no record).
pub fn format_text(format: Option<Format>) -> String {
    let Some(format) = format else {
        return "record unknown".into();
    };
    let index = Format::ALL.iter().position(|f| *f == format).unwrap_or(0);
    let def = format.definition();
    format!("record #{index} ({} Hz, {} bits)", def.resolution, def.bits)
}

fn mode_text(mode: Mode) -> &'static str {
    match mode {
        Mode::Absolute => "absolute",
        Mode::Relative => "relative",
        Mode::Internal => "internal",
    }
}

fn signal_text(signal: Signal) -> &'static str {
    match signal {
        Signal::None => "none",
        Signal::Weak => "weak (code not verified)",
        Signal::Ok => "ok",
    }
}

fn motion_text(motion: Motion) -> String {
    match motion {
        Motion::Roll { speed } => format!("roll {speed:+.4}"),
        Motion::Synced { bend } => format!("synced, bend {bend:.4}"),
        Motion::Handle { delta_s } => format!("handled, moves {delta_s:+.4} s"),
        Motion::Free => "free".into(),
    }
}

fn correction_text(correction: Correction) -> String {
    match correction {
        Correction::None => "none".into(),
        Correction::Nudge(s) => format!("nudge {s:+.3} s"),
        Correction::Seek(s) => format!("seek to {s:.3} s"),
    }
}

fn seconds(value: Option<f64>) -> String {
    value.map_or_else(|| "-".into(), |v| format!("{v:.3} s"))
}

/// The deck's letter.
pub fn deck_letter(deck: u8) -> char {
    fades_control::deck_letter(usize::from(deck))
}

/// What happened, in a few words with its numbers.
pub fn what(kind: Kind, detail: Detail) -> String {
    match detail {
        Detail::Moved { from, to } => {
            let place = if kind == Kind::CodeJump {
                "needle"
            } else {
                "playhead"
            };
            let asked = match kind {
                Kind::NeedleDrop => ", asked by the record",
                Kind::Skip | Kind::JumpBack => ", not asked for",
                _ => "",
            };
            format!(
                "{place} {from:.3} s -> {to:.3} s ({:+.3} s{asked})",
                to - from
            )
        }
        Detail::Lock { last, now, off_s } => match now {
            None => format!("last read {}", seconds(last)),
            Some(now) => {
                let moved = last.map_or_else(String::new, |l| format!(", {:+.3} s", now - l));
                format!(
                    "needle {} after {off_s:.3} s off (last read {}{moved})",
                    seconds(Some(now)),
                    seconds(last)
                )
            }
        },
        Detail::Level { level, peak } => format!("level {level:.4}, raw peak {peak:.4}"),
        Detail::Summary { counts, peak } => {
            format!(
                "in the last second: {}; raw peak max {peak:.4}",
                counts_text(&counts)
            )
        }
    }
}

/// The counts that are not zero, or "nothing".
pub fn counts_text(counts: &Counts) -> String {
    let parts: Vec<String> = Kind::COUNTED
        .iter()
        .filter(|k| counts.get(**k) > 0)
        .map(|k| format!("{} {}", kind_name(*k).to_lowercase(), counts.get(*k)))
        .collect();
    if parts.is_empty() {
        "nothing".into()
    } else {
        parts.join(", ")
    }
}

/// The deck's state at the record.
pub fn state_text(s: &Snapshot) -> String {
    let mut flags = Vec::new();
    for (on, name) in [
        (s.rolling, "rolling"),
        (!s.rolling, "handled"),
        (s.coasting, "coasting"),
        (s.following, "following"),
        (s.synced, "synced"),
        (s.inverted, "inverted"),
    ] {
        if on {
            flags.push(name);
        }
    }
    format!(
        "playhead {}, needle {}, pitch {:+.4} {}, level {:.4}, raw peak {:.4}, quality {:.2}, \
         signal {}, bits {}, last bit {:.1} ms, {}",
        seconds(s.position_s),
        seconds(s.record_s),
        s.pitch,
        if s.forwards { "fwd" } else { "rev" },
        s.level,
        s.peak,
        s.quality,
        signal_text(s.signal),
        s.valid_bits,
        (s.since_last_bit * 1000.0).min(99_999.0),
        flags.join(" "),
    )
}

/// The deck's setup and the audio at the record.
pub fn setup_text(s: &Snapshot) -> String {
    format!(
        "{}, {}, in {}-{} {}, {} Hz, block {}",
        mode_text(s.mode),
        format_text(s.format),
        s.routing.0 + 1,
        s.routing.1 + 1,
        if s.phono { "phono" } else { "line" },
        s.sample_rate,
        s.frames,
    )
}

/// One record's line.
pub fn entry(r: &Record, line: &Line) -> String {
    let s = &r.snapshot;
    let t = r.frame as f64 / f64::from(s.sample_rate.max(1));
    let mut text = format!(
        "{} t={t:.3}s deck {} {}: {} | {} | {} | xruns {} (+{}), overruns {} (+{}) | drive {}, \
         correction {}",
        line.clock,
        deck_letter(r.deck),
        kind_name(r.kind),
        what(r.kind, r.detail),
        state_text(s),
        setup_text(s),
        s.xruns,
        s.xruns.saturating_sub(line.xruns_before),
        s.overruns,
        s.overruns.saturating_sub(line.overruns_before),
        motion_text(s.motion),
        correction_text(s.correction),
    );
    if let Some(clip) = line.clip {
        text.push_str(" | ");
        text.push_str(clip);
    }
    text
}

/// The thresholds the watch works with, for the header.
pub fn thresholds() -> String {
    format!(
        "thresholds: jump {} s beyond the asked move, asked window {} s, code jump {} s, \
         weak level {} (phono /32) for {} s, clip at {}, one entry per kind per {} s, \
         summary every {} s",
        watch::JUMP_S,
        watch::ASKED_S,
        watch::CODE_JUMP_S,
        watch::WEAK_LEVEL,
        watch::WEAK_S,
        watch::CLIP_PEAK,
        watch::MIN_GAP_S,
        watch::SUMMARY_S,
    )
}
