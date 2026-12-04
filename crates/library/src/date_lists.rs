//! Date windows: tracks grouped by when they were imported or released,
//! one calendar window of 3, 6 or 12 months at a time, newest first:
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
//! A window's name is its first month and its last, two-digit months so
//! names sort in date order ("2026-07 to 09"), or only the year for a
//! window of 12 months ("2026"); a kind's prefix goes before it.
//!
//! Earlier versions kept these windows in the library as smartlists under
//! a "Dates" folder. [`Library::remove_date_lists`] takes those out once:
//! only the lists with a window's name and its query, then the folders
//! left empty. Anything else in the folders stays.

use crate::{Library, NodeKind, Result};

pub const ROOT_FOLDER: &str = "Dates";

/// The window sizes offered, in months.
pub const WINDOW_MONTHS: [u32; 3] = [3, 6, 12];

/// The `meta` key set once the lists of earlier versions are removed.
const REMOVED_KEY: &str = "date_lists_removed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateKind {
    Imported,
    Released,
}

impl DateKind {
    pub const ALL: [Self; 2] = [Self::Imported, Self::Released];

    pub fn folder(self) -> &'static str {
        match self {
            Self::Imported => "Imported",
            Self::Released => "Released",
        }
    }

    fn field(self) -> &'static str {
        match self {
            Self::Imported => "IMPORTDATE",
            Self::Released => "RELEASEDATE",
        }
    }

    pub fn default_prefix(self) -> &'static str {
        match self {
            Self::Imported => "imported-",
            Self::Released => "released-",
        }
    }

    /// Release dates are often only a year, so Released starts off.
    pub fn default_months(self) -> Option<u32> {
        match self {
            Self::Imported => Some(3),
            Self::Released => None,
        }
    }
}

/// A day as (year, month, day).
pub type Day = (i32, u32, u32);

/// One calendar window: its first day and the first day of the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub start: Day,
    pub end: Day,
    pub name: String,
}

/// A stored date ("2023/12/29") when it names a whole day after 1900.
pub fn parse_day(text: &str) -> Option<Day> {
    let mut parts = text.trim().split('/');
    let y: i32 = parts.next()?.trim().parse().ok()?;
    let m: u32 = parts.next()?.trim().parse().ok()?;
    let d: u32 = parts.next()?.trim().parse().ok()?;
    let valid = y > 1900 && (1..=12).contains(&m) && (1..=days_in(y, m)).contains(&d);
    (valid && parts.next().is_none()).then_some((y, m, d))
}

