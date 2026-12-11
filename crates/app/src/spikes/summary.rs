//! Reading spike files: the one line the log gets for each, the timeline of
//! one, and what runs most often when spikes start, across many (the
//! summariser, `examples/spikes.rs`). Text only.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fades_engine::{EDITOR, activity, callback_ring, handover};

use super::cores;
use super::file::{Callback, Channel, SpikeFile};

/// A callback's budget in µs.
fn budget_us(c: &Callback, rate: u32) -> u64 {
    u64::from(c.frames) * 1_000_000 / u64::from(rate.max(1))
}

fn over_threshold(c: &Callback, file: &SpikeFile) -> bool {
    u64::from(c.took) * 1000 >= budget_us(c, file.sample_rate) * file.threshold_permille.max(1)
}

/// The slowest callback.
pub fn worst(file: &SpikeFile) -> Option<&Callback> {
    file.callbacks.iter().max_by_key(|c| c.took)
}

/// "deck B" or "Track Editor"; "test deck B" for the device test's engine.
fn channel_name(ch: &Channel) -> String {
    let name = if usize::from(ch.n) == EDITOR {
        "Track Editor".to_owned()
    } else {
        format!("deck {}", fades_control::deck_letter(usize::from(ch.n)))
    };
    if ch.test {
        format!("test {name}")
    } else {
        name
    }
}

fn thread_name(by: u8) -> String {
    if by == 0 {
        "audio thread".to_owned()
    } else {
        format!("worker {}", by - 1)
    }
}

/// Whether a file breaks the device test's engine out of what the channels
/// leave (before format 2, that engine's time was in it, unseen).
fn split(file: &SpikeFile) -> bool {
    file.format >= 2
}

/// The slowest part of a callback outside the channels, named, and its time:
/// this engine's own rest, or the test engine's outside its channels. In a
/// file that does not split them, the rest holds both.
fn slowest_outside(c: &Callback, split: bool) -> (&'static str, u32) {
    let own = c.took.saturating_sub(c.channels).saturating_sub(c.nested);
    if !split {
        return (
            "outside the decks (effects, mixer, master, test engine)",
            own,
        );
    }
    let test = c.nested.saturating_sub(c.nested_channels);
    if test > own {
        ("test engine outside its decks", test)
    } else {
        ("outside the decks (effects, mixer, master)", own)
    }
}

/// The slowest channel of a callback, unless a part outside the channels
/// took longer.
fn slowest_channel(c: &Callback, split: bool) -> Option<&Channel> {
    let (_, rest) = slowest_outside(c, split);
    c.ch.iter()
        .max_by_key(|ch| ch.run)
        .filter(|ch| ch.run >= rest)
}

/// The slowest part of a callback, with its times.
pub fn slowest_part(c: &Callback, split: bool) -> String {
    if let Some(ch) = slowest_channel(c, split) {
        format!(
            "{} {} us on the {} (woken {} us late)",
            channel_name(ch),
            ch.run,
            thread_name(ch.by),
            ch.wake
        )
    } else {
        let (name, us) = slowest_outside(c, split);
        format!("{name} {us} us")
    }
}

/// The slowest part of a callback, without its times (to count them).
fn slowest_kind(c: &Callback, split: bool) -> String {
    slowest_channel(c, split).map_or_else(
        || slowest_outside(c, split).0.to_owned(),
        |ch| format!("{} on the {}", channel_name(ch), thread_name(ch.by)),
    )
}

/// A channel's state in words, with its prepared keylock starts.
pub fn describe_channel(ch: &Channel) -> String {
    let mut text = describe_state(ch.state);
    for (bit, word) in [
        (handover::AWAITING, "start awaited"),
        (handover::HANDED_OVER, "start handed over"),
        (handover::IN_PLACE, "started in place"),
    ] {
        if ch.prep & bit != 0 {
            text.push(' ');
            text.push_str(word);
        }
    }
    text
}

