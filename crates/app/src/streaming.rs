//! When a deck plays from a raw file on flash instead of memory (the
//! `fades_engine::streamed` material): only when the device is short of
//! memory. A deck that fits stays in memory as before; computers never
//! stream, unless `FADES_STREAM_DECKS=1` forces it to try it there. The
//! choice is made before the audio comes (at the load, or when live stems
//! start), and a deck's mix in memory is never moved to flash while it
//! plays. Live stems held in memory move to flash when memory runs short
//! later on (`stem_jobs::live::moving`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fades_engine::streamed::{Form, Layout, RawFile};

const MIB: u64 = 1 << 20;

/// What the separator holds once its model is loaded: about 520 to 580 MiB
/// measured on an iPad (A14, 4 GB) on 2026-12-10, one for all the decks.
pub(crate) const SEPARATOR_BYTES: u64 = 580 * MIB;

/// The rate a deck's length is counted at before it is decoded: the
/// highest common one, so the estimate is never short.
const RATE_GUESS: f64 = 48_000.0;

/// Bytes a second a file of unknown length is taken to hold: 128 kbit/s,
/// the lowest common rate, so its length is never short either.
const BYTES_PER_SECOND_GUESS: f64 = 16_000.0;

/// Whether `FADES_STREAM_DECKS=1` forces every deck to stream (to try it
/// on a computer).
pub(crate) fn forced() -> bool {
    fades_formats::env::var("FADES_STREAM_DECKS").is_some_and(|v| v.trim() == "1")
}

/// Whether a deck that takes `deck_bytes` stays in memory: always off a
/// limited device (`limited`, see `memory::limited`), else when what the
/// system still allows (`available`) less the deck leaves `reserve`.
pub(crate) fn holds_in_ram(
    limited: bool,
    available: Option<u64>,
    deck_bytes: u64,
    reserve: u64,
) -> bool {
    !limited || available.is_none_or(|a| a.saturating_sub(deck_bytes) >= reserve)
}

/// The memory left (bytes) under which live stems stop on a limited
/// device: the app's line (`realtime_stems::MIN_AVAILABLE`: no separation
/// starts, idle decks' stems go) or the separator's (`coreml::MIN_TO_KEEP`:
/// its windows wait), whichever is higher.
pub(crate) const LIVE_STEMS_LINE: u64 = {
    let (app, separator) = (
        crate::realtime_stems::MIN_AVAILABLE,
        fades_separate::coreml::MIN_TO_KEEP,
    );
    if app > separator { app } else { separator }
};

/// What the separator's windows add beyond the model once they run: +64
/// MiB at the first window of a four-deck live row on an iPad (A14, 4 GB)
/// on 2026-12-11.
pub(crate) const WINDOWS_BYTES: u64 = 64 * MIB;

/// Room live stems keep for the next track a deck loads while they grow:
/// plain loads took +174 to +318 MiB at their peak (decode to the end) on
/// an iPad (A14, 4 GB) on 2026-12-11, and a four-deck session that kept
/// no such room fell under the line at the next load and lost two decks'
/// stems.
pub(crate) const NEXT_LOAD_BYTES: u64 = 384 * MIB;

/// What must stay free besides the deck: the live stems' line
/// (`LIVE_STEMS_LINE`), and the separator when live stems may start and it
/// is not loaded yet.
pub(crate) fn reserve(separator_to_load: bool) -> u64 {
    LIVE_STEMS_LINE
        + if separator_to_load {
            SEPARATOR_BYTES
        } else {
            0
        }
}

/// Bytes `seconds` of `layers` stereo layers take at `rate`, with
/// `sample_bytes` a sample (4 for `f32`, 2 for the stems' `i16`).
pub(crate) fn layer_bytes(seconds: f64, rate: f64, layers: usize, sample_bytes: usize) -> u64 {
    (seconds.max(0.0) * rate * (2 * layers * sample_bytes) as f64) as u64
}

/// What a load streams, decided before it decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Load {
    /// In memory, as always.
    Ram,
    /// The mix from a raw file.
    Mix,
    /// The stems of a stem file and the mix, from raw files.
    StemFile,
}

