//! The date playlists the USB export adds: the tracks going out,
//! grouped by when they were imported and when they were released, one playlist per
//! calendar window of 3, 6 or 12 months:
//!
//! ```text
//! Dates/
//!     Imported/
//!         imported-2026-07 to 09
//!         imported-2026-04 to 06
//!     Released/
//!         released-2026
//! ```
//!
//! Newest window first, newest track first in each; undated tracks are left out. They are
//! made at export time from the exported tracks: nothing is written to the library. The
//! window rules are the library's (`date_lists`); the choices (window size per kind, or off,
//! and the names' prefixes) are kept with the page's other choices.

use crate::addon::library::date_lists::{
    DateKind, Day, ROOT_FOLDER, WINDOW_MONTHS, parse_day, windows_for,
};
use fades_usb::m3u::{PlaylistKey, Playlists};
use serde_json::Value;

/// Window size per kind in months (0: no lists) and the names' prefixes. The field names
/// are the ones the app saved its date-list choices under, so those carry over as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateLists {
    pub imported_months: u32,
    pub released_months: u32,
    pub imported_prefix: String,
    pub released_prefix: String,
}

impl Default for DateLists {
    fn default() -> Self {
        let months = |k: DateKind| k.default_months().unwrap_or(0);
        Self {
            imported_months: months(DateKind::Imported),
            released_months: months(DateKind::Released),
            imported_prefix: DateKind::Imported.default_prefix().into(),
            released_prefix: DateKind::Released.default_prefix().into(),
        }
    }
}

impl DateLists {
    /// Read field by field; a missing or unreadable field is the default.
    pub fn read(v: &Value) -> Self {
        let base = Self::default();
        let months = |key: &str, or: u32| {
            v.get(key)
                .and_then(Value::as_u64)
                .and_then(|m| u32::try_from(m).ok())
                .unwrap_or(or)
        };
        let prefix =
            |key: &str, or: &str| v.get(key).and_then(Value::as_str).unwrap_or(or).to_owned();
        Self {
            imported_months: months("imported_months", base.imported_months),
            released_months: months("released_months", base.released_months),
            imported_prefix: prefix("imported_prefix", &base.imported_prefix),
            released_prefix: prefix("released_prefix", &base.released_prefix),
        }
    }

    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "imported_months": self.imported_months,
            "released_months": self.released_months,
            "imported_prefix": self.imported_prefix,
            "released_prefix": self.released_prefix,
        })
    }

    /// A kind's window size; an unknown size means off.
    pub fn months(&self, kind: DateKind) -> Option<u32> {
        let m = match kind {
            DateKind::Imported => self.imported_months,
            DateKind::Released => self.released_months,
        };
        WINDOW_MONTHS.contains(&m).then_some(m)
    }

    pub fn months_mut(&mut self, kind: DateKind) -> &mut u32 {
        match kind {
            DateKind::Imported => &mut self.imported_months,
            DateKind::Released => &mut self.released_months,
        }
    }

    pub fn prefix(&self, kind: DateKind) -> &str {
        match kind {
            DateKind::Imported => &self.imported_prefix,
            DateKind::Released => &self.released_prefix,
        }
    }

    pub fn prefix_mut(&mut self, kind: DateKind) -> &mut String {
        match kind {
            DateKind::Imported => &mut self.imported_prefix,
            DateKind::Released => &mut self.released_prefix,
        }
    }
}

/// How a window size reads in the menu (0: off).
pub fn months_label(months: u32) -> &'static str {
    match months {
        3 => "3 months",
        6 => "6 months",
        12 => "Years",
        _ => "Off",
    }
}

/// When a track was imported and released, each when it names a whole day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrackDates {
    pub imported: Option<Day>,
    pub released: Option<Day>,
}

impl TrackDates {
    /// From the library's stored dates ("2023/12/29").
    pub fn parse(import_date: &str, release_date: &str) -> Self {
        Self {
            imported: parse_day(import_date),
            released: parse_day(release_date),
        }
    }

    fn of(self, kind: DateKind) -> Option<Day> {
        match kind {
            DateKind::Imported => self.imported,
            DateKind::Released => self.released,
        }
    }
}

/// The date playlists of the tracks at `paths` (their `dates` alongside): Imported then
/// Released, each newest window first, its tracks newest first (then by path, as TK).
pub fn plan(paths: &[&str], dates: &[TrackDates], choices: &DateLists) -> Playlists {
    let mut out = Vec::new();
    for kind in DateKind::ALL {
        let Some(months) = choices.months(kind) else {
            continue;
        };
        let dated: Vec<(Day, &str, usize)> = dates
            .iter()
            .zip(paths)
            .enumerate()
            .filter_map(|(i, (d, path))| Some((d.of(kind)?, *path, i)))
            .collect();
        let days: Vec<Day> = dated.iter().map(|(d, ..)| *d).collect();
        for window in windows_for(&days, months) {
            let mut members: Vec<&(Day, &str, usize)> = dated
                .iter()
                .filter(|(d, ..)| window.start <= *d && *d < window.end)
                .collect();
            members.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
            let key = PlaylistKey {
                folders: vec![ROOT_FOLDER.to_owned(), kind.folder().to_owned()],
                name: format!("{}{}", choices.prefix(kind), window.name),
            };
            out.push((key, members.iter().map(|(.., i)| *i).collect()));
        }
    }
    out
}

/// `playlists` with the date playlists after them; one with the place of a playlist already
/// there is left out, so a list of the user's own wins.
pub fn with_date_playlists(
    playlists: &Playlists,
    paths: &[&str],
    dates: &[TrackDates],
    choices: &DateLists,
) -> Playlists {
    let dated = plan(paths, dates, choices)
        .into_iter()
        .filter(|(key, _)| !playlists.iter().any(|(k, _)| k == key));
    playlists.iter().cloned().chain(dated).collect()
}

#[cfg(test)]
#[path = "dates_tests.rs"]
mod tests;
