//! The scope's rules: how much time it shows (its − and +), where its
//! trace starts (on a rising zero crossing, or on the master clock's beats
//! with BEAT on), and its automatic gain, so a quiet sound fills its
//! height as a loud one does. Pure; the samples come in a ring
//! (`analyser::History`), newest last.

/// What the scope shows, free running, shortest first (seconds).
pub const FREE_S: [f64; 6] = [0.005, 0.01, 0.02, 0.05, 0.1, 0.2];
/// What it shows with BEAT on, shortest first (beats): a sixteenth of a
/// beat to a bar.
pub const BEATS: [f64; 6] = [0.0625, 0.125, 0.25, 0.5, 1.0, 4.0];
/// The length a scope starts with (20 ms, or a quarter of a beat).
pub const DEFAULT_LENGTH: u8 = 2;

/// `length` as an index of the lengths (a value from an older or broken
/// file reads as the default).
pub fn length(length: u8) -> usize {
    let at = usize::from(length);
    if at < FREE_S.len() {
        at
    } else {
        usize::from(DEFAULT_LENGTH)
    }
}

/// The next length out (`longer`, the −) or in (the +); it stays at either
/// end.
pub fn step(now: u8, longer: bool) -> u8 {
    let at = length(now);
    let next = if longer {
        (at + 1).min(FREE_S.len() - 1)
    } else {
        at.saturating_sub(1)
    };
    u8::try_from(next).unwrap_or(DEFAULT_LENGTH)
}

/// The samples a free-running scope of `length` shows at `rate`.
pub fn free_window(length: u8, rate: f64) -> usize {
    (FREE_S[self::length(length)] * rate).round().max(1.0) as usize
}

/// Where a scope locked to the beat starts and how many samples it shows,
/// in a ring of `len` samples whose newest is on `beat_at_newest` of a
/// clock at `bpm`, at `rate`: the last whole stretch of `length` beats
/// that starts on a multiple of it (on a beat, a bar line, a sixteenth),
/// so what plays on the beat stands still. `None` without a tempo or when
/// the ring does not reach that far back.
pub fn beat_window(
    len: usize,
    beat_at_newest: f64,
    bpm: f64,
    rate: f64,
    length: u8,
) -> Option<(usize, usize)> {
    if !(bpm.is_finite() && bpm > 0.0 && rate > 0.0 && beat_at_newest.is_finite()) {
        return None;
    }
    let beats = BEATS[self::length(length)];
    let per_beat = rate * 60.0 / bpm;
    let window = (beats * per_beat).round().max(1.0) as usize;
    // The last stretch that ended before the newest sample.
    let start_beat = (beat_at_newest / beats).floor() * beats - beats;
    let back = ((beat_at_newest - start_beat) * per_beat).round() as usize;
    let start = len.checked_sub(back)?;
    (start + window <= len).then_some((start, window))
}

/// How quickly the held peak falls once the sound is quieter (seconds to
/// fall to 1/e of itself): slow, so the trace does not breathe with every
/// note.
const FALL_S: f64 = 1.5;
/// The trace's peak fills this much of the half height.
const FILL: f32 = 0.9;
/// The most it is raised: hiss stays small.
const MAX_GAIN: f32 = 64.0;
/// Below this the scope is silent, shown as it is.
const QUIET: f32 = 1e-4;

/// The scope's automatic gain: its trace's peak, held and falling slowly,
/// fills the height.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct AutoGain {
    held: f32,
}

impl AutoGain {
    /// The trace's peak this frame is `peak`, `dt_s` after the last one:
    /// the gain to draw it with.
    pub fn follow(&mut self, peak: f32, dt_s: f64) -> f32 {
        let peak = if peak.is_finite() { peak.abs() } else { 0.0 };
        let fall = (-dt_s.max(0.0) / FALL_S).exp() as f32;
        self.held = peak.max(self.held * fall);
        if self.held < QUIET {
            1.0
        } else {
            (FILL / self.held).min(MAX_GAIN)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lengths_step_and_stay_at_the_ends() {
        assert_eq!(step(2, true), 3);
        assert_eq!(step(5, true), 5);
        assert_eq!(step(0, false), 0);
        assert_eq!(step(9, false), 1, "from the default");
        assert_eq!(free_window(2, 48_000.0), 960, "20 ms");
        assert_eq!(free_window(0, 48_000.0), 240);
    }

    #[test]
    fn a_beat_locked_scope_starts_on_the_last_whole_stretch() {
        // 120 BPM at 48 kHz: a beat is 24 000 samples.
        let ring = 200_000;
        // A quarter beat (length 2): newest on beat 10.3, the last whole
        // quarter is 10.0 to 10.25.
        let (start, window) = beat_window(ring, 10.3, 120.0, 48_000.0, 2).unwrap();
        assert_eq!(window, 6_000);
        assert_eq!(ring - start, (0.3 * 24_000.0f64).round() as usize);
        // A bar (length 5): newest on beat 9, the last whole bar is 4 to 8.
        let (start, window) = beat_window(ring, 9.0, 120.0, 48_000.0, 5).unwrap();
        assert_eq!(window, 96_000);
        assert_eq!(ring - start, 5 * 24_000);
        // Newest right on a bar line: the bar before it.
        let (start, _) = beat_window(ring, 8.0, 120.0, 48_000.0, 5).unwrap();
        assert_eq!(ring - start, 4 * 24_000);
        // The same moment of the clock always starts the trace.
        let a = beat_window(ring, 10.30, 120.0, 48_000.0, 3).unwrap();
        let b = beat_window(ring, 10.45, 120.0, 48_000.0, 3).unwrap();
        assert_eq!(
            ring - a.0 + 3_600,
            ring - b.0,
            "the start stays on beat 10.0"
        );
    }

    #[test]
    fn a_beat_locked_scope_needs_a_tempo_and_the_samples() {
        assert_eq!(beat_window(1_000, 10.3, 0.0, 48_000.0, 2), None);
        assert_eq!(
            beat_window(1_000, 9.0, 120.0, 48_000.0, 5),
            None,
            "a bar is not in it"
        );
    }

    #[test]
    fn the_gain_fills_the_height_and_falls_back_slowly() {
        let mut g = AutoGain::default();
        assert_eq!(g.follow(0.0, 0.02), 1.0, "silence as it is");
        let quiet = g.follow(0.1, 0.02);
        assert!((quiet - 9.0).abs() < 1e-3, "{quiet}");
        // A loud hit: at once.
        assert!((g.follow(0.9, 0.02) - 1.0).abs() < 1e-3);
        // Quiet again: the gain rises slowly, not at once.
        let next = g.follow(0.1, 0.02);
        assert!(next < 1.1, "{next}");
        for _ in 0..500 {
            g.follow(0.1, 0.02);
        }
        assert!((g.follow(0.1, 0.02) - 9.0).abs() < 1e-2);
        // Hiss is not raised past the most.
        let mut hiss = AutoGain::default();
        assert_eq!(hiss.follow(0.001, 0.02), MAX_GAIN);
        assert_eq!(hiss.follow(f32::NAN, 0.02), MAX_GAIN, "garbage is silence");
    }
}