/// What a load plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A plain track.
    Plain,
    /// A plain track live stems may separate: its mix stays in memory, the
    /// separator reads it whole; the stems decide when they start.
    LiveStems,
    /// A track with a stem file.
    StemFile,
}

/// What a deck knows to decide a load.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LoadFacts {
    pub forced: bool,
    pub limited: bool,
    pub available: Option<u64>,
    /// The track's length (estimated when the file does not say).
    pub seconds: f64,
    pub kind: Kind,
    /// Live stems are on and the separator is not loaded yet: room is kept
    /// for it.
    pub separator_to_load: bool,
}

/// The rule for a load: the mix (and a stem file's four stems, at the
/// engine's rate `output_rate`) as `f32`.
pub(crate) fn load(facts: LoadFacts, output_rate: u32) -> Load {
    let what = match facts.kind {
        Kind::StemFile => Load::StemFile,
        Kind::LiveStems => return Load::Ram,
        Kind::Plain => Load::Mix,
    };
    let mut bytes = layer_bytes(facts.seconds, RATE_GUESS, 1, 4);
    if facts.kind == Kind::StemFile {
        bytes += layer_bytes(
            facts.seconds,
            f64::from(output_rate),
            fades_engine::STEMS,
            4,
        );
    }
    let reserve = reserve(facts.separator_to_load);
    if facts.forced || !holds_in_ram(facts.limited, facts.available, bytes, reserve) {
        what
    } else {
        Load::Ram
    }
}

/// What a deck needs to decide its loads, kept up to date by the app
/// (`App::update_live_stems`). A deck without one never streams (the track
/// editor's view, the tests that do not ask for it).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Setup {
    /// Where the raw files go.
    pub dir: PathBuf,
    pub forced: bool,
    /// Live stems may start on the deck.
    pub live_stems: bool,
    /// Live stems are on and the separator is not loaded yet.
    pub separator_to_load: bool,
}

impl Setup {
    /// What a load of `path` streams. Reads the file's header when the
    /// device is limited: on the load's thread, not the screen's.
    pub(crate) fn decide(&self, path: &Path, stem_file: bool, output_rate: u32) -> Load {
        let limited = crate::memory::limited();
        let available = crate::memory::available();
        let facts = LoadFacts {
            forced: self.forced,
            limited,
            available,
            seconds: if limited { seconds_of(path) } else { 0.0 },
            kind: match (stem_file, self.live_stems) {
                (true, _) => Kind::StemFile,
                (false, true) => Kind::LiveStems,
                (false, false) => Kind::Plain,
            },
            separator_to_load: self.separator_to_load,
        };
        let what = load(facts, output_rate);
        if what != Load::Ram {
            log::info!(
                "streaming: {} plays from flash ({what:?}; {:.0} s, the system allows {} MiB)",
                path.display(),
                facts.seconds,
                available.map_or_else(|| "?".to_owned(), |a| (a / MIB).to_string()),
            );
        }
        what
    }
}

/// Writes every block of `raw` not written yet from `layers` (whole,
/// interleaved stereo; silence past their end). Returns how many.
pub(crate) fn fill_missing(raw: &RawFile, layers: &[&[f32]]) -> std::io::Result<usize> {
    let layout = *raw.layout();
    let mut written = 0;
    for b in (0..layout.blocks()).filter(|&b| !raw.is_written(b)) {
        let span = layout.block_frames(b);
        let parts: Vec<Vec<f32>> = layers
            .iter()
            .map(|l| {
                let mut part = l.get(2 * span.start..).unwrap_or(&[]).to_vec();
                part.resize(2 * span.len(), 0.0);
                part
            })
            .collect();
        let refs: Vec<&[f32]> = parts.iter().map(Vec::as_slice).collect();
        raw.write_block(b, &refs)?;
        written += 1;
    }
    Ok(written)
}

/// A new raw file at `path` holding `layers` (whole, interleaved stereo,
/// of the first one's length) at `rate`.
pub(crate) fn write_whole(path: PathBuf, rate: u32, layers: &[&[f32]]) -> std::io::Result<RawFile> {
    let layout = Layout {
        rate,
        frames: layers.first().map_or(0, |l| l.len() / 2),
        layers: layers.len(),
        form: Form::F32,
    };
    let raw = RawFile::create(path, layout)?;
    fill_missing(&raw, layers)?;
    Ok(raw)
}