/// What a channel's state bits say, in words.
pub fn describe_state(state: u16) -> String {
    if state & callback_ring::LIVE_INPUT != 0 {
        return "live input".to_owned();
    }
    if state & callback_ring::SAMPLE_DECK != 0 {
        return "sample deck".to_owned();
    }
    let words = [
        (activity::PLAYING, "playing"),
        (activity::KEYLOCK, "keylock"),
        (activity::FINE, "fine"),
        (activity::STEMS, "stems"),
        (activity::GROWING, "live stems"),
        (activity::STREAMED, "streamed"),
        (activity::SCRATCHING, "scratching"),
    ];
    let mut text: Vec<String> = words
        .iter()
        .filter(|(bit, _)| state & bit != 0)
        .map(|(_, w)| (*w).to_owned())
        .collect();
    let parked = (state >> activity::PARKED_SHIFT & 0x1f).count_ones();
    if parked > 0 {
        text.push(format!("{parked} parked"));
    }
    if text.is_empty() {
        if state & activity::LOADED != 0 {
            "loaded".to_owned()
        } else {
            "empty".to_owned()
        }
    } else {
        text.join(" ")
    }
}

/// The span names that ran during `c` (and the block before it, when its
/// worker may have been held up), the most frequent first.
pub fn during(file: &SpikeFile, c: &Callback) -> Vec<String> {
    let from = c.t - budget_us(c, file.sample_rate) as i64;
    let to = c.t + i64::from(c.took);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for span in file.spans.iter().filter(|s| s.overlaps(from, to)) {
        *counts.entry(&span.name).or_default() += 1;
    }
    let mut names: Vec<(&str, usize)> = counts.into_iter().collect();
    names.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    names
        .into_iter()
        .map(|(name, n)| {
            if n > 1 {
                format!("{name} ×{n}")
            } else {
                name.to_owned()
            }
        })
        .collect()
}

/// The one line the log gets for a file written as `name`.
pub fn line(name: &str, file: &SpikeFile) -> String {
    let Some(w) = worst(file) else {
        return format!("spike at {}: no callbacks recorded ({name})", file.when);
    };
    let budget = budget_us(w, file.sample_rate);
    let over = file
        .callbacks
        .iter()
        .filter(|c| over_threshold(c, file))
        .count();
    let wake = file
        .callbacks
        .iter()
        .flat_map(|c| &c.ch)
        .map(|ch| ch.wake)
        .max()
        .unwrap_or(0);
    let during = during(file, w);
    let mut text = format!(
        "spike at {}: {}; worst callback {:.2} ms ({} % of {:.2} ms) at {:+.2} s, \
         {over} of {} callbacks over {} %; slowest part: {}; worker wake max {wake} us, \
         audio wait max {} us; during it: {}",
        file.when,
        file.reason,
        f64::from(w.took) / 1e3,
        u64::from(w.took) * 100 / budget.max(1),
        budget as f64 / 1e3,
        w.t as f64 / 1e6,
        file.callbacks.len(),
        file.threshold_permille / 10,
        slowest_part(w, split(file)),
        file.callbacks.iter().map(|c| c.wait).max().unwrap_or(0),
        if during.is_empty() {
            "nothing recorded".to_owned()
        } else {
            during.join(", ")
        },
    );
    if let Some(system) = &file.system {
        let low = if system.low_power {
            ", Low Power Mode"
        } else {
            ""
        };
        let _ = write!(text, "; thermal {}{low}", system.thermal);
    }
    let _ = write!(text, "; file {name}");
    if file.skipped > 0 {
        let _ = write!(text, " ({} spikes skipped before it)", file.skipped);
    }
    text
}

/// Slices of the timeline (µs).
const SLICE_US: i64 = 100_000;

