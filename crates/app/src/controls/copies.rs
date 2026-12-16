//! Dated copies of the mappings file, beside it: the file as it was before
//! the first save of a day, for the last days on which something was saved.

use std::io;
use std::path::{Path, PathBuf};

use fades_library::clock::LocalTime;

/// How many days with a save keep their copy.
const KEPT: usize = 7;
/// Ends a copy's name, so a backup of the app leaves it out.
const EXTENSION: &str = ".bak";

/// The day a copy is named after, `YYYY-MM-DD`: in text order, the days are
/// in order.
fn day_text(now: LocalTime) -> String {
    format!("{:04}-{:02}-{:02}", now.year, now.month, now.day)
}

/// The name of the copy of `file` for `day`.
fn copy_name(file: &str, day: &str) -> String {
    format!("{file}.{day}{EXTENSION}")
}

/// The day of the copy of `file` called `name`; `None` for every other file.
fn day_of<'a>(file: &str, name: &'a str) -> Option<&'a str> {
    let day = name
        .strip_prefix(file)?
        .strip_prefix('.')?
        .strip_suffix(EXTENSION)?;
    let shaped = day.len() == 10
        && day.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    shaped.then_some(day)
}

/// The days whose copies go, of those there are: all but the last `KEPT` up
/// to `today`. Copies dated later stay, as the clock is or was wrong: one
/// set to the past takes no good copy away, and copies made while it was
/// ahead take no place from the later ones.
fn days_to_remove<'a>(days: &[&'a str], today: &str) -> Vec<&'a str> {
    let mut past: Vec<&str> = days.iter().copied().filter(|d| *d <= today).collect();
    past.sort_unstable();
    past.truncate(past.len().saturating_sub(KEPT));
    past
}

/// Copies the mappings file at `path` as it is on disk, unless the day has
/// its copy already, then removes the copies that are too old. A file that
/// is missing or is no JSON is not copied, and nothing is removed for it.
pub(super) fn keep(path: &Path, now: LocalTime) {
    if let Err(e) = try_keep(path, &day_text(now)) {
        log::warn!("cannot keep a copy of {}: {e}", path.display());
    }
}

fn try_keep(path: &Path, today: &str) -> io::Result<()> {
    let file = file_name(path)?;
    let copy = path.with_file_name(copy_name(file, today));
    if copy.exists() || !path.exists() {
        return Ok(());
    }
    let bytes = std::fs::read(path)?;
    serde_json::from_slice::<serde::de::IgnoredAny>(&bytes)?;
    // Whole or not there: half a copy would pass for the day's.
    let part = copy.with_extension("part");
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, &copy)?;
    let names = names_beside(path)?;
    let days: Vec<&str> = names.iter().filter_map(|n| day_of(file, n)).collect();
    for day in days_to_remove(&days, today) {
        std::fs::remove_file(path.with_file_name(copy_name(file, day)))?;
    }
    Ok(())
}

/// Every copy of the mappings file at `path`.
pub(crate) fn all(path: &Path) -> io::Result<Vec<PathBuf>> {
    let file = file_name(path)?;
    let names = names_beside(path)?;
    let copies = names.iter().filter(|n| day_of(file, n).is_some());
    Ok(copies.map(|n| path.with_file_name(n)).collect())
}

fn file_name(path: &Path) -> io::Result<&str> {
    path.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::other("its name is not readable"))
}

