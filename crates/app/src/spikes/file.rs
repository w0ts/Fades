//! A spike file: what the audio callbacks and the rest of the app did from
//! two seconds before a spike to one second after, on one clock.
//!
//! JSON, one callback, span or mark a line: the summariser
//! (`examples/spikes.rs`) reads it with the same types, an earlier file
//! still reads (every field has a default), and it stays readable by eye.
//! Times are in microseconds from the spike (the callback that set it off),
//! negative before; durations in microseconds.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fades_engine::callback_ring::{CallbackRecord, ChannelRecord};
use serde::{Deserialize, Serialize};

use super::events::{Edge, Event};
use super::trigger::{AFTER_NS, BEFORE_NS};

/// The version written. 2: the device test's engine, rendered inside the
/// callback, is recorded (`nested`, its channels marked `test`); before, its
/// time was in what the channels leave.
pub const FORMAT: u32 = 2;
/// The files' extension.
pub const EXTENSION: &str = "json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpikeFile {
    pub format: u32,
    /// The local time of the spike, "2026-12-10 18:51:29".
    pub when: String,
    pub reason: String,
    pub sample_rate: u32,
    pub threshold_permille: u64,
    /// Spikes not written (too soon after a file) since the file before.
    pub skipped: u64,
    /// The thermal state and Low Power Mode (iPhone and iPad only).
    pub system: Option<System>,
    /// The threads of the spans and marks, by their number.
    pub threads: BTreeMap<u32, String>,
    pub callbacks: Vec<Callback>,
    pub spans: Vec<Span>,
    pub marks: Vec<Mark>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct System {
    /// "nominal", "fair", "serious" or "critical".
    pub thermal: String,
    pub low_power: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Callback {
    /// When it started.
    pub t: i64,
    pub took: u32,
    pub frames: u32,
    /// The channels' part (the rest: the test's engine, then the effects,
    /// the mixer and the master).
    pub channels: u32,
    /// The audio thread's wait for the workers.
    pub wait: u32,
    /// The channels sent to workers (bit n: channel n).
    pub side: u8,
    /// The workers' work interval (Apple platforms): bit n, worker n is a
    /// member; bit 4 + n, its last instance did not open. 0 in files
    /// written before it was recorded.
    pub wg: u8,
    /// The device's dropouts and the streamed decks' misses so far.
    pub xruns: u32,
    pub misses: u32,
    /// Keylock starts made in place by decks a preparer serves, so far
    /// (`fades_deck::prepare::fallbacks`).
    pub fallbacks: u32,
    /// The channels that rendered something or hold a deck, this engine's
    /// then the test engine's.
    pub ch: Vec<Channel>,
    /// The device test's engine, rendered inside this callback: its whole
    /// time (part of `took`) and its channels' part of that (0: none ran).
    pub nested: u32,
    pub nested_channels: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Channel {
    /// The channel: 0 to 3 the decks A to D, 4 the Track Editor's.
    pub n: u8,
    pub run: u32,
    /// How late a worker started it (0: the audio thread rendered it).
    pub wake: u32,
    /// 0 the audio thread, n worker n - 1.
    pub by: u8,
    /// The deck's state bits (`fades_engine::activity`, `callback_ring`).
    pub state: u16,
    /// Its prepared keylock starts in the block (`fades_deck::handover`
    /// bits: awaited, handed over, made in place).
    pub prep: u8,
    /// A channel of the device test's engine, not of the one playing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Span {
    pub name: String,
    pub thread: u32,
    /// `None`: it began before the events kept.
    pub begin: Option<i64>,
    /// `None`: still running when the file was written.
    pub end: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub name: String,
    pub thread: u32,
    pub t: i64,
    pub value: i64,
}

impl Span {
    /// Whether it ran at some point between `from` and `to`.
    pub fn overlaps(&self, from: i64, to: i64) -> bool {
        self.begin.is_none_or(|b| b <= to) && self.end.is_none_or(|e| e >= from)
    }
}

/// Microseconds from `spike_ns` to `at_ns`.
fn rel_us(at_ns: u64, spike_ns: u64) -> i64 {
    (i128::from(at_ns) - i128::from(spike_ns)).clamp(i128::from(i64::MIN), i128::from(i64::MAX))
        as i64
        / 1000
}

fn us(ns: u32) -> u32 {
    ns / 1000
}

/// The channels of `records` that rendered something or hold a deck;
/// `test`: the test engine's.
fn channels(records: &[ChannelRecord], test: bool) -> impl Iterator<Item = Channel> + '_ {
    records
        .iter()
        .enumerate()
        .filter(|(_, c)| c.run_ns > 0 || c.activity != 0)
        .map(move |(n, c)| Channel {
            n: n as u8,
            run: us(c.run_ns),
            wake: us(c.wake_ns),
            by: c.ran_by,
            state: c.activity,
            prep: c.prepare,
            test,
        })
}

/// A record as the file has it.
fn callback(r: &CallbackRecord, spike_ns: u64) -> Callback {
    Callback {
        t: rel_us(r.start_ns, spike_ns),
        took: us(r.took_ns),
        frames: r.frames,
        channels: us(r.channels_ns),
        wait: us(r.wait_ns),
        side: r.side_by_side,
        wg: r.workgroup,
        xruns: r.xruns,
        misses: r.misses,
        fallbacks: r.fallbacks,
        ch: channels(&r.channels, false)
            .chain(channels(&r.nested, true))
            .collect(),
        nested: us(r.nested_ns),
        nested_channels: us(r.nested_channels_ns),
    }
}

/// The spans and marks of `events` (in time order) that touch the window
/// from `from_ns` to `to_ns`: a begin and the next end of the same name on
/// the same thread make a span (a begin never ended, followed by another,
/// is dropped).
pub fn spans_and_marks(
    events: &[Event],
    from_ns: u64,
    to_ns: u64,
    spike_ns: u64,
) -> (Vec<Span>, Vec<Mark>) {
    let mut open: BTreeMap<(&str, u32), u64> = BTreeMap::new();
    let mut spans = Vec::new();
    let mut marks = Vec::new();
    let mut close = |name: &str, thread, begin: Option<u64>, end: Option<u64>| {
        let inside = begin.is_none_or(|b| b <= to_ns) && end.is_none_or(|e| e >= from_ns);
        if inside {
            spans.push(Span {
                name: name.to_owned(),
                thread,
                begin: begin.map(|b| rel_us(b, spike_ns)),
                end: end.map(|e| rel_us(e, spike_ns)),
            });
        }
    };
    for e in events.iter().filter(|e| e.at_ns <= to_ns) {
        match e.edge {
            Edge::Begin => {
                open.insert((e.name, e.thread), e.at_ns);
            }
            Edge::End => {
                let begin = open.remove(&(e.name, e.thread));
                close(e.name, e.thread, begin, Some(e.at_ns));
            }
            Edge::Mark(value) if e.at_ns >= from_ns => marks.push(Mark {
                name: e.name.to_owned(),
                thread: e.thread,
                t: rel_us(e.at_ns, spike_ns),
                value,
            }),
            Edge::Mark(_) => {}
        }
    }
    for ((name, thread), begin) in open {
        close(name, thread, Some(begin), None);
    }
    spans.sort_by_key(|s| s.begin);
    (spans, marks)
}

/// What a file is made of, apart from its header.
#[derive(Debug)]
pub struct Parts<'a> {
    pub spike_ns: u64,
    pub records: &'a [CallbackRecord],
    /// Events from before the window too: a span that began earlier.
    pub events: &'a [Event],
}

