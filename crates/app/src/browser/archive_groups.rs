//! The archive of history sessions in the left pane: the sessions grouped
//! by year, month and week, newest first, and named by their date. Pure
//! rules; the tree draws and walks what they build.
//!
//! The session name an automatic history gets (`history_2026y12m09d_21h38m27s`)
//! is written in local time, so the date is read from the name: no time
//! zone is involved here. A renamed session carries no date and is listed
//! under "Undated", under its own name.

use fades_library::HistorySession;

use crate::i18n::tr;

/// More sessions than this in a month split it into weeks.
const MONTH_LIMIT: usize = 12;

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const DAYS_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// When a session started, as its name tells (local time).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Stamp {
    year: i32,
    month: u32,
    day: u32,
    seconds: u32,
}

/// What names a group of the archive; stable between runs, so its fold is
/// kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Key {
    Year(i32),
    Month(i32, u32),
    /// The week that starts on this Monday.
    Week(i32, u32, u32),
    Undated,
}

/// A group of the archive: sub-groups, or else the sessions themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Branch {
    pub key: Key,
    /// With the count of sessions in it.
    pub title: String,
    pub groups: Vec<Branch>,
    /// Session ids, newest first.
    pub items: Vec<i64>,
}

/// The date an automatic session name holds. The `d` before the underscore
/// is optional.
pub(super) fn parse_auto_name(name: &str) -> Option<Stamp> {
    let rest = name.strip_prefix("history_")?;
    let (year, rest) = rest.split_once('y')?;
    let (month, rest) = rest.split_once('m')?;
    let (day, rest) = rest.split_once('_').map_or_else(
        || {
            rest.split_once('d')
                .map(|(d, r)| (d, r.trim_start_matches('_')))
        },
        |(d, r)| Some((d.strip_suffix('d').unwrap_or(d), r)),
    )?;
    let (hours, rest) = rest.split_once('h')?;
    let (minutes, rest) = rest.split_once('m')?;
    let seconds = rest.strip_suffix('s')?;
    let number = |text: &str| -> Option<u32> {
        (!text.is_empty() && text.len() <= 4 && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    };
    let stamp = Stamp {
        year: i32::try_from(number(year)?).ok()?,
        month: number(month)?,
        day: number(day)?,
        seconds: number(hours)? * 3600 + number(minutes)? * 60 + number(seconds)?,
    };
    let real = (1..=12).contains(&stamp.month)
        && (1..=31).contains(&stamp.day)
        && number(hours)? < 24
        && number(minutes)? < 60
        && number(seconds)? < 60;
    real.then_some(stamp)
}

/// Days since 1970-01-01 of a calendar date.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The calendar date of a day count since 1970-01-01.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (
        i32::try_from(year).unwrap_or(0),
        u32::try_from(month).unwrap_or(1),
        u32::try_from(day).unwrap_or(1),
    )
}

impl Stamp {
    /// 0 for Sunday, as the log's calendar counts.
    fn weekday(self) -> usize {
        crate::support::log::weekday(self.year, self.month, self.day)
    }

    fn month_index(self) -> usize {
        (self.month.clamp(1, 12) - 1) as usize
    }

    /// The Monday of the week this day is in.
    fn monday(self) -> (i32, u32, u32) {
        let days = days_from_civil(self.year, self.month, self.day);
        let since_monday = (self.weekday() as i64 + 6) % 7;
        civil_from_days(days - since_monday)
    }

    fn clock(self, with_seconds: bool) -> String {
        let (h, m, s) = (
            self.seconds / 3600,
            self.seconds / 60 % 60,
            self.seconds % 60,
        );
        if with_seconds {
            format!("{h:02}:{m:02}:{s:02}")
        } else {
            format!("{h:02}:{m:02}")
        }
    }
}

/// How a session is named in the pane: an automatic name as its date and
/// time ("Wed 9 Dec · 21:38", with the year when it is not `this_year`); any
/// other name as it is.
pub(super) fn display_name(name: &str, this_year: i32) -> String {
    let Some(at) = parse_auto_name(name) else {
        return name.to_owned();
    };
    let year = if at.year == this_year {
        String::new()
    } else {
        format!(" {}", at.year)
    };
    format!(
        "{} {} {}{year} · {}",
        tr(DAYS_SHORT[at.weekday()]),
        at.day,
        tr(MONTHS_SHORT[at.month_index()]),
        at.clock(false)
    )
}

/// The full date of an automatic session name, for its tooltip
/// ("Wednesday 9 December 2026, 21:38:27").
pub(super) fn full_date(name: &str) -> Option<String> {
    let at = parse_auto_name(name)?;
    Some(format!(
        "{} {} {} {}, {}",
        tr(DAYS[at.weekday()]),
        at.day,
        tr(MONTHS[at.month_index()]),
        at.year,
        at.clock(true)
    ))
}

/// A session's tooltip: its stored name, and its full date when it has one.
pub(super) fn tooltip(name: &str) -> String {
    full_date(name).map_or_else(|| name.to_owned(), |date| format!("{date}\n{name}"))
}

