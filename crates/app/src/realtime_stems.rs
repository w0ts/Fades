//! Realtime stems: separation that starts when a track without stems is
//! loaded and runs ahead of the playhead while the mix plays. The rules here
//! are pure; the worker is in `stem_jobs`, the wiring in `app/live_stems.rs`.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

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
}

impl Start {
    pub fn starts(self) -> bool {
        self.enabled && self.can_separate && self.plain_track && !self.has_stems && !self.tried
    }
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
    fn stems_come_from_a_stem_file_or_a_separation_that_will_start() {
        let will = Start {
            enabled: true,
            can_separate: true,
            plain_track: true,
            has_stems: false,
            tried: false,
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
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
