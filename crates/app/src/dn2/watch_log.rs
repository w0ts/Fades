//! The log lines of an Overbridge deck's counters (`Dn2Watch`) and of what
//! the box's stream reports back (`Report`): one line for each thing that
//! changed since the last look, none when nothing did. The session looks
//! at most once a second.

use std::time::{Duration, Instant};

use fades_dn2::follow::Report;
use fades_engine::dn2_watch::Dn2Counts;
use fades_engine::{ClockCause, DECKS};

/// How often the session looks.
pub const EVERY: Duration = Duration::from_secs(1);
/// The ring's rate.
const RING_RATE: f64 = 48_000.0;

/// One look: the deck's counts, the stream's report and how many times
/// dn2d started the box's stream (`None`: not known).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Seen {
    pub counts: Dn2Counts,
    pub report: Option<Report>,
    pub starts: Option<u32>,
}

/// A log line and whether it is a warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub warn: bool,
    pub text: String,
}

fn ms(frames: u64, rate: f64) -> f64 {
    frames as f64 / rate * 1000.0
}

fn grew(now: u64, before: u64) -> Option<u64> {
    (now > before).then(|| now - before)
}

/// What changed from `before` to `now`; `out_rate`: the output's rate (the
/// silent frames are the output's).
pub fn lines(before: &Seen, now: &Seen, out_rate: f64) -> Vec<Line> {
    let mut out = Vec::new();
    let mut warn = |text: String| out.push(Line { warn: true, text });
    let (b, n) = (&before.counts, &now.counts);
    if let Some(d) = grew(n.underruns, b.underruns) {
        warn(format!(
            "Overbridge: the box's ring ran dry {d}x (total {}): the deck primes again",
            n.underruns
        ));
    }
    if let Some(d) = grew(n.silent_frames, b.silent_frames) {
        warn(format!(
            "Overbridge: the deck played {:.0} ms silent while priming",
            ms(d, out_rate)
        ));
    }
    if let Some(d) = grew(n.backlogs, b.backlogs) {
        let frames = n.trimmed_frames.saturating_sub(b.trimmed_frames);
        warn(format!(
            "Overbridge: a backlog was dropped {d}x (total {}): the sound jumped {:.0} ms ahead",
            n.backlogs,
            ms(frames, RING_RATE)
        ));
    }
    if let Some(d) = grew(n.overruns, b.overruns) {
        warn(format!(
            "Overbridge: the box's stream overtook the deck's reader {d}x (total {})",
            n.overruns
        ));
    }
    if let Some(d) = grew(n.unfollowed, b.unfollowed) {
        warn(format!(
            "Overbridge: {d} blocks played without telling the box where the music is (priming)"
        ));
    }
    if let Some(d) = grew(n.new_runs, b.new_runs) {
        warn(format!(
            "Overbridge: the box was started again {d}x while playing (total {}): it stops until a bar line; the master clock was {:+.4} beats off where it should be (about 0: a resync); moved by: {}",
            n.new_runs,
            n.last_gap,
            clock_cause_words(n.last_move)
        ));
    }
    if let Some(d) = grew(n.stops, b.stops) {
        warn(format!(
            "Overbridge: the box was told to stop {d}x while the deck plays (the master stopped)"
        ));
    }
    report_lines(before, now, &mut out);
    out
}

/// A deck as the log names it: its letter, or the Track Editor's deck.
fn deck_words(d: usize) -> String {
    if d < DECKS {
        format!("deck {}", crate::deck_watch::letter(d))
    } else {
        "the Track Editor's deck".to_owned()
    }
}

/// What moved the master clock, in words.
pub fn clock_cause_words(m: ClockCause) -> String {
    match m {
        ClockCause::Counted => "nothing named (the clock counted on)".to_owned(),
        ClockCause::MasterChanged { from: Some(f), to } => {
            format!(
                "the master changed from {} to {}",
                deck_words(f),
                deck_words(to)
            )
        }
        ClockCause::MasterChanged { from: None, to } => {
            format!("{} became the master (none before)", deck_words(to))
        }
        ClockCause::MasterStarted(d) => format!("the master {} started", deck_words(d)),
        ClockCause::MasterJumped(d) => {
            format!(
                "the master {} jumped (seek, cue, beat jump or loop)",
                deck_words(d)
            )
        }
        ClockCause::MasterBack(d) => {
            format!(
                "the master {} is back from a scratch or reverse",
                deck_words(d)
            )
        }
        ClockCause::SyncPressed => "SYNC or a phase sync was pressed".to_owned(),
        ClockCause::MasterStopped(d) => format!("the master {} is stopped", deck_words(d)),
        ClockCause::TempoMap(d) => {
            format!(
                "the master {}'s tempo changes along its track",
                deck_words(d)
            )
        }
        ClockCause::Link => "the Link session's phase".to_owned(),
        ClockCause::Set => "the clock was set (a recorded set)".to_owned(),
    }
}