fn month_branch(sessions: &[(i64, Stamp)], with_year: bool) -> Branch {
    let first = sessions[0].1;
    let name = tr(MONTHS[first.month_index()]);
    let title = if with_year {
        format!("{name} {} ({})", first.year, sessions.len())
    } else {
        format!("{name} ({})", sessions.len())
    };
    let key = Key::Month(first.year, first.month);
    if sessions.len() <= MONTH_LIMIT {
        return Branch {
            key,
            title,
            groups: Vec::new(),
            items: sessions.iter().map(|s| s.0).collect(),
        };
    }
    let mut groups: Vec<Branch> = Vec::new();
    for &(id, at) in sessions {
        let monday = at.monday();
        let key = Key::Week(monday.0, monday.1, monday.2);
        match groups.last_mut() {
            Some(week) if week.key == key => week.items.push(id),
            _ => groups.push(Branch {
                key,
                title: String::new(),
                groups: Vec::new(),
                items: vec![id],
            }),
        }
    }
    for week in &mut groups {
        if let Key::Week(_, month, day) = week.key {
            let name = tr(MONTHS_SHORT[(month.clamp(1, 12) - 1) as usize]);
            week.title = format!("{} {day} {name} ({})", tr("Week of"), week.items.len());
        }
    }
    Branch {
        key,
        title,
        groups,
        items: Vec::new(),
    }
}

/// The archive's groups, newest first. Rule: year, then month; the months
/// of `this_year` stand at the top without a year level, the months of
/// earlier years sit in a group of their year; a month of more than 12
/// sessions splits into weeks (a week is named by its Monday). Sessions
/// without a date come last, in a group of their own.
pub(super) fn build(sessions: &[HistorySession], this_year: i32) -> Vec<Branch> {
    let mut dated: Vec<(i64, Stamp)> = Vec::new();
    let mut undated: Vec<i64> = Vec::new();
    for s in sessions {
        match parse_auto_name(&s.name) {
            Some(at) => dated.push((s.id, at)),
            None => undated.push(s.id),
        }
    }
    dated.sort_by_key(|a| std::cmp::Reverse((a.1, a.0)));
    undated.sort_by_key(|&id| std::cmp::Reverse(id));
    let mut out: Vec<Branch> = Vec::new();
    let mut month: Vec<(i64, Stamp)> = Vec::new();
    let mut months: Vec<Vec<(i64, Stamp)>> = Vec::new();
    for entry in dated {
        if month
            .last()
            .is_some_and(|l| (l.1.year, l.1.month) != (entry.1.year, entry.1.month))
        {
            months.push(std::mem::take(&mut month));
        }
        month.push(entry);
    }
    if !month.is_empty() {
        months.push(month);
    }
    for list in &months {
        let year = list[0].1.year;
        if year == this_year {
            out.push(month_branch(list, true));
            continue;
        }
        let branch = month_branch(list, false);
        match out.last_mut() {
            Some(last) if last.key == Key::Year(year) => last.groups.push(branch),
            _ => out.push(Branch {
                key: Key::Year(year),
                title: String::new(),
                groups: vec![branch],
                items: Vec::new(),
            }),
        }
    }
    for branch in &mut out {
        if let Key::Year(year) = branch.key {
            branch.title = format!("{year} ({})", branch.count());
        }
    }
    if !undated.is_empty() {
        out.push(Branch {
            key: Key::Undated,
            title: format!("{} ({})", tr("Undated"), undated.len()),
            groups: Vec::new(),
            items: undated,
        });
    }
    out
}

impl Branch {
    /// The sessions in it, sub-groups included.
    pub fn count(&self) -> usize {
        self.items.len() + self.groups.iter().map(Self::count).sum::<usize>()
    }

    /// The ids of every session in it, sub-groups included.
    pub fn sessions(&self) -> Vec<i64> {
        let mut out: Vec<i64> = self.groups.iter().flat_map(Self::sessions).collect();
        out.extend(&self.items);
        out
    }
}

