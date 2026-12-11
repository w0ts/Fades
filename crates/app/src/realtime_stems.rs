//! Realtime stems: separation that starts when a track without stems is
//! loaded and runs ahead of the playhead while the mix plays. The rules here
//! are pure; the worker is in `stem_jobs`, the wiring in `app/live_stems.rs`.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

mod pace;
pub use pace::{
    DeckLead, PACE_LEAD_S, PACE_RECHECK, Pace, STRAIN_FOR, TIGHT_DECKS, Tight, jumped, least_ahead,
    pace, playhead_now, tight,
};
mod spacing;
pub use spacing::{Margin, demand, recent_window_s, spacing, spacing_line};

/// What happens to realtime stems once the whole track is separated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Keep {
    /// Saved like stems made with Generate Stems.
    Save,
    /// Kept in the stem cache, a bounded folder next to the settings.
    #[default]
    Cache,
}

impl Keep {
    pub const ALL: [Self; 2] = [Self::Save, Self::Cache];

    pub fn name(self) -> &'static str {
        match self {
            Self::Save => "Save as stem files",
            Self::Cache => "Keep in the stem cache",
        }
    }
}

pub const DEFAULT_CACHE_GB: u32 = 5;

/// The stem cache's folder.
pub fn cache_dir() -> PathBuf {
    crate::prefs::settings_path().with_file_name("stem-cache")
}

/// What decides whether loading a track starts realtime separation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct Start {
    /// The Realtime Stems setting and the stems feature are on.
    pub enabled: bool,
    /// The model is downloaded and the system can run it.
    pub can_separate: bool,
    /// The deck plays a decoded track of the library, not stems.
    pub plain_track: bool,
    /// Stems were made or found for the track already.
    pub has_stems: bool,
    /// Separation was already started (or tried) for this load.
    pub tried: bool,
    /// The device test's limit lets this deck have live stems
    /// (`device_test::apply`): a deck beyond it plays the plain track.
    pub within_limit: bool,
}

impl Start {
    pub fn starts(self) -> bool {
        self.why_not().is_none()
    }

    /// The first condition that keeps a separation from starting, in words
    /// for the log; `None` when it starts.
    pub fn why_not(self) -> Option<&'static str> {
        if !self.enabled {
            Some("realtime stems are off")
        } else if !self.within_limit {
            Some("outside the live stems decks limit")
        } else if !self.can_separate {
            Some("cannot separate (no model, or not supported)")
        } else if !self.plain_track {
            Some("not a plain library track")
        } else if self.has_stems {
            Some("stems already made, the deck loads them")
        } else if self.tried {
            Some("already tried for this load")
        } else {
            None
        }
    }
}

/// What a deck holds of a track, to say why it is not a plain library track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// No library track (an external file, or a guest).
    NoTrack,
    /// A track, but the deck does not play the whole plain track (it is
    /// loading, or plays stems).
    NotWhole,
    /// The whole plain track.
    Whole,
}

/// Why a deck's track is not a plain library track to separate, for the
/// log: `live` input, a plain load asked for (`!stems_wanted`), or what the
/// deck `held`.
pub fn plain_reason(live: bool, stems_wanted: bool, held: Held) -> &'static str {
    match (live, stems_wanted, held) {
        (true, _, _) => "live input",
        (_, false, _) => "plain load asked",
        (_, _, Held::NoTrack) => "no library track (external file or guest)",
        (_, _, Held::NotWhole) => {
            "the deck does not play the whole plain track (loading, or stems)"
        }
        (_, _, Held::Whole) => "not a plain library track",
    }
}

/// Whether a separation that would start is held back to spare memory, on a
/// device that stops the app by its footprint. Each deck with stems holds
/// them whole (four times the track's decoded audio), so a deck that does
/// not play waits for its turn: it starts when it plays, or at once when no
/// other deck is separating. Nothing starts when the system allows less than
/// `MIN_AVAILABLE` more (`None`: it does not tell, so no device like that).
pub fn holds_start(
    limited: bool,
    plays: bool,
    others_separating: bool,
    available: Option<u64>,
) -> bool {
    limited && ((!plays && others_separating) || available.is_some_and(|a| a < MIN_AVAILABLE))
}

/// Under this much memory left (bytes), the same line as the capability
/// `RESERVE_MIB` (500: 700 before the stems were stored as `i16`, which cut
/// a stemmed deck from about 485 to about 243 MiB and the end-of-track spike
/// from about 720 to about 150 MiB, the latter unmeasured on a device), on a limited device, no separation
/// starts and the stems of decks that do not play are given back.
pub const MIN_AVAILABLE: u64 = 500 << 20;

