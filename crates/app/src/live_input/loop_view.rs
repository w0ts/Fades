//! An Overbridge deck's waveform as a loop of 1, 2, 4 or 8 bars that stands
//! still: the playhead sweeps from the bar line at the left to the right
//! edge and writes what the box plays now over what it played a loop
//! earlier. Pure: which stretches of the recording each part shows, and
//! where the master clock's beats fall in the recording.

/// Beats in a bar.
pub const BAR_BEATS: f64 = 4.0;
/// The loop's lengths, in bars, shortest first.
pub const LENGTHS: [u8; 4] = [1, 2, 4, 8];
/// The length a deck starts with.
pub const DEFAULT_BARS: u8 = 2;

/// `bars` as one of [`LENGTHS`] (a value from an older or broken file
/// reads as the default).
pub fn bars(bars: u8) -> u8 {
    if LENGTHS.contains(&bars) {
        bars
    } else {
        DEFAULT_BARS
    }
}

/// The next length out (`longer`, the − button) or in (the +): it stays
/// at either end.
pub fn step(bars_now: u8, longer: bool) -> u8 {
    let at = LENGTHS
        .iter()
        .position(|&b| b == bars(bars_now))
        .unwrap_or(1);
    let next = if longer {
        (at + 1).min(LENGTHS.len() - 1)
    } else {
        at.saturating_sub(1)
    };
    LENGTHS[next]
}

/// What the loop shows, its playhead at the recording's `head_s` (seconds
/// in the recording), on the beat `beat_at_head` of a clock at `bpm`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loop {
    /// Where the playhead stands across the width, 0 to 1.
    pub playhead: f64,
    /// The recording (seconds) the part left of the playhead shows, left
    /// to right: this pass, from the loop's first bar line to now.
    pub this_pass: (f64, f64),
    /// The part right of it: the pass before, from the playhead's place a
    /// loop ago to the loop's end.
    pub last_pass: (f64, f64),
}

/// The loop of `bars` bars at the head, or `None` without a tempo.
pub fn place(head_s: f64, beat_at_head: f64, bpm: f64, bars: u8) -> Option<Loop> {
    if !(bpm.is_finite() && bpm > 0.0 && head_s.is_finite() && beat_at_head.is_finite()) {
        return None;
    }
    let beats = BAR_BEATS * f64::from(self::bars(bars));
    let span_s = beats * 60.0 / bpm;
    let playhead = beat_at_head.rem_euclid(beats) / beats;
    let since_start = playhead * span_s;
    Some(Loop {
        playhead,
        this_pass: (head_s - since_start, head_s),
        last_pass: (head_s - span_s, head_s - since_start),
    })
}

impl Loop {
    /// The two passes as whole loops across the width, this pass's and
    /// the one before's, each from its first bar line: each drawn over the
    /// whole width and cut at the playhead, every pixel stays on the same
    /// moment of the recording from frame to frame (no shimmer as the
    /// playhead moves by parts of a pixel; the User, 2026-12-23).
    pub fn whole_passes(&self) -> [(f64, f64); 2] {
        let span = self.this_pass.1 - self.last_pass.0;
        let start = self.this_pass.0;
        [(start, start + span), (start - span, start)]
    }
}

/// A change of the clock's beat against the recording beyond this (beats)
/// is a jump (a resync, a new run, the clock moved): taken at once.
const JUMP_BEATS: f64 = 0.25;
/// Two tempos this close are the same.
const SAME_BPM: f64 = 1e-9;
/// How much of the way to the newest reading each frame goes: the
/// readings come in audio blocks, and the beat is steadier than they are.
const LEAN: f64 = 0.1;

/// Where the master clock's beats fall in a recording: the beat at the
/// recording's start, read from the clock's beat and the recording's end
/// each frame (both are "now"), steadied over frames.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct BeatClock {
    /// The beat at the recording's second 0, and the tempo it holds for.
    origin: Option<(f64, f64)>,
    /// The clock's beat last read: a clock that stands still while the
    /// box plays keeps the loop going at its tempo, so the loop stands
    /// still (the playhead hides while the box does not play).
    last_beat: Option<f64>,
}

impl BeatClock {
    /// The clock stands at `clock_beat` at `bpm` while the recording ends
    /// at `end_s`.
    pub fn follow(&mut self, clock_beat: f64, bpm: f64, end_s: f64) {
        if !(clock_beat.is_finite() && bpm.is_finite() && bpm > 0.0 && end_s.is_finite()) {
            return;
        }
        let moved = self.last_beat != Some(clock_beat);
        self.last_beat = Some(clock_beat);
        let read = clock_beat - end_s * bpm / 60.0;
        self.origin = match self.origin {
            Some((origin, held_bpm)) if (held_bpm - bpm).abs() < SAME_BPM => {
                if !moved {
                    Some((origin, held_bpm))
                } else if (read - origin).abs() > JUMP_BEATS {
                    Some((read, bpm))
                } else {
                    Some((origin + (read - origin) * LEAN, bpm))
                }
            }
            _ => Some((read, bpm)),
        };
    }

