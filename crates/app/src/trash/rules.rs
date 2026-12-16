//! What the trash decides, apart from any file: when an item is due to go,
//! what its place says, and where an item that is put back lands.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::tr;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// 2026-12-01, before the first version with a trash: a deletion dated
/// earlier was dated by a clock that was wrong.
const FIRST_MS: u64 = 1_796_083_200_000;

/// How long deleted files stay in Fades' own trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KeepFor {
    Week,
    #[default]
    Month,
    Quarter,
    /// Until the trash is emptied.
    Never,
}

impl KeepFor {
    pub const ALL: [Self; 4] = [Self::Week, Self::Month, Self::Quarter, Self::Never];

    fn days(self) -> Option<u64> {
        match self {
            Self::Week => Some(7),
            Self::Month => Some(30),
            Self::Quarter => Some(90),
            Self::Never => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Week => "7 days",
            Self::Month => "30 days",
            Self::Quarter => "90 days",
            Self::Never => "Until emptied",
        }
    }

    /// What the trash does, in one line.
    pub fn line(self) -> String {
        match self.days() {
            Some(days) => format!(
                "{} {days} {}",
                tr("Deleted files stay in the Trash for"),
                tr("days, then they are deleted for good.")
            ),
            None => tr("Deleted files stay in the Trash until it is emptied.").to_owned(),
        }
    }
}

/// When an item goes by itself: never while that is what was chosen, nor
/// when its date is missing or cannot be right.
fn goes_at(deleted_ms: Option<u64>, keep: KeepFor) -> Option<u64> {
    let deleted = deleted_ms.filter(|&ms| ms >= FIRST_MS)?;
    deleted.checked_add(keep.days()? * DAY_MS)
}

/// Whether an item's time is up. A clock set back only makes it stay longer.
pub fn due(deleted_ms: Option<u64>, now_ms: u64, keep: KeepFor) -> bool {
    goes_at(deleted_ms, keep).is_some_and(|at| now_ms >= at)
}

/// When a file deleted now was deleted: never before `newest`, the last one
/// already there, so a clock set back does not make it look old once the
/// clock is right again.
pub fn stamp(now_ms: u64, newest: Option<u64>) -> u64 {
    newest.map_or(now_ms, |newest| now_ms.max(newest))
}

/// When the item goes, as its row says it.
pub fn goes_text(deleted_ms: Option<u64>, now_ms: u64, keep: KeepFor) -> String {
    let Some(at) = goes_at(deleted_ms, keep) else {
        return tr("When emptied").to_owned();
    };
    match at.saturating_sub(now_ms).div_ceil(DAY_MS) {
        0 => tr("Today").to_owned(),
        1 => tr("In 1 day").to_owned(),
        days => format!("{} {days} {}", tr("In"), tr("days")),
    }
}

/// Whether the daily look at what is due is to be made. A clock set back
/// counts as a new start.
pub fn look_again(last_ms: Option<u64>, now_ms: u64) -> bool {
    last_ms.is_none_or(|last| now_ms < last || now_ms - last >= DAY_MS)
}

/// A longer time than this between two looks may be a clock set ahead.
const LONGEST_AWAY_MS: u64 = 60 * DAY_MS;

/// What a look at what is due does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Nothing: the last one was less than a day ago.
    Wait,
    /// Only notes the time: none was noted, or the clock jumped further than
    /// the app is usually closed for. A day later the clock is believed.
    Note,
    Purge,
}

/// What to do when the last look was at `last_ms`. With the clock set back
/// less is due, never more.
pub fn look(last_ms: Option<u64>, now_ms: u64) -> Look {
    let Some(last) = last_ms else {
        return Look::Note;
    };
    match now_ms.checked_sub(last) {
        Some(since) if since < DAY_MS => Look::Wait,
        Some(since) if since > LONGEST_AWAY_MS => Look::Note,
        _ => Look::Purge,
    }
}

/// Where an item put back goes: its old place, or beside it under the first
/// free "name (2)" when a file is there now.
pub fn free_place(from: &Path, taken: &dyn Fn(&Path) -> bool) -> PathBuf {
    if !taken(from) {
        return from.to_owned();
    }
    let stem = from
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let extension = from
        .extension()
        .map_or_else(String::new, |e| format!(".{}", e.to_string_lossy()));
    (2..=u32::MAX)
        .map(|n| from.with_file_name(format!("{stem} ({n}){extension}")))
        .find(|p| !taken(p))
        .unwrap_or_else(|| from.to_owned())
}