/// Whether the memory left is so low that stems of idle decks go.
pub fn memory_tight(limited: bool, available: Option<u64>) -> bool {
    limited && available.is_some_and(|a| a < MIN_AVAILABLE)
}

/// What decides whether loading a track separates its stems again, in the
/// background, while the deck plays the stems it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Refresh {
    /// The Realtime Stems setting and the stems feature are on, the model
    /// is downloaded and the system can run it.
    pub can_separate: bool,
    /// The deck loads stems Fades made with an earlier separation
    /// (`stems::stale`): never another application's.
    pub stale: bool,
    /// The track is separating already (queued, or on a deck).
    pub separating: bool,
}

impl Refresh {
    /// Without the model, the stale stems are played and nothing is
    /// separated.
    pub fn starts(self) -> bool {
        self.can_separate && self.stale && !self.separating
    }
}

/// Whether the track a deck loads or plays will have stems, from the moment
/// it starts loading, so that the stems' controls have their place before
/// the stems are there: it loads from a stem file (its own, or stems made
/// earlier, `stem_file`), or separation will start for it (`separation`,
/// whose `plain_track` does not wait for the deck to play the whole
/// track). False once separation was tried and gave none.
pub fn stems_coming(stem_file: bool, separation: Start) -> bool {
    stem_file || separation.starts()
}

/// What the worker knows of a realtime job when choosing what to separate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Need {
    /// Seconds of stems ready ahead of the playhead (of the deck that needs
    /// them soonest).
    pub lead_s: f64,
    /// How fast that deck moves through the track (0 when paused).
    pub speed: f64,
    /// Windows still to separate.
    pub left: usize,
}

/// How long a paused deck counts as playing in: it gets its stems after the
/// playing decks that need theirs within this many seconds.
const PAUSED_GRACE_S: f64 = 20.0;

impl Need {
    /// Seconds until the playhead reaches the end of the ready stems.
    pub fn deadline_s(self) -> f64 {
        if self.speed > 1e-3 {
            self.lead_s / self.speed
        } else {
            self.lead_s + PAUSED_GRACE_S
        }
    }
}

/// The job to give the next window to: the one whose playhead runs out of
/// stems first. Jobs with nothing left are skipped.
pub fn pick(needs: &[Need]) -> Option<usize> {
    needs
        .iter()
        .enumerate()
        .filter(|(_, n)| n.left > 0)
        .min_by(|(_, a), (_, b)| a.deadline_s().total_cmp(&b.deadline_s()))
        .map(|(i, _)| i)
}

/// A file in the stem cache.
#[derive(Debug, Clone, PartialEq)]
pub struct Cached {
    pub path: PathBuf,
    pub bytes: u64,
    pub used: SystemTime,
}

/// The files to remove so the cache fits `limit` bytes: the least recently
/// used first.
pub fn evict(mut files: Vec<Cached>, limit: u64) -> Vec<PathBuf> {
    let mut total: u64 = files.iter().map(|f| f.bytes).sum();
    files.sort_by_key(|f| f.used);
    files
        .into_iter()
        .take_while(|f| {
            let over = total > limit;
            total = total.saturating_sub(f.bytes);
            over
        })
        .map(|f| f.path)
        .collect()
}

/// The stem files in the cache folder (and its sub-folders).
pub fn cached_files(dir: &Path) -> Vec<Cached> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                dirs.push(path);
            } else if fades_formats::bstem::is_own_stem_file(&path) {
                out.push(Cached {
                    bytes: meta.len(),
                    used: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    path,
                });
            }
        }
    }
    out
}

/// Keeps the cache under `limit` bytes.
pub fn trim_cache(dir: &Path, limit: u64) {
    for path in evict(cached_files(dir), limit) {
        if let Err(e) = std::fs::remove_file(&path) {
            log::warn!("stem cache: cannot remove {}: {e}", path.display());
        }
    }
}

/// Removes every stem file from the cache, off the UI thread (a big cache
/// takes a while), and says so when it is done.
pub fn clear_cache_later() {
    std::thread::spawn(|| {
        let dir = cache_dir();
        trim_cache(&dir, 0);
        let left = cached_files(&dir).len();
        if left == 0 {
            crate::toast::info(crate::i18n::tr("Stem cache cleared."));
        } else {
            crate::toast::warning(crate::i18n::tr("Some stem files could not be removed."));
        }
    });
}