/// The callbacks of `file` where a worker ran on the audio thread's core
/// (`cores`): how many, those of them over the threshold, and all the
/// callbacks over the threshold.
fn one_core_counts(file: &SpikeFile) -> (usize, usize, usize) {
    let usual = cores::usual_runs(file);
    let (mut shared, mut shared_over, mut over) = (0, 0, 0);
    for c in &file.callbacks {
        let is_over = over_threshold(c, file);
        let is_shared = cores::one_core(c, &usual).is_some();
        shared += usize::from(is_shared);
        shared_over += usize::from(is_shared && is_over);
        over += usize::from(is_over);
    }
    (shared, shared_over, over)
}

/// The line that says whether the workers were in their work interval
/// (`Callback::wg`): in how many callbacks every one recorded was a member,
/// and in how many an instance did not open.
fn workgroup_line(file: &SpikeFile) -> String {
    let all = file.callbacks.len();
    let member = file.callbacks.iter().filter(|c| c.wg & 0x0F != 0).count();
    let failed = file.callbacks.iter().filter(|c| c.wg >> 4 != 0).count();
    format!(
        "work interval: workers in it in {member} of {all} callbacks, \
         an instance did not open in {failed}"
    )
}

/// The line that counts the callbacks with a worker on the audio thread's
/// core.
fn one_core_line(file: &SpikeFile) -> String {
    let (shared, shared_over, over) = one_core_counts(file);
    format!(
        "one core: {shared} of {} callbacks had a worker on the audio thread's core \
         (started {} us late or took the core), {shared_over} of the {over} over {} %",
        file.callbacks.len(),
        cores::LATE_US,
        file.threshold_permille / 10
    )
}