/// The file's callbacks, spans and marks around the spike.
pub fn fill(file: &mut SpikeFile, parts: &Parts<'_>) {
    let from = parts.spike_ns.saturating_sub(BEFORE_NS);
    let to = parts.spike_ns + AFTER_NS;
    file.callbacks = parts
        .records
        .iter()
        .filter(|r| (from..=to).contains(&r.start_ns))
        .map(|r| callback(r, parts.spike_ns))
        .collect();
    (file.spans, file.marks) = spans_and_marks(parts.events, from, to, parts.spike_ns);
}

/// The text of a file: JSON with one callback, span or mark a line.
pub fn to_text(file: &SpikeFile) -> serde_json::Result<String> {
    let mut header = serde_json::to_value(SpikeFile {
        callbacks: Vec::new(),
        spans: Vec::new(),
        marks: Vec::new(),
        ..file.clone()
    })?;
    if let serde_json::Value::Object(fields) = &mut header {
        for key in ["callbacks", "spans", "marks"] {
            fields.remove(key);
        }
    }
    // The header without its closing brace: the lists follow, a line each.
    let mut text = serde_json::to_string(&header)?;
    text.pop();
    text.push(',');
    let lists: [(&str, Vec<String>); 3] = [
        ("callbacks", lines(&file.callbacks)?),
        ("spans", lines(&file.spans)?),
        ("marks", lines(&file.marks)?),
    ];
    for (i, (key, items)) in lists.iter().enumerate() {
        let _ = write!(text, "\n\"{key}\": [");
        for (j, item) in items.iter().enumerate() {
            let comma = if j + 1 < items.len() { "," } else { "" };
            let _ = write!(text, "\n  {item}{comma}");
        }
        text.push_str(if i + 1 < lists.len() {
            "\n],"
        } else {
            "\n]\n}\n"
        });
    }
    Ok(text)
}

fn lines<T: Serialize>(items: &[T]) -> serde_json::Result<Vec<String>> {
    items.iter().map(serde_json::to_string).collect()
}