/// Marks a cached stem file as just used, so it is removed last.
pub fn touch(file: &Path) {
    if !file.starts_with(cache_dir()) {
        return;
    }
    let touched = std::fs::File::options()
        .append(true)
        .open(file)
        .and_then(|f| f.set_modified(SystemTime::now()));
    if let Err(e) = touched {
        log::warn!("stem cache: cannot mark {} as used: {e}", file.display());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_limited_device_separates_for_the_deck_that_plays_and_keeps_its_memory() {
        use super::{holds_start, memory_tight};
        const GB: u64 = 1 << 30;
        assert!(
            !holds_start(false, false, true, Some(0)),
            "computers never wait"
        );
        assert!(
            holds_start(true, false, true, Some(2 * GB)),
            "idle deck, another separating"
        );
        assert!(
            !holds_start(true, false, false, Some(2 * GB)),
            "idle but alone: it gets a lead"
        );
        assert!(
            !holds_start(true, true, true, Some(2 * GB)),
            "the deck that plays goes first"
        );
        assert!(
            holds_start(true, true, false, Some(400 << 20)),
            "nothing starts when memory is low"
        );
        assert!(!holds_start(true, true, false, None));
        assert!(memory_tight(true, Some(499 << 20)) && !memory_tight(true, Some(500 << 20)));
        assert!(!memory_tight(false, Some(0)));
    }

    use super::*;
    use std::time::Duration;

    #[test]
    fn separation_starts_only_for_a_plain_track_without_stems() {
        let all = Start {
            enabled: true,
            can_separate: true,
            plain_track: true,
            has_stems: false,
            tried: false,
            within_limit: true,
        };
        assert!(all.starts());
        for off in [
            Start {
                enabled: false,
                ..all
            },
            Start {
                can_separate: false,
                ..all
            },
            Start {
                plain_track: false,
                ..all
            },
            Start {
                has_stems: true,
                ..all
            },
            Start { tried: true, ..all },
            Start {
                within_limit: false,
                ..all
            },
        ] {
            assert!(!off.starts(), "{off:?}");
        }
    }

    #[test]
    fn stale_stems_are_separated_again_only_with_the_model_and_once() {
        let all = Refresh {
            can_separate: true,
            stale: true,
            separating: false,
        };
        assert!(all.starts());
        let none = [
            (
                "the setting or the feature off, no model, or a system that cannot run it",
                Refresh {
                    can_separate: false,
                    ..all
                },
            ),
            (
                "current stems, or another application's",
                Refresh {
                    stale: false,
                    ..all
                },
            ),
            (
                "separating already",
                Refresh {
                    separating: true,
                    ..all
                },
            ),
        ];
        for (what, refresh) in none {
            assert!(!refresh.starts(), "{what}");
        }
    }

    #[test]
    fn why_not_names_the_first_failing_condition() {
        let all = Start {
            enabled: true,
            can_separate: true,
            plain_track: true,
            has_stems: false,
            tried: false,
            within_limit: true,
        };
        assert_eq!(all.why_not(), None);
        let none = Start::default();
        let steps = [
            (none, "realtime stems are off"),
            (
                Start {
                    enabled: true,
                    ..none
                },
                "outside the live stems decks limit",
            ),
            (
                Start {
                    enabled: true,
                    within_limit: true,
                    ..none
                },
                "cannot separate (no model, or not supported)",
            ),
            (
                Start {
                    can_separate: true,
                    enabled: true,
                    within_limit: true,
                    ..none
                },
                "not a plain library track",
            ),
            (
                Start {
                    has_stems: true,
                    tried: true,
                    ..all
                },
                "stems already made, the deck loads them",
            ),
            (Start { tried: true, ..all }, "already tried for this load"),
        ];
        for (start, reason) in steps {
            assert_eq!(start.why_not(), Some(reason));
            assert!(!start.starts(), "{reason}");
        }
    }

    #[test]
    fn starts_agrees_with_why_not_for_every_combination() {
        for bits in 0u8..64 {
            let on = |n: u8| bits & (1 << n) != 0;
            let start = Start {
                enabled: on(0),
                can_separate: on(1),
                plain_track: on(2),
                has_stems: on(3),
                tried: on(4),
                within_limit: on(5),
            };
            assert_eq!(start.starts(), start.why_not().is_none(), "{start:?}");
            assert_eq!(start.starts(), bits == 0b10_0111, "{start:?}");
        }
    }

    #[test]
    fn a_track_that_is_not_plain_says_why() {
        let reason = |live, wanted, held| plain_reason(live, wanted, held);
        assert_eq!(reason(true, true, Held::Whole), "live input");
        assert_eq!(reason(false, false, Held::Whole), "plain load asked");
        assert_eq!(
            reason(false, true, Held::NoTrack),
            "no library track (external file or guest)"
        );
        assert!(reason(false, true, Held::NotWhole).contains("whole plain track"));
        assert_eq!(
            reason(false, true, Held::Whole),
            "not a plain library track"
        );
    }

    #[test]
    fn stems_come_from_a_stem_file_or_a_separation_that_will_start() {
        let will = Start {
            enabled: true,
            can_separate: true,
            plain_track: true,
            has_stems: false,
            tried: false,
            within_limit: true,
        };
        assert!(stems_coming(true, Start::default()), "a stem file");
        assert!(stems_coming(false, will), "separation will start");
        assert!(!stems_coming(false, Start::default()), "neither");
        let none = [
            (
                "the setting or the feature off",
                Start {
                    enabled: false,
                    ..will
                },
            ),
            (
                "no model",
                Start {
                    can_separate: false,
                    ..will
                },
            ),
            (
                "loaded as a track, or live",
                Start {
                    plain_track: false,
                    ..will
                },
            ),
            (
                "tried: refused, or stems broke off",
                Start {
                    tried: true,
                    ..will
                },
            ),
            (
                "the deck is over the device's limit",
                Start {
                    within_limit: false,
                    ..will
                },
            ),
        ];
        for (what, start) in none {
            assert!(!stems_coming(false, start), "{what}");
        }
    }

    #[test]
    fn the_deck_running_out_first_goes_first() {
        let playing = |lead_s, speed| Need {
            lead_s,
            speed,
            left: 3,
        };
        assert_eq!(pick(&[]), None);
        assert_eq!(pick(&[playing(10.0, 1.0), playing(4.0, 1.0)]), Some(1));
        assert_eq!(
            pick(&[playing(10.0, 2.0), playing(6.0, 1.0)]),
            Some(0),
            "10 s at double speed run out in 5 s, before 6 s"
        );
        assert_eq!(
            pick(&[playing(14.0, 2.0), playing(6.0, 1.0)]),
            Some(1),
            "14 s at double speed last 7 s, longer than 6 s"
        );
        assert_eq!(
            pick(&[playing(0.0, 0.0), playing(15.0, 1.0)]),
            Some(1),
            "a paused deck waits for a playing one close to its end"
        );
        assert_eq!(pick(&[playing(0.0, 0.0), playing(60.0, 1.0)]), Some(0));
        let done = Need {
            left: 0,
            ..playing(0.0, 1.0)
        };
        assert_eq!(pick(&[done, playing(99.0, 1.0)]), Some(1));
        assert_eq!(pick(&[done]), None);
    }

    #[test]
    fn the_cache_drops_the_least_recently_used_first() {
        let at = |s| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        let file = |name: &str, bytes, used| Cached {
            path: PathBuf::from(name),
            bytes,
            used: at(used),
        };
        let files = vec![
            file("new", 40, 30),
            file("old", 40, 10),
            file("mid", 40, 20),
        ];
        assert_eq!(evict(files.clone(), 120), Vec::<PathBuf>::new());
        assert_eq!(evict(files.clone(), 100), vec![PathBuf::from("old")]);
        assert_eq!(
            evict(files.clone(), 40),
            vec![PathBuf::from("old"), PathBuf::from("mid")]
        );
        assert_eq!(evict(files, 0).len(), 3);
    }

    #[test]
    fn the_cache_is_read_from_its_folder() {
        let dir = std::env::temp_dir().join(format!("fades-stem-cache-{}", std::process::id()));
        let sub = dir.join("AB");
        std::fs::create_dir_all(&sub).unwrap();
        let ext = fades_formats::bstem::EXTENSION;
        std::fs::write(sub.join(format!("one.{ext}")), [0u8; 10]).unwrap();
        std::fs::write(dir.join(format!("two.{ext}")), [0u8; 30]).unwrap();
        std::fs::write(dir.join("notes.txt"), [0u8; 99]).unwrap();
        let older = std::fs::File::options()
            .append(true)
            .open(dir.join(format!("two.{ext}")))
            .unwrap();
        older
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(5))
            .unwrap();
        let mut found = cached_files(&dir);
        found.sort_by_key(|c| c.bytes);
        assert_eq!(found.iter().map(|c| c.bytes).collect::<Vec<_>>(), [10, 30]);
        trim_cache(&dir, 15);
        let left = cached_files(&dir);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].bytes, 10, "the older file went");
        trim_cache(&dir, 0);
        assert!(
            cached_files(&dir).is_empty(),
            "a limit of nothing clears it"
        );
        assert!(dir.join("notes.txt").exists(), "other files stay");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