/// What the box's stream reported differently.
fn report_lines(before: &Seen, now: &Seen, out: &mut Vec<Line>) {
    if let (Some(b), Some(n)) = (before.starts, now.starts)
        && n != b
    {
        out.push(Line {
            warn: true,
            text: format!("Overbridge (dn2d): the box's stream started again (starts {n})"),
        });
    }
    let Some(n) = now.report else {
        return;
    };
    let b = before.report.unwrap_or_default();
    if n.playing != b.playing {
        out.push(Line {
            warn: false,
            text: format!(
                "Overbridge (dn2d): the box {}",
                if n.playing {
                    "was started"
                } else {
                    "was stopped"
                }
            ),
        });
    }
    if let Some(d) = grew(u64::from(n.late_starts), u64::from(b.late_starts)) {
        out.push(Line {
            warn: true,
            text: format!(
                "Overbridge (dn2d): {d} start(s) too late for their bar line, the box waited for the next one (total {})",
                n.late_starts
            ),
        });
    }
    if n.measured != b.measured || (b.round_trip == 0) != (n.round_trip == 0) {
        out.push(Line {
            warn: false,
            text: format!(
                "Overbridge (dn2d): round trip {:.1} ms ({})",
                ms(u64::from(n.round_trip), RING_RATE),
                if n.measured { "measured" } else { "estimated" }
            ),
        });
    }
}

/// When to look next, and what was seen last.
#[derive(Debug, Default)]
pub struct WatchLog {
    seen: Seen,
    next: Option<Instant>,
}

impl WatchLog {
    /// A new deck: its counts start at 0 (the stream's report carries on).
    pub fn new_deck(&mut self) {
        self.seen.counts = Dn2Counts::default();
    }

    /// Whether it is time to look (`now`).
    pub fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|n| now >= n)
    }

    /// The look at `now`: the lines of what changed.
    pub fn look(&mut self, now: Instant, seen: Seen, out_rate: f64) -> Vec<Line> {
        self.next = Some(now + EVERY);
        let lines = lines(&self.seen, &seen, out_rate);
        self.seen = seen;
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_changed_says_nothing() {
        let seen = Seen {
            counts: Dn2Counts {
                underruns: 2,
                ..Dn2Counts::default()
            },
            report: Some(Report {
                playing: true,
                ..Report::default()
            }),
            starts: Some(1),
        };
        assert_eq!(lines(&seen, &seen, 44_100.0), Vec::<Line>::new());
    }

    #[test]
    fn a_dry_ring_and_the_new_run_it_caused_are_both_said() {
        let before = Seen::default();
        let now = Seen {
            counts: Dn2Counts {
                underruns: 1,
                silent_frames: 4_410,
                unfollowed: 12,
                new_runs: 1,
                last_gap: 0.125,
                ..Dn2Counts::default()
            },
            ..Seen::default()
        };
        let got = lines(&before, &now, 44_100.0);
        let text: Vec<&str> = got.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(got.len(), 4, "{text:?}");
        assert!(got.iter().all(|l| l.warn));
        assert!(text[0].contains("ran dry 1x"), "{}", text[0]);
        assert!(text[1].contains("100 ms silent"), "{}", text[1]);
        assert!(text[2].starts_with("Overbridge: 12 blocks"), "{}", text[2]);
        assert!(text[3].contains("+0.1250 beats"), "{}", text[3]);
    }

    #[test]
    fn what_moved_the_clock_names_the_decks() {
        let words = |m| clock_cause_words(m);
        assert_eq!(
            words(ClockCause::MasterChanged {
                from: Some(0),
                to: 2
            }),
            "the master changed from deck A to deck C"
        );
        assert_eq!(
            words(ClockCause::MasterJumped(1)),
            "the master deck B jumped (seek, cue, beat jump or loop)"
        );
        assert!(words(ClockCause::MasterStarted(DECKS)).contains("Track Editor"));
        assert!(words(ClockCause::Counted).contains("counted on"));
    }

    #[test]
    fn a_dropped_backlog_says_how_far_the_sound_jumped() {
        let now = Seen {
            counts: Dn2Counts {
                backlogs: 1,
                trimmed_frames: 4_800,
                ..Dn2Counts::default()
            },
            ..Seen::default()
        };
        let got = lines(&Seen::default(), &now, 48_000.0);
        assert_eq!(got.len(), 1);
        assert!(got[0].text.contains("100 ms ahead"), "{}", got[0].text);
    }

    #[test]
    fn the_stream_s_report_says_each_change() {
        let before = Seen {
            report: Some(Report {
                playing: true,
                round_trip: 960,
                measured: true,
                ..Report::default()
            }),
            starts: Some(1),
            ..Seen::default()
        };
        let now = Seen {
            report: Some(Report {
                playing: false,
                round_trip: 1_000,
                measured: true,
                late_starts: 2,
                ..Report::default()
            }),
            starts: Some(2),
            ..Seen::default()
        };
        let got = lines(&before, &now, 48_000.0);
        let text: Vec<&str> = got.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            text.len(),
            3,
            "a round trip that moves is not news: {text:?}"
        );
        assert!(text[0].contains("started again (starts 2)"));
        assert!(text[1].ends_with("was stopped"));
        assert!(text[2].contains("2 start(s) too late"));
    }

    #[test]
    fn it_looks_once_a_second_and_a_new_deck_counts_from_zero() {
        let mut log = WatchLog::default();
        let t = Instant::now();
        assert!(log.due(t));
        let seen = Seen {
            counts: Dn2Counts {
                underruns: 3,
                ..Dn2Counts::default()
            },
            ..Seen::default()
        };
        assert_eq!(log.look(t, seen, 48_000.0).len(), 1);
        assert!(!log.due(t + Duration::from_millis(999)));
        assert!(log.due(t + EVERY));
        log.new_deck();
        let fresh = Seen {
            counts: Dn2Counts {
                underruns: 1,
                ..Dn2Counts::default()
            },
            ..Seen::default()
        };
        assert_eq!(log.look(t + EVERY, fresh, 48_000.0).len(), 1);
    }
}
