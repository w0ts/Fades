//! Which of the two separation models a run uses: the long one (7.8 s
//! window, the one computers always use) or the short one (3.9 s window,
//! for an iOS device with little memory). The window decides how much memory
//! one separation peaks at: about 1.7 GB with the long model, about 1.2 GB
//! with the short one (measured on the Mac, graph optimisation off).

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

use crate::chunks::{self, Geometry};
use crate::model::{self, Download};

/// Physical memory from which Auto picks the long model on iOS. The long
/// model peaks near 1.7 GB, plus about 0.4 GB of sum buffer for a 5 minute
/// track, and an iOS app is stopped well below the device's memory (the
/// 8 GB iPhone 16 Pro at 3.5 GB, measured 2026-12-07: with the long model
/// the first realtime separation took the footprint from 0.9 to 1.9 GB on
/// top of the deck and the background work): so 10 GB, which only the 12 and
/// 16 GB iPads reach.
pub const BEST_MIN_MEMORY: u64 = 10 << 30;

/// What the user asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Preference {
    /// The long model when the device has `BEST_MIN_MEMORY`, else the short.
    #[default]
    Auto,
    /// The short window: less memory, a little less exact.
    Fast,
    /// The long window.
    Best,
}

impl Preference {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Fast, Self::Best];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Fast => "Fast",
            Self::Best => "Best",
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::Fast => 1,
            Self::Best => 2,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Fast,
            2 => Self::Best,
            _ => Self::Auto,
        }
    }
}

/// The model and window a separation runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Long,
    Short,
}

impl Quality {
    /// The window's sizes.
    pub const fn geometry(self) -> Geometry {
        match self {
            Self::Long => chunks::LONG,
            Self::Short => chunks::SHORT,
        }
    }

    /// The model's file name, as published on the models release.
    pub const fn model_file(self) -> &'static str {
        match self {
            Self::Long => model::DESKTOP_MODEL_FILE,
            Self::Short => model::IOS_MODEL_FILE,
        }
    }

    pub const fn model_sha256(self) -> &'static str {
        match self {
            Self::Long => model::DESKTOP_MODEL_SHA256,
            Self::Short => model::IOS_MODEL_SHA256,
        }
    }

    pub const fn model_size(self) -> u64 {
        match self {
            Self::Long => model::DESKTOP_MODEL_SIZE,
            Self::Short => model::IOS_MODEL_SIZE,
        }
    }

    /// The quality whose model file `path` is, by its name.
    pub fn of_file(path: &std::path::Path) -> Option<Self> {
        [Self::Long, Self::Short]
            .into_iter()
            .find(|q| path.file_name().is_some_and(|n| n == q.model_file()))
    }

    /// The model file to download, from `url`.
    pub fn download(self, url: &str) -> Download<'_> {
        Download {
            url,
            sha256: self.model_sha256(),
            size: self.model_size(),
        }
    }
}

/// The quality for a device with `memory` bytes of physical memory.
pub const fn choose(preference: Preference, memory: u64) -> Quality {
    match preference {
        Preference::Best => Quality::Long,
        Preference::Auto if memory >= BEST_MIN_MEMORY => Quality::Long,
        Preference::Auto | Preference::Fast => Quality::Short,
    }
}

/// The quality `preference` gives on this system: on iOS from the device's
/// memory, everywhere else the long model, whatever is asked.
pub fn resolve(preference: Preference) -> Quality {
    #[cfg(target_os = "ios")]
    {
        choose(preference, crate::runtime::physical_memory())
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = preference;
        Quality::Long
    }
}

static PREFERENCE: AtomicU8 = AtomicU8::new(0);

/// Sets what the user asked for (the app calls this when its setting
/// loads or changes).
pub fn set_preference(preference: Preference) {
    PREFERENCE.store(preference.code(), Ordering::Relaxed);
}

/// What the user asked for.
pub fn preference() -> Preference {
    Preference::from_code(PREFERENCE.load(Ordering::Relaxed))
}

/// The quality new separations use now.
pub fn quality() -> Quality {
    resolve(preference())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn auto_picks_by_memory() {
        assert_eq!(choose(Preference::Auto, 4 * GIB), Quality::Short);
        assert_eq!(choose(Preference::Auto, 10 * GIB - 1), Quality::Short);
        assert_eq!(choose(Preference::Auto, 8 * GIB), Quality::Short);
        assert_eq!(choose(Preference::Auto, 10 * GIB), Quality::Long);
        assert_eq!(choose(Preference::Auto, 16 * GIB), Quality::Long);
        assert_eq!(choose(Preference::Auto, 0), Quality::Short, "unknown");
    }

    #[test]
    fn the_user_overrides_the_memory() {
        for memory in [2 * GIB, 8 * GIB, 64 * GIB] {
            assert_eq!(choose(Preference::Fast, memory), Quality::Short);
            assert_eq!(choose(Preference::Best, memory), Quality::Long);
        }
    }

    #[test]
    fn each_quality_has_its_own_window_and_model() {
        assert_eq!(Quality::Long.geometry(), chunks::LONG);
        assert_eq!(Quality::Short.geometry(), chunks::SHORT);
        assert_ne!(Quality::Long.model_file(), Quality::Short.model_file());
        assert_ne!(Quality::Long.model_sha256(), Quality::Short.model_sha256());
        let short = Quality::Short.download("https://example.test/m.onnx");
        assert_eq!(short.sha256, Quality::Short.model_sha256());
        assert_eq!(short.size, Quality::Short.model_size());
    }

    #[test]
    fn a_model_file_names_its_quality() {
        let at = |q: Quality| std::path::Path::new("/models").join(q.model_file());
        assert_eq!(Quality::of_file(&at(Quality::Long)), Some(Quality::Long));
        assert_eq!(Quality::of_file(&at(Quality::Short)), Some(Quality::Short));
        assert_eq!(
            Quality::of_file(std::path::Path::new("/x/other.onnx")),
            None
        );
    }

    #[test]
    fn computers_always_use_the_long_model() {
        for p in Preference::ALL {
            if !cfg!(target_os = "ios") {
                assert_eq!(resolve(p), Quality::Long);
            }
        }
    }

    #[test]
    fn the_preference_is_kept_and_read_back() {
        for p in Preference::ALL {
            assert_eq!(Preference::from_code(p.code()), p);
        }
        assert_eq!(Preference::from_code(9), Preference::Auto);
    }
}