/// The timeline of one file: per tenth of a second the slowest callback,
/// how many went over and the spans running; then the callbacks over.
pub fn report(name: &str, file: &SpikeFile) -> String {
    let mut text = format!("== {name}\n{}\n", line(name, file));
    if let Some(w) = worst(file) {
        let states: Vec<String> =
            w.ch.iter()
                .map(|ch| format!("{}: {}", channel_name(ch), describe_channel(ch)))
                .collect();
        let _ = writeln!(text, "decks at the worst: {}", states.join("; "));
    }
    let _ = writeln!(text, "{}", one_core_line(file));
    let _ = writeln!(text, "{}", workgroup_line(file));
    let first = file.callbacks.first().map_or(0, |c| c.t);
    let last = file.callbacks.last().map_or(0, |c| c.t);
    let mut from = first.div_euclid(SLICE_US) * SLICE_US;
    while from <= last {
        let to = from + SLICE_US;
        let slice: Vec<&Callback> = file
            .callbacks
            .iter()
            .filter(|c| (from..to).contains(&c.t))
            .collect();
        if let Some(top) = slice.iter().max_by_key(|c| c.took) {
            let over = slice.iter().filter(|c| over_threshold(c, file)).count();
            let running: Vec<&str> = file
                .spans
                .iter()
                .filter(|s| s.overlaps(from, to))
                .map(|s| s.name.as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            let _ = writeln!(
                text,
                "{:+6.1} s  max {:>5} us ({:>3} %)  over {over:>2}  {}",
                from as f64 / 1e6,
                top.took,
                u64::from(top.took) * 100 / budget_us(top, file.sample_rate).max(1),
                running.join(", ")
            );
        }
        from = to;
    }
    for c in file.callbacks.iter().filter(|c| over_threshold(c, file)) {
        let channels: Vec<String> =
            c.ch.iter()
                .filter(|ch| ch.run > 0)
                .map(|ch| {
                    format!(
                        "{} {} us ({}, wake {})",
                        channel_name(ch),
                        ch.run,
                        thread_name(ch.by),
                        ch.wake
                    )
                })
                .collect();
        let nested = if c.nested > 0 {
            format!(
                ", test engine {} us (its channels {} us)",
                c.nested, c.nested_channels
            )
        } else {
            String::new()
        };
        let _ = writeln!(
            text,
            "  over at {:+.4} s: {} us, channels {} us{nested}, wait {} us: {}",
            c.t as f64 / 1e6,
            c.took,
            c.channels,
            c.wait,
            channels.join(", ")
        );
    }
    text
}

/// Across many files: what ran when the spikes started (the spans running
/// at the spike and the decks' states), the most frequent first.
pub fn across(files: &[(String, SpikeFile)]) -> String {
    let mut spans: BTreeMap<String, usize> = BTreeMap::new();
    let mut states: BTreeMap<String, usize> = BTreeMap::new();
    let mut parts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, file) in files {
        let Some(spike) = file.callbacks.iter().find(|c| c.t >= 0) else {
            continue;
        };
        for name in during(file, spike) {
            let name = name.split(" ×").next().unwrap_or(&name).to_owned();
            *spans.entry(name).or_default() += 1;
        }
        for ch in &spike.ch {
            let state = format!("{}: {}", channel_name(ch), describe_channel(ch));
            *states.entry(state).or_default() += 1;
        }
        *parts.entry(slowest_kind(spike, split(file))).or_default() += 1;
    }
    let mut text = format!("== across {} spike files\n", files.len());
    let (mut shared_over, mut over) = (0, 0);
    for (_, file) in files {
        let (_, s, o) = one_core_counts(file);
        (shared_over, over) = (shared_over + s, over + o);
    }
    let _ = writeln!(
        text,
        "callbacks over the threshold with a worker on the audio thread's core: \
         {shared_over} of {over}"
    );
    for (title, counts) in [
        ("running when the spikes started", spans),
        ("slowest part of the spike's callback", parts),
        ("deck states at the spike", states),
    ] {
        let _ = writeln!(text, "{title}:");
        let mut sorted: Vec<(String, usize)> = counts.into_iter().collect();
        sorted.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        if sorted.is_empty() {
            text.push_str("  (nothing)\n");
        }
        for (name, n) in sorted {
            let _ = writeln!(text, "  {n:>3} of {}  {name}", files.len());
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spikes::file::{Span, System};

    fn spiked() -> SpikeFile {
        let calm = |t| Callback {
            t,
            took: 1_000,
            frames: 256,
            channels: 800,
            ..Callback::default()
        };
        let spike = Callback {
            t: 0,
            took: 6_210,
            frames: 256,
            channels: 5_000,
            wait: 3_100,
            side: 0b11,
            ch: vec![
                Channel {
                    n: 0,
                    run: 1_200,
                    state: activity::PLAYING | activity::FINE | activity::KEYLOCK,
                    ..Channel::default()
                },
                Channel {
                    n: 1,
                    run: 4_351,
                    wake: 2_197,
                    by: 1,
                    state: activity::PLAYING | activity::STEMS | activity::GROWING,
                    prep: 0,
                    test: false,
                },
            ],
            ..Callback::default()
        };
        SpikeFile {
            format: crate::spikes::file::FORMAT,
            when: "2026-12-10 18:51:29".into(),
            reason: "a callback took 116 % of its budget (threshold 80 %)".into(),
            sample_rate: 48_000,
            threshold_permille: 800,
            skipped: 2,
            system: Some(System {
                thermal: "fair".into(),
                low_power: false,
            }),
            callbacks: vec![calm(-5_333), spike, calm(5_333)],
            spans: vec![
                Span {
                    name: "stems model".into(),
                    thread: 3,
                    begin: Some(-400_000),
                    end: None,
                },
                Span {
                    name: "ui frame".into(),
                    thread: 1,
                    begin: Some(-2_000),
                    end: Some(1_000),
                },
                Span {
                    name: "ui frame".into(),
                    thread: 1,
                    begin: Some(-900_000),
                    end: Some(-890_000),
                },
            ],
            ..SpikeFile::default()
        }
    }

    #[test]
    fn the_log_line_says_when_what_was_slowest_and_what_ran() {
        let line = line("spike-20261210-185129.json", &spiked());
        for part in [
            "spike at 2026-12-10 18:51:29",
            "worst callback 6.21 ms (116 % of 5.33 ms)",
            "1 of 3 callbacks over 80 %",
            "slowest part: deck B 4351 us on the worker 0 (woken 2197 us late)",
            "worker wake max 2197 us",
            "audio wait max 3100 us",
            "during it: stems model, ui frame;",
            "thermal fair",
            "(2 spikes skipped before it)",
        ] {
            assert!(line.contains(part), "{part} in {line}");
        }
    }

    #[test]
    fn the_rest_of_the_callback_can_be_the_slowest_part() {
        let c = Callback {
            took: 5_000,
            channels: 1_000,
            ch: vec![Channel {
                run: 900,
                ..Channel::default()
            }],
            ..Callback::default()
        };
        assert_eq!(
            slowest_part(&c, true),
            "outside the decks (effects, mixer, master) 4000 us"
        );
        assert_eq!(
            slowest_part(&c, false),
            "outside the decks (effects, mixer, master, test engine) 4000 us",
            "a file from before the test engine was recorded says what the rest may hold"
        );
    }

    #[test]
    fn the_test_engines_channels_and_its_rest_are_named_as_the_tests() {
        let test_deck = Channel {
            n: 1,
            run: 2_000,
            by: 2,
            test: true,
            ..Channel::default()
        };
        let mut c = Callback {
            took: 5_000,
            channels: 50,
            nested: 4_800,
            nested_channels: 2_100,
            ch: vec![test_deck],
            ..Callback::default()
        };
        assert_eq!(
            slowest_part(&c, true),
            "test engine outside its decks 2700 us"
        );
        c.nested_channels = 4_500;
        c.ch[0].run = 4_400;
        assert_eq!(
            slowest_part(&c, true),
            "test deck B 4400 us on the worker 1 (woken 0 us late)"
        );
        assert_eq!(slowest_kind(&c, true), "test deck B on the worker 1");
    }

    #[test]
    fn states_read_as_words() {
        let state = activity::PLAYING | activity::STEMS | (0b101 << activity::PARKED_SHIFT);
        assert_eq!(describe_state(state), "playing stems 2 parked");
        assert_eq!(describe_state(activity::LOADED), "loaded");
        assert_eq!(describe_state(0), "empty");
        let late = Channel {
            state: activity::PLAYING,
            prep: handover::AWAITING | handover::IN_PLACE,
            ..Channel::default()
        };
        assert_eq!(
            describe_channel(&late),
            "playing start awaited started in place"
        );
        assert_eq!(describe_state(callback_ring::SAMPLE_DECK), "sample deck");
    }

    #[test]
    fn the_report_and_the_tally_across_files_name_what_ran() {
        let file = spiked();
        let report = report("a.json", &file);
        assert!(report.contains("deck B: playing stems live stems"));
        assert!(report.contains("over at +0.0000 s: 6210 us"));
        let files = vec![
            ("a.json".to_owned(), file.clone()),
            ("b.json".to_owned(), file),
        ];
        let tally = across(&files);
        assert!(tally.contains("2 of 2  stems model"), "{tally}");
        assert!(
            tally.contains("worker on the audio thread's core: 2 of 2"),
            "the spike's worker started 2197 us late: {tally}"
        );
        assert!(report.contains("one core: 1 of 3 callbacks"), "{report}");
        assert!(tally.contains("2 of 2  deck B on the worker"), "{tally}");
        assert!(
            report.contains("work interval: workers in it in 0 of 3 callbacks"),
            "files from before it record none: {report}"
        );
    }

    #[test]
    fn the_work_interval_line_counts_members_and_instances_that_did_not_open() {
        let mut file = spiked();
        file.callbacks[0].wg = 0b0001;
        file.callbacks[1].wg = 0b0001_0001;
        assert_eq!(
            workgroup_line(&file),
            "work interval: workers in it in 2 of 3 callbacks, an instance did not open in 1"
        );
    }
}
