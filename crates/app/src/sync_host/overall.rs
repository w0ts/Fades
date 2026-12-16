//! One device's sync as its card shows it: from what is left both ways (the
//! engine's indexes) and what moves (its byte counters), when the card shows
//! it, and in which words. Pure, so it is tested with made-up times.
//!
//! What comes and what goes have a line and a bar each: they run side by
//! side at their own speeds, so one bar for both would stand still at the
//! slower one's pace and its time left would be wrong.

use std::time::{Duration, Instant};

use fades_bep::standing::Amount;
use fades_syncdata::{FOLDER_AUDIO, FOLDER_SETTINGS};

use super::rate::{IDLE, left_text, percent, rate_text, time_left};
use crate::i18n::tr;
use crate::wifi_sync::audio::size_text;

/// Less than this, left or moved over the speed's window, is not worth a
/// line: a device that is up to date trades a small file now and then.
const WORTH: u64 = 64_000;

/// How long the lines stay once nothing is left and nothing moves: rounds
/// trade files in bursts several seconds apart, and the lines are to stay
/// between them.
const HOLD: Duration = IDLE;

/// What kinds of things move.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Kinds {
    /// Audio files.
    pub tracks: bool,
    /// The library's records, the lists of playlists, the shares.
    pub library: bool,
    /// Mappings, kits and preferences.
    pub settings: bool,
}

impl Kinds {
    /// What the folder `id` carries.
    pub fn of_folder(id: &str) -> Self {
        let tracks = id.starts_with(FOLDER_AUDIO)
            || id.starts_with("fades-shareaudio-")
            || id.starts_with("fades-shareback-audio-");
        let settings = id == FOLDER_SETTINGS;
        Self {
            tracks,
            settings,
            library: !tracks && !settings,
        }
    }

    #[must_use]
    pub fn and(self, other: Self) -> Self {
        Self {
            tracks: self.tracks || other.tracks,
            library: self.library || other.library,
            settings: self.settings || other.settings,
        }
    }

    /// "Tracks, library, settings" (empty when nothing moved yet).
    fn text(self) -> String {
        let named = [
            (self.tracks, "tracks"),
            (self.library, "library"),
            (self.settings, "settings"),
        ];
        let words: Vec<&str> = named
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, word)| tr(word))
            .collect();
        let text = words.join(", ");
        let mut letters = text.chars();
        letters.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(letters).collect()
        })
    }
}

/// What the engine's indexes say of one device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Reading {
    /// A list of what it has did not arrive yet: what is left is not known.
    pub comparing: bool,
    /// What comes from it and what goes to it, over every shared folder;
    /// `None` when how much there is cannot be known.
    pub incoming: Option<Amount>,
    pub outgoing: Option<Amount>,
}

/// One direction at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Flow {
    /// Bytes there and in all, when known.
    pub amount: Option<Amount>,
    /// Bytes moved since the movement began, and over the speed's window.
    pub moved: u64,
    pub recent: u64,
    /// Bytes a second (0 in a pause).
    pub rate: f64,
    pub kinds: Kinds,
}

impl Flow {
    /// Enough is left or moves to show it.
    fn counts(&self) -> bool {
        self.amount.map_or(0, Amount::left) >= WORTH || self.recent >= WORTH
    }
}

/// What a device's card shows of its sync.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Transfer {
    /// What is left is not known yet.
    pub comparing: bool,
    pub incoming: Option<Flow>,
    pub outgoing: Option<Flow>,
}

impl Transfer {
    /// The card shows a sync with this device.
    pub fn on(&self) -> bool {
        self.comparing || self.incoming.is_some() || self.outgoing.is_some()
    }
}

/// One device's sync from its start to its end: a direction's line comes
/// when something worth it is left or moves, and both go together, once,
/// `HOLD` after the last of it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Course {
    busy: Option<Instant>,
    shown: Transfer,
}

impl Course {
    /// The course at `now`. `reading`: `None` while the device is not
    /// connected or nothing was read. The flows' `kinds`: what moved since
    /// the last step.
    #[must_use]
    pub fn step(self, now: Instant, reading: Option<Reading>, flows: (Flow, Flow)) -> Self {
        let counts = reading.is_some() && (flows.0.counts() || flows.1.counts());
        let busy = if counts {
            Some(now)
        } else {
            self.busy
                .filter(|at| now.saturating_duration_since(*at) < HOLD)
        };
        let comparing = reading.is_some_and(|r| r.comparing);
        let line = |before: Option<Flow>, flow: Flow| {
            (busy.is_some() && (before.is_some() || flow.counts())).then(|| Flow {
                kinds: before.map_or(flow.kinds, |b| b.kinds.and(flow.kinds)),
                // A device that just went keeps what was last known of it.
                amount: if reading.is_some() {
                    flow.amount
                } else {
                    before.and_then(|b| b.amount)
                },
                ..flow
            })
        };
        Self {
            busy,
            shown: Transfer {
                comparing,
                incoming: line(self.shown.incoming, flows.0),
                outgoing: line(self.shown.outgoing, flows.1),
            },
        }
    }