fn days_in(y: i32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn add_months((y, m, _): Day, months: u32) -> Day {
    let index = i64::from(y) * 12 + i64::from(m) - 1 + i64::from(months);
    ((index / 12) as i32, (index % 12) as u32 + 1, 1)
}

fn day_before((y, m, d): Day) -> Day {
    if d > 1 {
        (y, m, d - 1)
    } else if m > 1 {
        (y, m - 1, days_in(y, m - 1))
    } else {
        (y - 1, 12, 31)
    }
}

fn iso((y, m, d): Day) -> String {
    format!("{y:04}-{m:02}-{d:02}")
}

/// The window of `months` (3, 6 or 12) holding `day`: quarters, halves, years.
pub fn window_of(day: Day, months: u32) -> Window {
    let months = if WINDOW_MONTHS.contains(&months) {
        months
    } else {
        12
    };
    let first = (day.1 - 1) / months * months + 1;
    let start = (day.0, first, 1);
    let end = add_months(start, months);
    let name = if months == 12 {
        format!("{}", start.0)
    } else {
        let last = (end.1 + 10) % 12 + 1;
        format!("{}-{:02} to {last:02}", start.0, start.1)
    };
    Window { start, end, name }
}

/// The windows holding at least one of `days`, newest first.
pub fn windows_for(days: &[Day], months: u32) -> Vec<Window> {
    let mut out: Vec<Window> = Vec::new();
    for &d in days {
        let w = window_of(d, months);
        if !out.iter().any(|o| o.start == w.start) {
            out.push(w);
        }
    }
    out.sort_by_key(|w| std::cmp::Reverse(w.start));
    out
}

/// The smartlist query earlier versions kept for `kind` within `window`:
/// after the day before it starts, before the next window starts.
fn range_query(kind: DateKind, window: &Window) -> String {
    let field = kind.field();
    format!(
        "${field} > {} & ${field} < {}",
        iso(day_before(window.start)),
        iso(window.end)
    )
}

/// The end of `name`, its last `len` bytes, when it has that many.
fn tail(name: &str, len: usize) -> Option<&str> {
    name.len().checked_sub(len).and_then(|at| name.get(at..))
}

/// The window a list's name ends with ("…2026-07 to 09", "…2026").
fn window_named(name: &str) -> Option<Window> {
    months_named(name).or_else(|| {
        let year: i32 = tail(name, 4)?.parse().ok()?;
        Some(window_of((year, 1, 1), 12))
    })
}

/// A quarter or half a name ends with ("…2026-07 to 09").
fn months_named(name: &str) -> Option<Window> {
    let tail = tail(name, 13)?;
    let (y, rest) = tail.split_once('-')?;
    let (first, last) = rest.split_once(" to ")?;
    let (y, first, last): (i32, u32, u32) =
        (y.parse().ok()?, first.parse().ok()?, last.parse().ok()?);
    if !(1..=12).contains(&first) || !(1..=12).contains(&last) {
        return None;
    }
    let months = (last + 12 - first) % 12 + 1;
    let w = window_of((y, first, 1), months);
    (months != 12 && w.name == tail).then_some(w)
}

/// Is this a list earlier versions kept for `kind`: a smartlist with a
/// window's name (after any prefix) and that window's query?
pub fn is_generated(kind: DateKind, node_kind: NodeKind, name: &str, query: Option<&str>) -> bool {
    node_kind == NodeKind::Smartlist
        && window_named(name).is_some_and(|w| query == Some(range_query(kind, &w).as_str()))
}

impl Library {
    /// Removes, once per library, the date lists earlier versions kept:
    /// the generated lists in "Dates/Imported" and "Dates/Released", then
    /// those folders and "Dates" when nothing else is left in them. Returns
    /// how many lists went; 0 on every later call.
    pub fn remove_date_lists(&mut self) -> Result<usize> {
        let done: Option<String> = rusqlite::OptionalExtension::optional(self.conn.query_row(
            "SELECT value FROM meta WHERE key = ?1",
            [REMOVED_KEY],
            |r| r.get(0),
        ))?;
        if done.is_some() {
            return Ok(0);
        }
        let removed = self.remove_generated()?;
        self.conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, '1')",
            [REMOVED_KEY],
        )?;
        Ok(removed)
    }

    fn remove_generated(&mut self) -> Result<usize> {
        let nodes = self.nodes()?;
        let folder_in = |parent: Option<i64>, name: &str| {
            nodes
                .iter()
                .find(|n| n.parent == parent && n.kind == NodeKind::Folder && n.name == name)
                .map(|n| n.id)
        };
        let Some(root) = folder_in(None, ROOT_FOLDER) else {
            return Ok(0);
        };
        let mut removed = 0;
        let mut emptied = 0;
        for kind in DateKind::ALL {
            let Some(folder) = folder_in(Some(root), kind.folder()) else {
                continue;
            };
            let children: Vec<&crate::Node> =
                nodes.iter().filter(|n| n.parent == Some(folder)).collect();
            let ours: Vec<i64> = children
                .iter()
                .filter(|n| is_generated(kind, n.kind, &n.name, n.query.as_deref()))
                .map(|n| n.id)
                .collect();
            for id in &ours {
                self.delete_node(*id)?;
            }
            removed += ours.len();
            if ours.len() == children.len() {
                self.delete_node(folder)?;
                emptied += 1;
            }
        }
        let left = nodes.iter().filter(|n| n.parent == Some(root)).count();
        if left == emptied {
            self.delete_node(root)?;
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_quarters_halves_and_years() {
        let q = window_of((2026, 8, 14), 3);
        assert_eq!(
            (q.start, q.end, q.name.as_str()),
            ((2026, 7, 1), (2026, 10, 1), "2026-07 to 09")
        );
        let q4 = window_of((2025, 12, 31), 3);
        assert_eq!((q4.end, q4.name.as_str()), ((2026, 1, 1), "2025-10 to 12"));
        let h = window_of((2026, 2, 1), 6);
        assert_eq!(h.name, "2026-01 to 06");
        let y = window_of((2024, 5, 5), 12);
        assert_eq!((y.end, y.name.as_str()), ((2025, 1, 1), "2024"));
    }

    #[test]
    fn the_query_has_no_or_equal() {
        let w = window_of((2026, 4, 2), 3);
        assert_eq!(
            range_query(DateKind::Imported, &w),
            "$IMPORTDATE > 2026-03-31 & $IMPORTDATE < 2026-07-01"
        );
        let jan = window_of((2026, 1, 2), 12);
        assert_eq!(
            range_query(DateKind::Released, &jan),
            "$RELEASEDATE > 2025-12-31 & $RELEASEDATE < 2027-01-01"
        );
        assert!(crate::smart::Query::parse(&range_query(DateKind::Imported, &w)).is_ok());
    }

    #[test]
    fn only_whole_days_after_1900_count() {
        assert_eq!(parse_day("2023/12/29"), Some((2023, 12, 29)));
        assert_eq!(parse_day("2023/2/3"), Some((2023, 2, 3)));
        assert_eq!(parse_day("2023"), None);
        assert_eq!(parse_day("1900/1/1"), None);
        assert_eq!(parse_day("2023/2/30"), None);
        assert_eq!(parse_day(""), None);
    }

    #[test]
    fn windows_are_listed_newest_first_once_each() {
        let days = [(2026, 8, 1), (2025, 1, 9), (2026, 7, 30)];
        let names: Vec<String> = windows_for(&days, 3).into_iter().map(|w| w.name).collect();
        assert_eq!(names, ["2026-07 to 09", "2025-01 to 03"]);
    }

    #[test]
    fn a_generated_list_has_a_window_name_and_its_query() {
        let q = window_of((2026, 8, 1), 3);
        let query = range_query(DateKind::Imported, &q);
        let smart = NodeKind::Smartlist;
        let ours =
            |name: &str, query: &str| is_generated(DateKind::Imported, smart, name, Some(query));
        assert!(ours("imported-2026-07 to 09", &query));
        assert!(ours("my own-2026-07 to 09", &query), "any prefix");
        assert!(ours("2026-07 to 09", &query), "no prefix");
        assert!(!ours("imported-2026-07 to 09", "$IMPORTDATE > 2026-01-01"));
        assert!(!ours("Summer", &query));
        assert!(!is_generated(
            DateKind::Released,
            smart,
            "released-2026-07 to 09",
            Some(&query)
        ));
        let half = range_query(DateKind::Imported, &window_of((2026, 2, 1), 6));
        assert!(ours("imported-2026-01 to 06", &half));
        let year = range_query(DateKind::Released, &window_of((2024, 5, 1), 12));
        assert!(is_generated(
            DateKind::Released,
            smart,
            "released-2024",
            Some(&year)
        ));
        assert!(!is_generated(
            DateKind::Released,
            NodeKind::Playlist,
            "released-2024",
            Some(&year)
        ));
        assert!(
            !ours("imported-2026-07 to 1é", &query),
            "no panic on a short name"
        );
    }

    fn list(lib: &mut Library, parent: i64, kind: DateKind, day: Day, months: u32) -> i64 {
        let w = window_of(day, months);
        let name = format!("{}{}", kind.default_prefix(), w.name);
        lib.create_node(
            Some(parent),
            NodeKind::Smartlist,
            &name,
            Some(&range_query(kind, &w)),
        )
        .unwrap()
    }

    #[test]
    fn the_lists_of_earlier_versions_go_once_and_the_users_own_stay() {
        let path =
            std::env::temp_dir().join(format!("fades-date-lists-{}.fades", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let mut lib = Library::open(&path).unwrap();
            let root = lib
                .create_node(None, NodeKind::Folder, ROOT_FOLDER, None)
                .unwrap();
            let imported = lib
                .create_node(Some(root), NodeKind::Folder, "Imported", None)
                .unwrap();
            let released = lib
                .create_node(Some(root), NodeKind::Folder, "Released", None)
                .unwrap();
            list(&mut lib, imported, DateKind::Imported, (2026, 8, 1), 3);
            list(&mut lib, imported, DateKind::Imported, (2025, 2, 1), 3);
            list(&mut lib, released, DateKind::Released, (2024, 5, 1), 12);
            lib.create_node(Some(imported), NodeKind::Playlist, "Keepers", None)
                .unwrap();
            lib.create_node(
                Some(imported),
                NodeKind::Smartlist,
                "imported-2024-01 to 03",
                Some("$IMPORTDATE > 2023-01-01"),
            )
            .unwrap();
            lib.create_node(None, NodeKind::Playlist, "Gig", None)
                .unwrap();
        }
        let mut lib = Library::open(&path).unwrap();
        assert_eq!(lib.remove_date_lists().unwrap(), 3);
        let names = |lib: &Library| -> Vec<String> {
            let mut n: Vec<String> = lib.nodes().unwrap().into_iter().map(|n| n.name).collect();
            n.sort();
            n
        };
        assert_eq!(
            names(&lib),
            [
                "Dates",
                "Gig",
                "Imported",
                "Keepers",
                "imported-2024-01 to 03"
            ],
            "the user's lists and the folders holding them stay; Released is gone"
        );
        let root = lib.nodes().unwrap();
        let root = root.iter().find(|n| n.name == ROOT_FOLDER).unwrap().id;
        let imported = lib
            .nodes()
            .unwrap()
            .into_iter()
            .find(|n| n.name == "Imported")
            .unwrap()
            .id;
        list(&mut lib, imported, DateKind::Imported, (2026, 8, 1), 3);
        lib.create_node(Some(root), NodeKind::Folder, "Released", None)
            .unwrap();
        drop(lib);
        let mut lib = Library::open(&path).unwrap();
        assert_eq!(lib.remove_date_lists().unwrap(), 0, "only once per library");
        assert!(names(&lib).contains(&"imported-2026-07 to 09".to_owned()));
        drop(lib);
        let _ = std::fs::remove_file(&path);

        let mut only_ours = Library::open_in_memory().unwrap();
        let root = only_ours
            .create_node(None, NodeKind::Folder, ROOT_FOLDER, None)
            .unwrap();
        let imported = only_ours
            .create_node(Some(root), NodeKind::Folder, "Imported", None)
            .unwrap();
        list(
            &mut only_ours,
            imported,
            DateKind::Imported,
            (2026, 8, 1),
            3,
        );
        assert_eq!(only_ours.remove_date_lists().unwrap(), 1);
        assert_eq!(
            only_ours.nodes().unwrap(),
            Vec::new(),
            "empty folders go too"
        );
        let mut empty = Library::open_in_memory().unwrap();
        assert_eq!(empty.remove_date_lists().unwrap(), 0);
    }
}
