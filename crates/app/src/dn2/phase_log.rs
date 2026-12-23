//! The phase line of an Overbridge deck: every `EVERY` while its box plays,
//! where the box was last told it is against the master clock, what the
//! box's stream reports back (round trip, late starts) and how full the
//! ring is, with the clock's corrections since the last line. One short,
//! grep-able line: `Overbridge phase: …`.

use std::time::{Duration, Instant};

use fades_engine::dn2_watch::Dn2Counts;

use super::watch_log::{RING_RATE, Seen, master_words};

/// How often the line is written while the box plays.
pub const EVERY: Duration = Duration::from_secs(2);

/// Milliseconds of `beats` quarter notes at `bpm`.
fn beats_ms(beats: f64, bpm: f64) -> f64 {
    if bpm > 0.0 && bpm.is_finite() {
        beats * 60_000.0 / bpm
    } else {
        f64::NAN
    }
}

/// The line for `now`; `before` = the counts at the last line (the nudges
/// and bar steps since).
pub fn line(before: &Dn2Counts, now: &Seen) -> String {
    let n = &now.counts;
    let p = &n.phase;
    // the box's beat as told, back in the clock's beats, minus the clock's
    let off = beats_ms(p.told_beat + p.carried - p.clock_beat, p.bpm);
    let (rt, how, playing, late) = now.report.map_or((f64::NAN, "none", "?", 0), |r| {
        (
            f64::from(r.round_trip) / RING_RATE * 1000.0,
            if r.measured { "measured" } else { "estimated" },
            if r.playing { "yes" } else { "no" },
            r.late_starts,
        )
    });
    format!(
        "Overbridge phase: clock {:.3} told {:.3} (carried {:+.0}) off {:+.2} ms, {:.2} BPM, run {}, master {}; box playing {playing}, round trip {rt:.1} ms ({how}), late starts {late}; ring {:.1} ms; nudges +{} (last {:+.4} beats), bar steps +{}, resyncs {}, new runs {}",
        p.clock_beat,
        p.told_beat,
        p.carried,
        off,
        p.bpm,
        p.run,
        master_words(p.master),
        p.fill_frames as f64 / RING_RATE * 1000.0,
        n.nudges.saturating_sub(before.nudges),
        n.last_nudge,
        n.bar_steps.saturating_sub(before.bar_steps),
        n.resyncs,
        n.new_runs,
    )
}

/// When the next line is due, and the counts at the last one.
#[derive(Debug, Default)]
pub struct PhaseLog {
    next: Option<Instant>,
    last: Dn2Counts,
}

impl PhaseLog {
    /// The line at `now`, when one is due: the deck plays and told blocks
    /// since the last look, and `EVERY` has passed.
    pub fn look(&mut self, now: Instant, seen: &Seen) -> Option<String> {
        let p = &seen.counts.phase;
        let plays = p.playing && p.blocks > self.last.phase.blocks;
        if !plays {
            self.next = None;
            self.last = seen.counts;
            return None;
        }
        if self.next.is_some_and(|n| now < n) {
            return None;
        }
        self.next = Some(now + EVERY);
        let line = line(&self.last, seen);
        self.last = seen.counts;
        Some(line)
    }

    /// A new deck: its counts start at 0.
    #[cfg(any(target_os = "macos", windows))]
    pub fn new_deck(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_dn2::follow::Report;
    use fades_engine::dn2_watch::Phase;

    fn seen(blocks: u64, nudges: u64) -> Seen {
        Seen {
            counts: Dn2Counts {
                nudges,
                last_nudge: 0.002,
                new_runs: 2,
                resyncs: 1,
                phase: Phase {
                    clock_beat: 132.25,
                    told_beat: 116.25,
                    carried: 16.0,
                    bpm: 120.0,
                    run: 7,
                    fill_frames: 1_920,
                    master: Some(0),
                    blocks,
                    playing: true,
                },
                ..Dn2Counts::default()
            },
            report: Some(Report {
                allowed: true,
                round_trip: 1_066,
                measured: false,
                playing: true,
                late_starts: 0,
            }),
            starts: Some(1),
        }
    }

    #[test]
    fn the_phase_line_says_where_the_box_was_told_it_is() {
        let text = line(&Dn2Counts::default(), &seen(10, 3));
        assert_eq!(
            text,
            "Overbridge phase: clock 132.250 told 116.250 (carried +16) off +0.00 ms, 120.00 BPM, run 7, master deck A; box playing yes, round trip 22.2 ms (estimated), late starts 0; ring 40.0 ms; nudges +3 (last +0.0020 beats), bar steps +0, resyncs 1, new runs 2"
        );
    }

    #[test]
    fn it_writes_every_two_seconds_while_the_deck_plays_and_counts_since_the_last() {
        let mut log = PhaseLog::default();
        let t = Instant::now();
        assert!(log.look(t, &seen(10, 3)).is_some());
        assert_eq!(log.look(t + Duration::from_secs(1), &seen(20, 4)), None);
        let two = log.look(t + EVERY, &seen(30, 5)).unwrap();
        assert!(two.contains("nudges +2 "), "{two}");
        // no block told since: the deck stopped (or the output stands)
        assert_eq!(log.look(t + 2 * EVERY, &seen(30, 5)), None);
        let mut stopped = seen(40, 5);
        stopped.counts.phase.playing = false;
        assert_eq!(log.look(t + 3 * EVERY, &stopped), None);
    }
}
