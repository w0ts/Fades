//! Which backups stay: one per day for the last [`DAYS_KEPT`] days, then the
//! newest of each calendar month for [`MONTHS_KEPT`] months; older ones go,
//! but never the newest of all. The choice is a pure function of the days and
//! of today's day, which the caller gives (nothing here reads the clock).
//! Only files with our name and a valid manifest are ever looked at, per
//! device, and only after a new backup verified.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use super::{Archive, Day, list, split_label};

/// Every backup of this many days back from today is kept.
pub const DAYS_KEPT: i64 = 7;

/// How many calendar months before today's keep their newest backup.
pub const MONTHS_KEPT: i64 = 6;

/// The indexes of `days` (one device's backups) that retention deletes.
///
/// Kept: those from the last [`DAYS_KEPT`] days (a day in the future, from a
/// clock that went backwards, counts as recent); the newest of every calendar
/// month, back to [`MONTHS_KEPT`] months before today's; and the newest of
/// all, however old.
pub fn to_delete(days: &[Day], today: Day) -> Vec<usize> {
    let mut newest_of: HashMap<(i32, u32), (i64, usize)> = HashMap::new();
    for (i, day) in days.iter().enumerate() {
        let slot = newest_of
            .entry((day.year, day.month))
            .or_insert((i64::MIN, i));
        if day.ordinal() > slot.0 {
            *slot = (day.ordinal(), i);
        }
    }
    let newest = newest_of.values().max().map(|(_, i)| *i);
    let month = |d: &Day| i64::from(d.year) * 12 + i64::from(d.month);
    let now = today.ordinal();
    days.iter()
        .enumerate()
        .filter(|(i, day)| {
            let recent = now - day.ordinal() < DAYS_KEPT;
            let monthly = month(&today) - month(day) <= MONTHS_KEPT
                && newest_of
                    .get(&(day.year, day.month))
                    .is_some_and(|(_, newest)| newest == i);
            !(recent || monthly || newest == Some(*i))
        })
        .map(|(i, _)| i)
        .collect()
}

/// What [`apply_retention`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pruned {
    pub removed: usize,
    pub failed: usize,
}

/// Deletes the backups in `folder` that retention drops, for every device on
/// its own. `fresh` is the backup just written and verified (assumed good,
/// never deleted). A backup that would be kept but whose hashes do not match
/// is treated as not there, and the choice is made again without it.
pub fn apply_retention(folder: &Path, today: Day, fresh: Option<&Path>) -> Pruned {
    let mut by_device: BTreeMap<String, Vec<(Day, PathBuf)>> = BTreeMap::new();
    for b in list(folder, false).backups {
        let device = split_label(&b.device).0.to_owned();
        by_device.entry(device).or_default().push((b.day, b.path));
    }
    let mut done = Pruned::default();
    for mut group in by_device.into_values() {
        let mut checked: HashMap<PathBuf, bool> = HashMap::new();
        let dropped = loop {
            let days: Vec<Day> = group.iter().map(|g| g.0).collect();
            let drop_it = to_delete(&days, today);
            let bad = group.iter().position(|(_, path)| {
                let is_fresh = fresh == Some(path.as_path());
                let kept = !drop_it.iter().any(|i| &group[*i].1 == path);
                kept && !is_fresh
                    && !*checked
                        .entry(path.clone())
                        .or_insert_with(|| Archive::open(path).is_ok())
            });
            match bad {
                Some(i) => {
                    group.remove(i);
                }
                None => {
                    break drop_it
                        .into_iter()
                        .map(|i| group[i].1.clone())
                        .collect::<Vec<_>>();
                }
            }
        };
        for path in dropped {
            if fresh == Some(path.as_path()) {
                continue;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => done.removed += 1,
                Err(_) => done.failed += 1,
            }
        }
    }
    done
}