/// The names of the files in the folder of `path`.
fn names_beside(path: &Path) -> io::Result<Vec<String>> {
    let folder = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let read = std::fs::read_dir(folder)?;
    Ok(read
        .flatten()
        .filter_map(|item| item.file_name().into_string().ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "mappings.json";

    fn on(year: i32, month: u32, day: u32) -> LocalTime {
        LocalTime {
            year,
            month,
            day,
            seconds: 0,
        }
    }

    /// An empty folder of the test's own, and the mappings file in it.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fades-copies-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(FILE)
    }

    /// The days that have a copy, in order.
    fn days(path: &Path) -> Vec<String> {
        let names = names_beside(path).unwrap();
        let mut days: Vec<String> = names
            .iter()
            .filter_map(|n| day_of(FILE, n))
            .map(str::to_owned)
            .collect();
        days.sort_unstable();
        days
    }

    #[test]
    fn only_the_apps_own_copies_have_a_day() {
        let name = copy_name(FILE, &day_text(on(2026, 3, 8)));
        assert_eq!(name, "mappings.json.2026-03-08.bak");
        assert_eq!(day_of(FILE, &name), Some("2026-03-08"));
        for other in [
            "mappings.json",
            "mappings.json.bak",
            "mappings.before-keys-20261205.json",
            "mappings.before-2026-12-05.json",
            "mappings.json.2026-03-08",
            "mappings.json.2026-3-8.bak",
            "mappings.json.2026-03-08.bak.bak",
            "mappings.json.2026-03-08-mine.bak",
            "mappings.json.mine-03-08.bak",
            "old mappings.json.2026-03-08.bak",
            "settings.json.2026-03-08.bak",
        ] {
            assert_eq!(day_of(FILE, other), None, "{other}");
        }
    }

    #[test]
    fn the_last_seven_days_with_a_save_stay() {
        let days = [
            "2026-12-16",
            "2026-01-02",
            "2026-12-01",
            "2026-11-30",
            "2025-12-31",
            "2026-12-03",
            "2026-12-04",
            "2026-12-05",
            "2026-12-06",
        ];
        assert_eq!(
            days_to_remove(&days, "2026-12-16"),
            ["2025-12-31", "2026-01-02"]
        );
        let none: [&str; 0] = [];
        assert_eq!(days_to_remove(&days[..7], "2026-12-16"), none);
        assert_eq!(days_to_remove(&[], "2026-12-16"), none);
    }

    #[test]
    fn a_wrong_clock_never_takes_the_good_copies_away() {
        let mut days: Vec<String> = (1..=7).map(|d| format!("2026-12-{d:02}")).collect();
        let gone = |days: &[String], today: &str| -> Vec<String> {
            let days: Vec<&str> = days.iter().map(String::as_str).collect();
            let gone = days_to_remove(&days, today);
            gone.into_iter().map(str::to_owned).collect()
        };
        days.push("1970-01-01".into());
        assert!(gone(&days, "1970-01-01").is_empty(), "in the past");
        assert_eq!(gone(&days, "2026-12-08"), ["1970-01-01"], "set right");
        days[7] = "2099-01-01".into();
        assert_eq!(gone(&days, "2099-01-01"), ["2026-12-01"], "ahead: one");
        assert!(gone(&days, "2026-12-07").is_empty(), "set right");
    }

    #[test]
    fn the_first_save_of_a_day_keeps_the_file_as_it_was() {
        let path = folder("first");
        keep(&path, on(2026, 12, 1));
        assert!(days(&path).is_empty(), "no file yet");
        let mine = path.with_file_name("mappings.before-2026-01-01.json");
        std::fs::write(&mine, "mine").unwrap();
        for day in 1..=9 {
            std::fs::write(&path, format!("[{day}]")).unwrap();
            keep(&path, on(2026, 12, day));
            std::fs::write(&path, "[0]").unwrap();
            keep(&path, on(2026, 12, day));
        }
        let kept: Vec<String> = (3..=9).map(|d| format!("2026-12-{d:02}")).collect();
        assert_eq!(days(&path), kept);
        let last = path.with_file_name("mappings.json.2026-12-09.bak");
        assert_eq!(std::fs::read_to_string(last).unwrap(), "[9]");
        assert_eq!(std::fs::read_to_string(mine).unwrap(), "mine");
        assert_eq!(all(&path).unwrap().len(), 7);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn saving_the_mappings_keeps_the_day_s_copy_first() {
        let path = folder("saving");
        std::fs::write(&path, r#"{"mappings":[]}"#).unwrap();
        let mut controls = crate::controls::Controls::detached_with(
            fades_control::MappingSet::load(&path).unwrap().0,
        );
        controls.path.clone_from(&path);
        controls.save();
        controls.save();
        let copies = all(&path).unwrap();
        assert_eq!(copies.len(), 1);
        let copy = std::fs::read_to_string(&copies[0]).unwrap();
        assert_eq!(copy, r#"{"mappings":[]}"#, "as it was on disk");
        assert_ne!(std::fs::read_to_string(&path).unwrap(), copy);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_file_that_is_no_json_pushes_no_copy_out() {
        let path = folder("broken");
        for day in 1..=7 {
            std::fs::write(&path, "{}").unwrap();
            keep(&path, on(2026, 12, day));
        }
        let before = days(&path);
        for broken in ["", "{\"mappings\": [", "not json"] {
            std::fs::write(&path, broken).unwrap();
            keep(&path, on(2026, 12, 8));
            assert_eq!(days(&path), before, "{broken:?}");
        }
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