/// The file name of a spike at local time `when` ("2026-12-10 18:51:29"),
/// the `n`th of that second (from 2: a number is added).
pub fn file_name(when: &str, n: u32) -> String {
    let compact: String = when
        .chars()
        .map(|c| if c == ' ' { '-' } else { c })
        .filter(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    let compact = compact.replacen('-', "", 2);
    if n > 1 {
        format!("spike-{compact}-{n}.{EXTENSION}")
    } else {
        format!("spike-{compact}.{EXTENSION}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn ev(at_ms: u64, name: &'static str, thread: u32, edge: Edge) -> Event {
        Event {
            at_ns: at_ms * MS,
            name,
            thread,
            edge,
        }
    }

    #[test]
    fn begins_and_ends_pair_by_name_and_thread() {
        let spike = 10_000 * MS;
        let events = [
            ev(5_000, "old", 1, Edge::Begin),
            ev(6_000, "old", 1, Edge::End),
            ev(7_000, "model", 2, Edge::Begin),
            ev(8_500, "ui frame", 1, Edge::Begin),
            ev(8_600, "model", 3, Edge::Begin),
            ev(8_510, "ui frame", 1, Edge::End),
            ev(9_000, "model", 2, Edge::End),
            ev(9_500, "thermal", 4, Edge::Mark(2)),
            ev(10_100, "read", 5, Edge::End),
            ev(12_000, "late", 1, Edge::Begin),
        ];
        let (spans, marks) = spans_and_marks(&events, spike - BEFORE_NS, spike + AFTER_NS, spike);
        let got: Vec<(&str, u32, Option<i64>, Option<i64>)> = spans
            .iter()
            .map(|s| (s.name.as_str(), s.thread, s.begin, s.end))
            .collect();
        assert_eq!(
            got,
            [
                ("read", 5, None, Some(100_000)),
                ("model", 2, Some(-3_000_000), Some(-1_000_000)),
                ("ui frame", 1, Some(-1_500_000), Some(-1_490_000)),
                ("model", 3, Some(-1_400_000), None),
            ],
            "the old span is out of the window, the late one after it"
        );
        assert_eq!(marks.len(), 1);
        assert_eq!((marks[0].t, marks[0].value), (-500_000, 2));
    }

    #[test]
    fn a_file_holds_the_callbacks_of_its_window_and_reads_back() {
        let spike = 10_000 * MS;
        let mut records: Vec<CallbackRecord> = (0..45u64)
            .map(|i| CallbackRecord {
                start_ns: 7_000 * MS + i * 100 * MS,
                took_ns: 1_000_000,
                frames: 256,
                ..CallbackRecord::default()
            })
            .collect();
        records[30].channels[1] = ChannelRecord {
            run_ns: 4_351_000,
            wake_ns: 2_197_000,
            ran_by: 1,
            activity: 3,
            prepare: 2,
        };
        records[31].nested_ns = 3_000_000;
        records[31].nested_channels_ns = 2_500_000;
        records[31].nested[2] = ChannelRecord {
            run_ns: 2_400_000,
            ran_by: 2,
            activity: 1,
            ..ChannelRecord::default()
        };
        let mut file = SpikeFile {
            format: FORMAT,
            when: "2026-12-10 18:51:29".into(),
            sample_rate: 48_000,
            ..SpikeFile::default()
        };
        let events = [ev(9_990, "model", 2, Edge::Begin)];
        fill(
            &mut file,
            &Parts {
                spike_ns: spike,
                records: &records,
                events: &events,
            },
        );
        assert_eq!(file.callbacks.len(), 31, "from -2 s to +1 s");
        assert_eq!(file.callbacks[0].t, -2_000_000);
        let busy = &file.callbacks[20];
        assert_eq!(busy.t, 0);
        assert_eq!(busy.ch.len(), 1, "idle channels are left out");
        assert_eq!(
            (
                busy.ch[0].n,
                busy.ch[0].run,
                busy.ch[0].wake,
                busy.ch[0].test
            ),
            (1, 4351, 2197, false)
        );
        let tested = &file.callbacks[21];
        assert_eq!((tested.nested, tested.nested_channels), (3000, 2500));
        assert_eq!(tested.ch.len(), 1);
        assert_eq!(
            (tested.ch[0].n, tested.ch[0].run, tested.ch[0].test),
            (2, 2400, true),
            "the test engine's channel, marked"
        );
        let text = to_text(&file).unwrap();
        assert!(text.lines().count() > 31, "a callback a line");
        let back: SpikeFile = serde_json::from_str(&text).unwrap();
        assert_eq!(back, file);
        let older: SpikeFile = serde_json::from_str(r#"{"format":1,"reason":"x"}"#).unwrap();
        assert_eq!(older.reason, "x", "missing fields take their defaults");
    }

    #[test]
    fn the_name_sorts_by_time() {
        assert_eq!(
            file_name("2026-12-10 18:51:29", 2),
            "spike-20261210-185129-2.json"
        );
        assert_eq!(
            file_name("2026-12-10 18:51:29", 1),
            "spike-20261210-185129.json"
        );
    }
}