/// What a deck knows to decide where its live stems go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LiveFacts {
    pub forced: bool,
    pub limited: bool,
    /// What the system still allows.
    pub available: Option<u64>,
    /// Bytes the other decks' live stems in memory still add.
    pub coming: u64,
    /// The mix's length.
    pub frames: usize,
    /// The separator is not loaded yet.
    pub separator_to_load: bool,
}

/// Why live stems go to a raw file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LiveWhy {
    /// `FADES_STREAM_DECKS=1`.
    Forced,
    /// In memory they would leave less than `reserve` once every deck's
    /// live stems are separated.
    Short {
        available: u64,
        coming: u64,
        stems: u64,
        reserve: u64,
    },
}

/// Whether live stems stream, and why: the four stems as `i16` would leave
/// less than the live stems' line once separated (with the other decks'
/// stems still to come, the separator still to load and its windows'
/// working memory), so the separation would stop before the end.
pub(crate) fn live_stems_why(f: LiveFacts) -> Option<LiveWhy> {
    if f.forced {
        return Some(LiveWhy::Forced);
    }
    let stems = stems_to_come(f.frames, 0);
    let reserve = reserve(f.separator_to_load) + WINDOWS_BYTES + NEXT_LOAD_BYTES;
    let available = f.available.map(|a| a.saturating_sub(f.coming));
    if holds_in_ram(f.limited, available, stems, reserve) {
        return None;
    }
    Some(LiveWhy::Short {
        available: f.available.unwrap_or_default(),
        coming: f.coming,
        stems,
        reserve,
    })
}

/// The log line of live stems that go to flash.
pub(crate) fn live_why_text(deck: usize, why: LiveWhy) -> String {
    match why {
        LiveWhy::Forced => {
            format!("streaming: the live stems of deck {deck} go to flash (FADES_STREAM_DECKS=1)")
        }
        LiveWhy::Short {
            available,
            coming,
            stems,
            reserve,
        } => format!(
            "streaming: the live stems of deck {deck} go to flash, memory is short: the \
             system allows {} MiB, other decks' live stems still add {} MiB, these would take \
             {} MiB and {} MiB must stay free (live stems stop under {} MiB)",
            available / MIB,
            coming / MIB,
            stems / MIB,
            reserve / MIB,
            LIVE_STEMS_LINE / MIB,
        ),
    }
}

/// The raw file in `dir` the live stems of a mix of `frames` frames on
/// `deck` go to, by `live_stems_why` on the memory now (`coming`: what the
/// other decks' live stems in memory still add); logs once why. `None`:
/// they stay in memory.
pub(crate) fn live_stems_target(
    dir: &Path,
    forced: bool,
    deck: usize,
    frames: usize,
    coming: u64,
    separator_to_load: bool,
) -> Option<PathBuf> {
    let why = live_stems_why(LiveFacts {
        forced,
        limited: crate::memory::limited(),
        available: crate::memory::available(),
        coming,
        frames,
        separator_to_load,
    })?;
    log::info!("{}", live_why_text(deck, why));
    live_stems_path(dir)
}

/// Bytes the live stems of a mix of `frames` frames still take in memory
/// when `ready` frames of them are separated: the four stems as `i16`.
/// What other decks' live stems will still take is not free for a deck
/// deciding now.
pub(crate) fn stems_to_come(frames: usize, ready: usize) -> u64 {
    (frames.saturating_sub(ready) * 2 * 2 * fades_engine::STEMS) as u64
}

/// The length of the file at `path` in seconds: what it states, else one
/// estimated from its size.
pub(crate) fn seconds_of(path: &Path) -> f64 {
    fades_decode::stated_duration_s(path).unwrap_or_else(|| {
        let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
        bytes as f64 / BYTES_PER_SECOND_GUESS
    })
}

/// At the app's start: the folder of the raw files, cleared of what an
/// earlier run left, and whether streaming is forced.
pub(crate) fn start() -> Setup {
    let dir = dir();
    clear_leftovers(&dir);
    let forced = forced();
    if forced {
        log::info!("streaming: FADES_STREAM_DECKS=1, decks play from flash wherever they can");
    }
    Setup {
        dir,
        forced,
        live_stems: false,
        separator_to_load: true,
    }
}