    pub fn shown(&self) -> Transfer {
        self.shown
    }
}

/// One progress of a card: a line, a bar (`None`: how far is not known) and
/// a small line under it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub line: String,
    pub part: Option<f32>,
    pub detail: String,
}

/// A card's progress: "Comparing lists…" while what is left is not known,
/// else a row per direction. None when nothing syncs.
pub(crate) fn rows(t: &Transfer) -> Vec<Row> {
    if t.comparing {
        return vec![Row {
            line: tr("Comparing lists…").to_owned(),
            part: None,
            detail: tr("How much there is to sync is not known yet.").to_owned(),
        }];
    }
    let coming = t
        .incoming
        .map(|f| row(&f, tr("Receiving"), tr("All received")));
    let going = t.outgoing.map(|f| row(&f, tr("Sending"), tr("All sent")));
    coming.into_iter().chain(going).collect()
}

fn row(f: &Flow, doing: &str, done: &str) -> Row {
    let mut detail = vec![f.kinds.text(), rate_text(f.rate)];
    let (line, part) = match f.amount {
        None => {
            detail.push(tr("total not known").to_owned());
            (format!("{doing} {}", size_text(f.moved)), None)
        }
        Some(a) if a.left() == 0 => (format!("{done} · {}", size_text(a.total)), Some(1.0)),
        Some(a) => {
            detail.extend(time_left(a.left(), f.rate).map(left_text));
            let part = (a.have as f64 / a.total as f64) as f32;
            (amount_line(a, doing), Some(part))
        }
    };
    detail.retain(|d| !d.is_empty());
    Row {
        line,
        part,
        detail: detail.join(" · "),
    }
}

/// "Receiving 1.2 GB of 3.4 GB · 35 %"; near the end, where both amounts
/// read the same, "Receiving the last 300 KB of 3.4 GB · 99 %".
fn amount_line(a: Amount, doing: &str) -> String {
    let (have, total) = (size_text(a.have), size_text(a.total));
    let amounts = if have == total {
        format!("{} {}", tr("the last"), size_text(a.left()))
    } else {
        have
    };
    format!(
        "{doing} {amounts} {} {total} · {} %",
        tr("of"),
        percent(a.have, a.total)
    )
}

#[cfg(test)]
mod tests {
    use super::super::rate::Meter;
    use super::*;

    const MB: u64 = 1_000_000;

    fn amount(have: u64, total: u64) -> Amount {
        Amount { have, total }
    }

    fn reading(incoming: Amount, outgoing: Amount) -> Reading {
        Reading {
            comparing: false,
            incoming: Some(incoming),
            outgoing: Some(outgoing),
        }
    }

    /// A device followed second by second, as the host does.
    struct Run {
        start: Instant,
        second: u64,
        meters: (Meter, Meter),
        totals: (u64, u64),
        course: Course,
    }

    impl Run {
        fn new() -> Self {
            Self {
                start: Instant::now(),
                second: 0,
                meters: (Meter::default(), Meter::default()),
                totals: (MB, MB),
                course: Course::default(),
            }
        }

        /// The next second: `moved` bytes came and went.
        fn second(&mut self, reading: Option<Reading>, moved: (u64, u64)) -> Vec<Row> {
            let now = self.start + Duration::from_secs(self.second);
            self.second += 1;
            self.totals = (self.totals.0 + moved.0, self.totals.1 + moved.1);
            self.meters.0.record(now, self.totals.0);
            self.meters.1.record(now, self.totals.1);
            let kinds = |moved: u64| Kinds {
                settings: moved > 0,
                ..Kinds::default()
            };
            let flows = (
                self.meters
                    .0
                    .flow(now, reading.and_then(|r| r.incoming), kinds(moved.0)),
                self.meters
                    .1
                    .flow(now, reading.and_then(|r| r.outgoing), kinds(moved.1)),
            );
            self.course = self.course.step(now, reading, flows);
            rows(&self.course.shown())
        }
    }

    /// The rounds of two devices that trade settings, as seen in a log: one
    /// sends at seconds 2 and 9 of every 20, the other at 16. Everything
    /// that is asked for has come by the next second.
    #[test]
    fn bursts_with_pauses_keep_both_lines() {
        let mut run = Run::new();
        let all = Some(reading(amount(20 * MB, 20 * MB), amount(20 * MB, 20 * MB)));
        let mut counts = Vec::new();
        for second in 0..200 {
            let moved = match second % 20 {
                2 | 9 => (160_000, 0),
                16 => (0, 320_000),
                _ => (0, 0),
            };
            let rows = run.second(all, moved);
            if second >= 16 {
                assert!(rows.iter().all(|r| r.detail.contains("/s")), "{rows:?}");
                assert!(rows.iter().all(|r| !r.line.contains('%')), "{rows:?}");
            }
            counts.push(rows.len());
        }
        assert_eq!(counts[..2], [0, 0]);
        assert!(counts[2..16].iter().all(|n| *n == 1), "{counts:?}");
        assert!(counts[16..].iter().all(|n| *n == 2), "{counts:?}");
        // Over: the lines stay a moment, then go, once.
        let after: Vec<usize> = (0..60).map(|_| run.second(all, (0, 0)).len()).collect();
        let changes = after.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!((after[0], after[59], changes), (2, 0, 1), "{after:?}");
    }