/// Whether `name` is the plain name of a file: nothing that leads out of
/// the folder it is looked for in.
pub fn plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!((parts.next(), parts.next()), (Some(Component::Normal(only)), None) if only == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = FIRST_MS + 400 * DAY_MS;

    #[test]
    fn an_item_is_due_once_its_days_are_over() {
        for (keep, days) in [
            (KeepFor::Week, 7),
            (KeepFor::Month, 30),
            (KeepFor::Quarter, 90),
        ] {
            let deleted = Some(NOW - days * DAY_MS);
            assert!(due(deleted, NOW, keep), "{keep:?}");
            assert!(!due(deleted, NOW - 1, keep), "{keep:?}");
        }
        assert!(!due(Some(FIRST_MS), u64::MAX, KeepFor::Never));
    }

    #[test]
    fn a_wrong_clock_or_a_missing_date_never_makes_an_item_due() {
        let keep = KeepFor::Week;
        assert!(!due(Some(NOW), NOW - 300 * DAY_MS, keep), "clock set back");
        assert!(!due(Some(NOW), 0, keep));
        assert!(!due(None, NOW, keep), "no date");
        assert!(
            !due(Some(0), NOW, keep),
            "deleted while the clock said 1970"
        );
        assert!(!due(Some(u64::MAX), NOW, keep));
    }

    #[test]
    fn a_deletion_is_never_dated_before_the_last_one() {
        assert_eq!(stamp(NOW, None), NOW);
        assert_eq!(stamp(NOW, Some(NOW - 5)), NOW);
        assert_eq!(stamp(NOW - 40 * DAY_MS, Some(NOW)), NOW, "clock set back");
    }

    #[test]
    fn a_row_says_when_its_item_goes() {
        let text = |ago: u64| goes_text(Some(NOW - ago), NOW, KeepFor::Month);
        assert_eq!(text(0), "In 30 days");
        assert_eq!(text(DAY_MS / 2), "In 30 days");
        assert_eq!(text(29 * DAY_MS), "In 1 day");
        assert_eq!(text(31 * DAY_MS), "Today");
        assert_eq!(goes_text(Some(NOW), NOW, KeepFor::Never), "When emptied");
        assert_eq!(goes_text(None, NOW, KeepFor::Week), "When emptied");
    }

    #[test]
    fn what_is_due_is_looked_for_at_the_start_and_once_a_day() {
        assert!(look_again(None, NOW));
        assert!(!look_again(Some(NOW), NOW + DAY_MS - 1));
        assert!(look_again(Some(NOW), NOW + DAY_MS));
        assert!(look_again(Some(NOW), NOW - 1), "clock set back");
    }

    #[test]
    fn a_clock_that_jumped_ahead_is_not_believed_for_a_day() {
        assert_eq!(look(None, NOW), Look::Note, "no look noted yet");
        assert_eq!(look(Some(NOW), NOW + DAY_MS - 1), Look::Wait);
        assert_eq!(look(Some(NOW), NOW + DAY_MS), Look::Purge);
        assert_eq!(look(Some(NOW), NOW + 60 * DAY_MS), Look::Purge, "on tour");
        let years = NOW + 5 * 365 * DAY_MS;
        assert_eq!(look(Some(NOW), years), Look::Note);
        assert_eq!(look(Some(years), years + DAY_MS - 1), Look::Wait);
        assert_eq!(look(Some(years), years + DAY_MS), Look::Purge);
        assert_eq!(look(Some(years), NOW), Look::Purge, "the clock is right");
    }

    #[test]
    fn an_item_put_back_never_takes_another_files_place() {
        let from = Path::new("/m/Bob - A.mp3");
        assert_eq!(free_place(from, &|_| false), from);
        assert_eq!(
            free_place(from, &|p| p == from),
            Path::new("/m/Bob - A (2).mp3")
        );
        let there = ["/m/Bob - A.mp3", "/m/Bob - A (2).mp3"].map(Path::new);
        assert_eq!(
            free_place(from, &|p| there.contains(&p)),
            Path::new("/m/Bob - A (3).mp3")
        );
        assert_eq!(
            free_place(Path::new("/m/take"), &|p| p == Path::new("/m/take")),
            Path::new("/m/take (2)")
        );
    }

    #[test]
    fn only_a_files_own_name_is_a_plain_name() {
        for good in ["a.mp3", "Bob - A (2).mp3", ".hidden", "a b", "..a"] {
            assert!(plain_name(good), "{good}");
        }
        for bad in [
            "", ".", "..", "/", "/etc/x", "../x", "a/b", "a/", "./a", "a/..",
        ] {
            assert!(!plain_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_keep_for_choices_read_back_and_an_unknown_one_does_not() {
        for keep in KeepFor::ALL {
            let text = serde_json::to_string(&keep).unwrap();
            assert_eq!(serde_json::from_str::<KeepFor>(&text).unwrap(), keep);
        }
        assert!(serde_json::from_str::<KeepFor>("\"Year\"").is_err());
        assert_eq!(KeepFor::default(), KeepFor::Month);
        assert_eq!(
            KeepFor::Month.line(),
            "Deleted files stay in the Trash for 30 days, then they are deleted for good."
        );
    }
}