/// The folder of the raw files, next to the settings.
pub(crate) fn dir() -> PathBuf {
    crate::prefs::settings_path().with_file_name("stream")
}

/// A new file name in `dir`, never used before by this process; `what`
/// says what it holds.
pub(crate) fn file_in(dir: &Path, what: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{}-{n}-{what}.raw", std::process::id()))
}

/// A new raw file for live stems in `dir`; `None` (logged) when the folder
/// cannot be made: they stay in memory.
pub(crate) fn live_stems_path(dir: &Path) -> Option<PathBuf> {
    match ready_dir(dir) {
        Ok(dir) => Some(file_in(dir, "live-stems")),
        Err(e) => {
            log::warn!("streaming: no folder for the live stems, they stay in memory: {e}");
            None
        }
    }
}

/// Creates `dir` if needed; the folder a stream file goes in.
pub(crate) fn ready_dir(dir: &Path) -> std::io::Result<&Path> {
    std::fs::create_dir_all(dir)?;
    Ok(dir)
}

/// Removes the raw files left in `dir` by a run that did not end well (at
/// start, before any deck streams). Returns how many went.
pub(crate) fn clear_leftovers(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|e| e == "raw") {
            match std::fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(e) => log::warn!("streaming: cannot remove {}: {e}", path.display()),
            }
        }
    }
    if removed > 0 {
        log::info!("streaming: removed {removed} leftover raw files");
    }
    removed
}

/// The streaming part of the memory log line.
pub(crate) fn log_text(c: &fades_engine::StreamCounters) -> String {
    format!(
        "streaming: {} decks (pools {} MiB), files {} ({} MiB), written {} MiB, reads {} \
         (slowest {} us), misses {}, holds {}",
        c.pools,
        c.pool_bytes / MIB,
        c.files,
        c.file_bytes / MIB,
        c.written_bytes / MIB,
        c.reads,
        c.worst_read_us,
        c.misses,
        c.holds,
    )
}