    #[test]
    fn a_long_pause_reads_zero_and_never_goes_back() {
        let mut run = Run::new();
        let mut have = 0;
        let mut last = -1.0;
        for second in 0..120 {
            let step = if (20..80).contains(&second) {
                0
            } else {
                2 * MB
            };
            have += step;
            let left = Some(reading(amount(have, 400 * MB), amount(0, 0)));
            let rows = run.second(left, (step, 0));
            assert_eq!(rows.len(), 1, "second {second}");
            let part = rows[0].part.unwrap();
            assert!(part >= last && part < 1.0);
            last = part;
            if second == 60 {
                assert_eq!(rows[0].line, "Receiving 40 MB of 400 MB · 10 %");
                assert_eq!(rows[0].detail, "Settings · 0 B/s", "no time left made up");
            }
        }
    }

    #[test]
    fn small_files_of_a_device_up_to_date_bring_no_line() {
        let mut run = Run::new();
        for second in 0..120 {
            // A file of 3 KB every few seconds, seen while it is still left.
            let moved = if second % 5 == 0 { 3_000 } else { 0 };
            let left = reading(amount(MB - moved, MB), amount(MB, MB));
            assert_eq!(run.second(Some(left), (moved, moved)), [], "{second}");
        }
    }

    #[test]
    fn a_device_that_goes_keeps_its_lines_for_a_moment_only() {
        let mut run = Run::new();
        let left = Some(reading(amount(0, 0), amount(MB, 4 * MB)));
        run.second(left, (0, 0));
        let gone = run.second(None, (0, 0));
        assert_eq!(gone[0].line, "Sending 1.0 MB of 4.0 MB · 25 %");
        for _ in 0..HOLD.as_secs() {
            run.second(None, (0, 0));
        }
        assert_eq!(run.second(None, (0, 0)), []);
        assert!(!run.course.shown().on());
    }

    #[test]
    fn unknown_totals_are_said_and_never_made_up() {
        let comparing = Transfer {
            comparing: true,
            ..Transfer::default()
        };
        let shown = rows(&comparing);
        assert_eq!((shown.len(), shown[0].part), (1, None));
        assert_eq!(shown[0].line, "Comparing lists…");
        let sending = Transfer {
            outgoing: Some(Flow {
                moved: 96 * MB,
                rate: 2_300_000.0,
                kinds: Kinds {
                    tracks: true,
                    ..Kinds::default()
                },
                ..Flow::default()
            }),
            ..Transfer::default()
        };
        assert_eq!(
            rows(&sending),
            [Row {
                line: "Sending 96 MB".to_owned(),
                part: None,
                detail: "Tracks · 2.3 MB/s · total not known".to_owned(),
            }]
        );
        assert_eq!(rows(&Transfer::default()), [], "up to date");
    }

    #[test]
    fn the_words_of_a_direction() {
        let flow = |have, total, rate| Transfer {
            incoming: Some(Flow {
                amount: Some(amount(have, total)),
                rate,
                kinds: Kinds::of_folder("fades-audio-X").and(Kinds::of_folder("fades-library")),
                ..Flow::default()
            }),
            ..Transfer::default()
        };
        let row = |t: Transfer| rows(&t).remove(0);
        let half = row(flow(1_200 * MB, 3_400 * MB, 8_100_000.0));
        assert_eq!(half.line, "Receiving 1.2 GB of 3.4 GB · 35 %");
        assert_eq!(half.detail, "Tracks, library · 8.1 MB/s · 5 min left");
        let last = row(flow(3_450 * MB - 300_000, 3_450 * MB, 0.0));
        assert_eq!(last.line, "Receiving the last 300 KB of 3.4 GB · 99 %");
        let done = row(flow(MB, MB, 0.0));
        assert_eq!(
            (done.line.as_str(), done.part),
            ("All received · 1.0 MB", Some(1.0))
        );
    }

    #[test]
    fn every_folder_has_its_kind() {
        let kind = |id: &str| Kinds::of_folder(id).text();
        assert_eq!(kind("fades-audio-ABCDEFG"), "Tracks");
        assert_eq!(kind("fades-shareaudio-A-B"), "Tracks");
        assert_eq!(kind("fades-shareback-audio-A-B"), "Tracks");
        assert_eq!(kind("fades-settings"), "Settings");
        for id in ["fades-library", "fades-catalog", "fades-share-A-B"] {
            assert_eq!(kind(id), "Library");
        }
    }
}