    /// The clock's beat at `at_s` in the recording, and its tempo.
    pub fn beat_at(&self, at_s: f64) -> Option<(f64, f64)> {
        self.origin
            .map(|(origin, bpm)| (origin + at_s * bpm / 60.0, bpm))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_pass_spans_the_whole_loop_from_its_first_bar_line() {
        // 4 bars at 120 bpm: 8 s; the head 3 s into this pass.
        let at = |head: f64| place(head, (head - 1.0) * 2.0, 120.0, 4).unwrap();
        let l = at(13.0);
        let [this, before] = l.whole_passes();
        assert!(
            (this.0 - 9.0).abs() < 1e-9 && (this.1 - 17.0).abs() < 1e-9,
            "{this:?}"
        );
        assert!(
            (before.0 - 1.0).abs() < 1e-9 && (before.1 - 9.0).abs() < 1e-9,
            "{before:?}"
        );
        // A moment later the same windows: the pixels stay put.
        assert_eq!(at(13.004).whole_passes(), l.whole_passes());
    }

    use super::*;

    #[test]
    fn the_lengths_step_one_two_four_and_stay_at_the_ends() {
        assert_eq!(step(1, true), 2);
        assert_eq!(step(2, true), 4);
        assert_eq!(step(4, true), 8);
        assert_eq!(step(8, true), 8);
        assert_eq!(step(8, false), 4);
        assert_eq!(step(4, false), 2);
        assert_eq!(step(1, false), 1);
        assert_eq!(
            bars(3),
            DEFAULT_BARS,
            "an unknown length reads as the default"
        );
        assert_eq!(step(0, true), 4, "from the default");
    }

    #[test]
    fn the_playhead_sweeps_the_loop_from_its_bar_line() {
        // 120 BPM: a beat is half a second, 2 bars are 4 s.
        let at = |beat: f64| place(100.0, beat, 120.0, 2).unwrap();
        assert!((at(8.0).playhead).abs() < 1e-12, "on the loop's bar line");
        assert!((at(10.0).playhead - 0.25).abs() < 1e-12);
        assert!((at(15.0).playhead - 0.875).abs() < 1e-12);
        let l = at(12.0);
        assert!((l.playhead - 0.5).abs() < 1e-12);
        // Left of it this pass: from the bar line 2 s ago to now.
        assert_eq!(l.this_pass, (98.0, 100.0));
        // Right of it the pass before: from a loop ago to the bar line.
        assert_eq!(l.last_pass, (96.0, 98.0));
        // The two meet at the loop's start and fill its length.
        assert_eq!(l.last_pass.1, l.this_pass.0);
        assert!((l.this_pass.1 - l.last_pass.0 - 4.0).abs() < 1e-12);
    }

    #[test]
    fn one_and_four_bars_are_a_quarter_and_twice_the_two() {
        let one = place(50.0, 3.0, 120.0, 1).unwrap();
        assert!((one.playhead - 0.75).abs() < 1e-12);
        assert_eq!(one.this_pass, (48.5, 50.0));
        let four = place(50.0, 3.0, 120.0, 4).unwrap();
        assert!((four.playhead - 3.0 / 16.0).abs() < 1e-12);
        assert!((four.this_pass.1 - four.last_pass.0 - 8.0).abs() < 1e-12);
        assert_eq!(
            place(50.0, -1.0, 120.0, 1).unwrap().playhead,
            0.75,
            "before beat 0"
        );
        assert_eq!(place(50.0, 3.0, 0.0, 1), None, "no tempo");
    }

    #[test]
    fn the_beat_clock_steadies_block_readings_and_takes_jumps_at_once() {
        let mut c = BeatClock::default();
        assert_eq!(c.beat_at(1.0), None);
        // 120 BPM; at 10 s in the recording the clock is on beat 100.
        c.follow(100.0, 120.0, 10.0);
        let (b, bpm) = c.beat_at(10.0).unwrap();
        assert!((b - 100.0).abs() < 1e-12 && (bpm - 120.0).abs() < SAME_BPM);
        // A reading a block off (the recording's end a block early) moves
        // it a tenth of the way.
        c.follow(102.0, 120.0, 10.99);
        let (b, _) = c.beat_at(11.0).unwrap();
        assert!((b - 102.0).abs() < 0.003, "{b}");
        // A resync half a beat away: taken at once.
        c.follow(104.5, 120.0, 12.0);
        let (b, _) = c.beat_at(12.0).unwrap();
        assert!((b - 104.5).abs() < 1e-12, "{b}");
        // A new tempo: taken at once.
        c.follow(110.0, 130.0, 14.0);
        let (b, bpm) = c.beat_at(14.0).unwrap();
        assert!((b - 110.0).abs() < 1e-12 && (bpm - 130.0).abs() < SAME_BPM);
    }

    #[test]
    fn a_clock_standing_still_keeps_the_loop_going_at_its_tempo() {
        let mut c = BeatClock::default();
        c.follow(20.0, 120.0, 5.0);
        // The box plays while the clock stays on 20 (a stopped master):
        // the loop goes on at the tempo, so the picture stands still (the
        // User, 2026-12-22: holding the playhead made the picture scroll).
        c.follow(20.0, 120.0, 6.0);
        c.follow(20.0, 120.0, 7.0);
        let (b, _) = c.beat_at(7.0).unwrap();
        assert!((b - 24.0).abs() < 1e-12, "{b}");
        let l = place(7.0, b, 120.0, 1).unwrap();
        let later = place(7.5, c.beat_at(7.5).unwrap().0, 120.0, 1).unwrap();
        assert!(
            (later.this_pass.0 - l.this_pass.0).abs() < 1e-12,
            "the bar line stays where it was"
        );
        // Garbage is ignored.
        c.follow(f64::NAN, 120.0, 8.0);
        assert!((c.beat_at(7.0).unwrap().0 - 24.0).abs() < 1e-12);
    }
}