/// The groups that start open: the newest one, and the newest inside it,
/// down to its sessions.
pub(super) fn newest_path(branches: &[Branch]) -> Vec<Key> {
    let mut path = Vec::new();
    let mut level = branches;
    while let Some(first) = level.first() {
        path.push(first.key);
        level = &first.groups;
    }
    path
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_group_holds_the_sessions_of_its_sub_groups_too() {
        let leaf = |key, items: Vec<i64>| Branch {
            key,
            title: String::new(),
            groups: Vec::new(),
            items,
        };
        let year = Branch {
            key: Key::Year(2026),
            title: String::new(),
            groups: vec![
                leaf(Key::Month(2026, 12), vec![3, 2]),
                leaf(Key::Month(2026, 11), vec![1]),
            ],
            items: vec![9],
        };
        let mut all = year.sessions();
        all.sort_unstable();
        assert_eq!(all, [1, 2, 3, 9]);
        assert_eq!(all.len(), year.count());
    }

    use super::*;

    fn session(id: i64, name: &str) -> HistorySession {
        HistorySession {
            id,
            name: name.to_owned(),
        }
    }

    fn auto(id: i64, y: i32, m: u32, d: u32) -> HistorySession {
        session(id, &format!("history_{y}y{m:02}m{d:02}d_10h00m00s"))
    }

    #[test]
    fn an_automatic_name_is_read_with_or_without_the_d() {
        let at = parse_auto_name("history_2026y12m09d_21h38m27s").unwrap();
        assert_eq!(
            (at.year, at.month, at.day, at.seconds),
            (2026, 12, 9, 77_907)
        );
        assert_eq!(parse_auto_name("history_2026y12m09_21h38m27s"), Some(at));
        for bad in [
            "My set",
            "history_2026y13m09d_21h38m27s",
            "history_2026y12m09d_24h00m00s",
            "history_2026y12m09d_21h38m27",
            "history_y12m09d_21h38m27s",
            "history_2026y12m09d_21h38m27sx",
        ] {
            assert_eq!(parse_auto_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_automatic_name_shows_its_date_and_time() {
        assert_eq!(
            display_name("history_2026y12m09d_21h38m27s", 2026),
            "Wed 9 Dec · 21:38"
        );
        assert_eq!(
            display_name("history_2025y12m09d_21h38m27s", 2026),
            "Tue 9 Dec 2025 · 21:38"
        );
    }

    #[test]
    fn midnight_and_single_digits_are_padded_the_time_only() {
        assert_eq!(
            display_name("history_2026y01m05d_00h07m03s", 2026),
            "Mon 5 Jan · 00:07"
        );
    }

    #[test]
    fn a_renamed_session_keeps_its_name_and_the_tooltip_shows_the_stored_one() {
        assert_eq!(display_name("Friday at Bar", 2026), "Friday at Bar");
        assert_eq!(tooltip("Friday at Bar"), "Friday at Bar");
        assert_eq!(
            tooltip("history_2026y12m09d_21h38m27s"),
            "Wednesday 9 December 2026, 21:38:27\nhistory_2026y12m09d_21h38m27s"
        );
    }

    #[test]
    fn this_years_months_stand_at_the_top_newest_first_with_their_counts() {
        let list = [
            auto(1, 2026, 11, 3),
            auto(2, 2026, 12, 1),
            auto(3, 2026, 12, 9),
        ];
        let tree = build(&list, 2026);
        let titles: Vec<&str> = tree.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(titles, ["December 2026 (2)", "November 2026 (1)"]);
        assert_eq!(tree[0].items, [3, 2], "newest first");
        assert_eq!(newest_path(&tree), [Key::Month(2026, 12)]);
    }

    #[test]
    fn an_earlier_year_is_a_group_of_its_months() {
        let list = [
            auto(1, 2025, 3, 3),
            auto(2, 2025, 12, 1),
            auto(3, 2026, 1, 9),
        ];
        let tree = build(&list, 2026);
        assert_eq!(tree[0].key, Key::Month(2026, 1));
        assert_eq!(tree[1].key, Key::Year(2025));
        assert_eq!(tree[1].title, "2025 (2)");
        let months: Vec<&str> = tree[1].groups.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(months, ["December (1)", "March (1)"]);
    }

    #[test]
    fn a_month_of_more_than_twelve_splits_into_weeks_named_by_their_monday() {
        let twelve: Vec<_> = (1..=12).map(|d| auto(i64::from(d), 2026, 12, d)).collect();
        assert!(
            build(&twelve, 2026)[0].groups.is_empty(),
            "12 stay together"
        );
        let mut list = twelve;
        list.push(auto(13, 2026, 12, 9));
        let tree = build(&list, 2026);
        let weeks: Vec<&str> = tree[0].groups.iter().map(|b| b.title.as_str()).collect();
        // 1 Dec 2026 is a Tuesday: its Monday is 30 Nov.
        assert_eq!(
            weeks,
            ["Week of 7 Dec (7)", "Week of 30 Nov (6)"].map(String::from)[..]
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
        );
        assert_eq!(tree[0].groups[0].key, Key::Week(2026, 12, 7));
        assert_eq!(tree[0].count(), 13);
        assert_eq!(
            newest_path(&tree),
            [Key::Month(2026, 12), Key::Week(2026, 12, 7)]
        );
    }

    #[test]
    fn what_cannot_be_dated_comes_last() {
        let list = [
            session(1, "Friday at Bar"),
            auto(2, 2026, 12, 9),
            session(3, "Old"),
        ];
        let tree = build(&list, 2026);
        assert_eq!(tree[1].key, Key::Undated);
        assert_eq!(tree[1].title, "Undated (2)");
        assert_eq!(tree[1].items, [3, 1]);
    }

    #[test]
    fn the_week_starts_on_monday_across_months_and_years() {
        let at =
            |y, m, d| parse_auto_name(&format!("history_{y}y{m:02}m{d:02}d_00h00m00s")).unwrap();
        assert_eq!(at(2026, 12, 6).monday(), (2026, 11, 30), "a Sunday");
        assert_eq!(at(2026, 12, 7).monday(), (2026, 12, 7), "a Monday");
        assert_eq!(at(2027, 1, 1).monday(), (2026, 12, 28));
        assert_eq!(at(2024, 3, 1).monday(), (2024, 2, 26), "a leap year");
    }
}