/// What streaming did during a run that began at `base`, given what it
/// had `seen` so far and the counters `now`: the most decks, pool bytes and
/// files at once, the slowest read, and what was written, read, missed and
/// held since `base`.
pub(crate) fn during(
    base: &fades_engine::StreamCounters,
    seen: &fades_engine::StreamCounters,
    now: &fades_engine::StreamCounters,
) -> fades_engine::StreamCounters {
    fades_engine::StreamCounters {
        pools: seen.pools.max(now.pools),
        pool_bytes: seen.pool_bytes.max(now.pool_bytes),
        files: seen.files.max(now.files),
        file_bytes: seen.file_bytes.max(now.file_bytes),
        written_bytes: now.written_bytes.saturating_sub(base.written_bytes),
        reads: now.reads.saturating_sub(base.reads),
        worst_read_us: seen.worst_read_us.max(now.worst_read_us),
        misses: now.misses.saturating_sub(base.misses),
        holds: now.holds.saturating_sub(base.holds),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    fn facts() -> LoadFacts {
        LoadFacts {
            forced: false,
            limited: true,
            available: Some(2 * GIB),
            seconds: 300.0,
            kind: Kind::Plain,
            separator_to_load: false,
        }
    }

    #[test]
    fn a_computer_never_streams_unless_forced() {
        assert!(holds_in_ram(false, Some(0), 10 * GIB, reserve(true)));
        assert!(holds_in_ram(false, None, 10 * GIB, 0));
        let computer = LoadFacts {
            limited: false,
            available: None,
            kind: Kind::StemFile,
            ..facts()
        };
        assert_eq!(load(computer, 48_000), Load::Ram);
        let forced = LoadFacts {
            forced: true,
            ..computer
        };
        assert_eq!(load(forced, 48_000), Load::StemFile);
        assert_eq!(
            live_stems_why(LiveFacts {
                forced: true,
                ..live_facts(None, 1_000, false)
            }),
            Some(LiveWhy::Forced)
        );
        let computer = LiveFacts {
            limited: false,
            ..live_facts(None, usize::MAX / 64, false)
        };
        assert_eq!(live_stems_why(computer), None);
    }

    /// Live stems of a mix of `frames` frames on a limited device that
    /// allows `available`, no other deck's stems to come.
    fn live_facts(available: Option<u64>, frames: usize, separator_to_load: bool) -> LiveFacts {
        LiveFacts {
            forced: false,
            limited: true,
            available,
            coming: 0,
            frames,
            separator_to_load,
        }
    }

    #[test]
    fn a_deck_that_fits_stays_in_memory_and_one_that_does_not_streams() {
        assert!(holds_in_ram(true, Some(1_000 * MIB), 400 * MIB, 500 * MIB));
        assert!(!holds_in_ram(true, Some(1_000 * MIB), 501 * MIB, 500 * MIB));
        assert!(!holds_in_ram(true, Some(100 * MIB), 400 * MIB, 500 * MIB));
        // Five minutes: the mix is about 110 MB counted at 48 kHz, the stems
        // about 440 MB more.
        assert_eq!(load(facts(), 48_000), Load::Ram, "the mix fits");
        let stems = LoadFacts {
            kind: Kind::StemFile,
            available: Some(1_000 * MIB),
            ..facts()
        };
        assert_eq!(
            load(stems, 48_000),
            Load::StemFile,
            "550 MB leaves less than 700"
        );
        let more = LoadFacts {
            available: Some(1_300 * MIB),
            ..stems
        };
        assert_eq!(load(more, 48_000), Load::Ram);
        let separator = LoadFacts {
            separator_to_load: true,
            ..more
        };
        assert_eq!(
            load(separator, 48_000),
            Load::StemFile,
            "room kept for the separator still to load"
        );
    }

    #[test]
    fn a_plain_track_that_live_stems_will_separate_keeps_its_mix_in_memory() {
        let live = LoadFacts {
            kind: Kind::LiveStems,
            available: Some(10 * MIB),
            ..facts()
        };
        assert_eq!(load(live, 48_000), Load::Ram);
        let five_minutes = 300 * 44_100;
        assert_eq!(
            live_stems_why(live_facts(Some(2 * GIB), five_minutes, true)),
            None
        );
        let short = live_stems_why(live_facts(Some(1_600 * MIB), five_minutes, true));
        assert_eq!(
            short,
            Some(LiveWhy::Short {
                available: 1_600 * MIB,
                coming: 0,
                stems: stems_to_come(five_minutes, 0),
                reserve: LIVE_STEMS_LINE + SEPARATOR_BYTES + WINDOWS_BYTES + NEXT_LOAD_BYTES,
            }),
            "212 MB of stems, the separator's 580, its windows' 64 and the next load's 384 \
             leave less than 700"
        );
        assert_eq!(
            live_stems_why(live_facts(Some(1_600 * MIB), five_minutes, false)),
            None
        );
        let others = LiveFacts {
            coming: 300 * MIB,
            ..live_facts(Some(1_600 * MIB), five_minutes, false)
        };
        assert!(
            live_stems_why(others).is_some(),
            "the other decks' stems still to come are not free"
        );
    }

    #[test]
    fn a_long_four_deck_row_streams_what_would_stop_the_separation() {
        // 2026-12-11, iPad (A14, 4 GB): four decks of a 308 s mix at 48 kHz
        // (226 MiB of live stems each) started with about 1,609 MiB allowed
        // (1,545 after the first window's +64). By the 500 MiB line all four
        // fitted, stayed in memory, and the separator waited under its 700
        // MiB line 30 s before the end: the decks lost their stems.
        let frames = 308 * 48_000;
        let (start, each) = (1_609 * MIB, stems_to_come(frames, 0));
        assert!(holds_in_ram(
            true,
            Some(start - 3 * each),
            each,
            crate::realtime_stems::MIN_AVAILABLE
        ));
        let mut coming = 0;
        let mut streamed = Vec::new();
        for deck in 0..4 {
            let facts = LiveFacts {
                coming,
                ..live_facts(Some(start), frames, false)
            };
            match live_stems_why(facts) {
                Some(_) => streamed.push(deck),
                None => coming += each,
            }
        }
        assert_eq!(
            streamed,
            [2, 3],
            "the last two decks' stems go to flash: room stays for the next load"
        );
        let left = start - coming - WINDOWS_BYTES;
        assert!(
            left >= fades_separate::coreml::MIN_TO_KEEP + NEXT_LOAD_BYTES,
            "{} MiB left: the separator goes on to the end, past the next load",
            left / MIB
        );
    }

    #[test]
    fn the_live_stems_line_is_where_the_separation_stops() {
        const {
            let (app, separator) = (
                crate::realtime_stems::MIN_AVAILABLE,
                fades_separate::coreml::MIN_TO_KEEP,
            );
            assert!(LIVE_STEMS_LINE >= app && LIVE_STEMS_LINE >= separator);
            assert!(LIVE_STEMS_LINE == app || LIVE_STEMS_LINE == separator);
        }
        let text = live_why_text(
            2,
            LiveWhy::Short {
                available: 1_000 * MIB,
                coming: 200 * MIB,
                stems: 226 * MIB,
                reserve: 764 * MIB,
            },
        );
        assert!(
            text.contains("deck 2")
                && text.contains("allows 1000 MiB")
                && text.contains("add 200 MiB")
                && text.contains("take 226 MiB")
                && text.contains("764 MiB must stay free"),
            "{text}"
        );
        assert!(live_why_text(0, LiveWhy::Forced).contains("FADES_STREAM_DECKS=1"));
    }

    #[test]
    fn live_stems_still_to_come_count_what_is_not_separated_yet() {
        assert_eq!(stems_to_come(1_000, 0), 16_000);
        assert_eq!(stems_to_come(1_000, 250), 12_000);
        assert_eq!(stems_to_come(1_000, 4_000), 0, "a last block past the end");
    }

    #[test]
    fn the_separator_counts_only_while_it_is_still_to_load() {
        assert_eq!(reserve(false), LIVE_STEMS_LINE);
        assert_eq!(reserve(true), LIVE_STEMS_LINE + SEPARATOR_BYTES);
        assert_eq!(layer_bytes(1.0, 48_000.0, 5, 4), 48_000 * 40);
        assert_eq!(layer_bytes(-3.0, 48_000.0, 1, 4), 0);
    }

    #[test]
    fn leftovers_go_and_new_names_never_repeat() {
        let dir = tempfile::tempdir().unwrap();
        let a = file_in(dir.path(), "mix");
        let b = file_in(dir.path(), "mix");
        assert_ne!(a, b);
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(dir.path().join("keep.txt"), b"x").unwrap();
        assert_eq!(clear_leftovers(dir.path()), 1);
        assert!(!a.exists() && dir.path().join("keep.txt").exists());
        assert_eq!(clear_leftovers(&dir.path().join("none")), 0);
    }

    #[test]
    fn the_log_text_names_every_counter() {
        let text = log_text(&fades_engine::StreamCounters {
            pools: 2,
            pool_bytes: 30 * MIB,
            misses: 3,
            ..Default::default()
        });
        assert!(
            text.starts_with("streaming: 2 decks (pools 30 MiB)"),
            "{text}"
        );
        assert!(text.contains("misses 3, holds 0"), "{text}");
    }

    #[test]
    fn a_run_reports_the_most_streaming_at_once_and_what_it_added() {
        let c = |pools, files, written, reads, worst| fades_engine::StreamCounters {
            pools,
            pool_bytes: pools * 16 * MIB,
            files,
            file_bytes: files * 226 * MIB,
            written_bytes: written * MIB,
            reads,
            worst_read_us: worst,
            misses: 0,
            holds: reads / 10,
        };
        let base = c(0, 0, 50, 100, 0);
        let mid = during(&base, &base, &c(1, 1, 150, 300, 900));
        let end = during(&base, &mid, &c(0, 0, 350, 600, 400));
        assert_eq!((end.pools, end.files), (1, 1), "the most at once");
        assert_eq!(end.pool_bytes, 16 * MIB);
        assert_eq!(end.file_bytes, 226 * MIB);
        assert_eq!(end.written_bytes, 300 * MIB, "since the run began");
        assert_eq!((end.reads, end.holds), (500, 50));
        assert_eq!(end.worst_read_us, 900);
    }
}
