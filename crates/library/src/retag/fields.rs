//! Which found value goes into which library field, in the library's format, and
//! only where the field is empty.
//!
//! A match is kept whole; filling the library is a separate step that only fills
//! the fields the user mapped, and only where they are empty (or, for the release
//! date, a `YYYY/1/1` placeholder when the user asks for that).

use std::sync::LazyLock;

use regex::Regex;

use super::pattern;
use crate::TrackRow;

/// Where a value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Provider {
    #[default]
    Discogs,
    /// The add-on's catalogue ([`super::catalogue`]).
    Catalogue,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Discogs => "Discogs",
            Self::Catalogue => "Catalogue",
        }
    }
}

/// A value of a [`Record`] whose source is tracked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attr {
    Genres,
    Styles,
    Label,
    Catno,
    Country,
    Year,
}

/// The values of one accepted match that can fill the library.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Record {
    pub release_id: i64,
    pub genres: Vec<String>,
    pub styles: Vec<String>,
    pub label: String,
    pub catno: String,
    pub country: String,
    /// The database's own date form: "1987-07-00", "1998", "".
    pub released: String,
    /// This release's year.
    pub year: Option<i64>,
    /// The earliest year of its master release.
    pub original_year: Option<i64>,
    /// Values from another source than the release database, when several were
    /// merged ([`super::sources`]); empty: all from the release database.
    #[serde(skip)]
    pub origin: Vec<(Attr, Provider)>,
}

impl Record {
    pub fn source_of(&self, attr: Attr) -> Provider {
        self.origin
            .iter()
            .rev()
            .find(|(a, _)| *a == attr)
            .map_or(Provider::Discogs, |(_, p)| *p)
    }
}

/// A library field a mapping can fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Genre,
    Comment,
    Comment2,
    Label,
    CatalogNo,
    ReleaseDate,
}

impl Field {
    pub const ALL: [Self; 6] = [
        Self::Genre,
        Self::Comment,
        Self::Comment2,
        Self::Label,
        Self::CatalogNo,
        Self::ReleaseDate,
    ];

    /// The stored name of this field's mapping.
    pub fn key(self) -> &'static str {
        match self {
            Self::Genre => "genre",
            Self::Comment => "comment",
            Self::Comment2 => "comment2",
            Self::Label => "label",
            Self::CatalogNo => "catalog_no",
            Self::ReleaseDate => "release_date",
        }
    }

    /// The field's value on a library track.
    pub fn of(self, row: &TrackRow) -> &str {
        match self {
            Self::Genre => &row.genre,
            Self::Comment => &row.comment,
            Self::Comment2 => &row.comment2,
            Self::Label => &row.label,
            Self::CatalogNo => &row.catalog_no,
            Self::ReleaseDate => &row.release_date,
        }
    }

    /// Out of the box: the fields most libraries miss, with the values a DJ expects
    /// there. Comments stay the user's until they map them.
    pub fn default_source(self) -> Option<Source> {
        match self {
            Self::Genre => Some(Source::Style),
            Self::Comment | Self::Comment2 => None,
            Self::Label => Some(Source::Label),
            Self::CatalogNo => Some(Source::Catno),
            Self::ReleaseDate => Some(Source::OriginalDate),
        }
    }
}

/// A value taken from a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// First style ("Deep House").
    Style,
    /// All styles ("Deep House, Minimal").
    Styles,
    /// First genre ("Electronic").
    Genre,
    /// All genres ("Electronic, Pop").
    Genres,
    /// "Electronic / Deep House".
    GenreStyle,
    Label,
    Catno,
    Country,
    /// The first release's date (earliest pressing).
    OriginalDate,
    /// This release's date.
    ReleaseDate,
}

impl Source {
    pub const ALL: [Self; 10] = [
        Self::Style,
        Self::Styles,
        Self::Genre,
        Self::Genres,
        Self::GenreStyle,
        Self::Label,
        Self::Catno,
        Self::Country,
        Self::OriginalDate,
        Self::ReleaseDate,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Style => "style",
            Self::Styles => "styles",
            Self::Genre => "genre",
            Self::Genres => "genres",
            Self::GenreStyle => "genre_style",
            Self::Label => "label",
            Self::Catno => "catno",
            Self::Country => "country",
            Self::OriginalDate => "original_date",
            Self::ReleaseDate => "release_date",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }

    /// Dates go only into the release date, and only dates go there.
    pub fn is_date(self) -> bool {
        matches!(self, Self::OriginalDate | Self::ReleaseDate)
    }

    /// The record value this one is read from, for its source.
    fn attr(self) -> Attr {
        match self {
            Self::Style | Self::Styles => Attr::Styles,
            Self::Genre | Self::Genres | Self::GenreStyle => Attr::Genres,
            Self::Label => Attr::Label,
            Self::Catno => Attr::Catno,
            Self::Country => Attr::Country,
            Self::OriginalDate | Self::ReleaseDate => Attr::Year,
        }
    }

    pub fn value(self, r: &Record) -> String {
        let first = |xs: &[String]| xs.first().cloned().unwrap_or_default();
        match self {
            Self::Style => first(&r.styles),
            Self::Styles => r.styles.join(", "),
            Self::Genre => first(&r.genres),
            Self::Genres => r.genres.join(", "),
            Self::GenreStyle => [first(&r.genres), first(&r.styles)]
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
                .join(" / "),
            Self::Label => r.label.clone(),
            Self::Catno => r.catno.clone(),
            Self::Country => r.country.clone(),
            Self::OriginalDate => original_date(r),
            Self::ReleaseDate => release_date(&r.released, r.year),
        }
    }
}

/// The values that make sense in one field.
pub fn sources_for(field: Field) -> impl Iterator<Item = Source> {
    let want_date = field == Field::ReleaseDate;
    Source::ALL
        .into_iter()
        .filter(move |s| s.is_date() == want_date)
}

/// Which source fills which field; `None` leaves the field alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mapping([Option<Source>; 6]);

impl Default for Mapping {
    fn default() -> Self {
        Self(Field::ALL.map(Field::default_source))
    }
}

impl Mapping {
    /// Nothing mapped.
    pub fn none() -> Self {
        Self([None; 6])
    }

    pub fn get(&self, field: Field) -> Option<Source> {
        self.0[field as usize]
    }

    #[must_use]
    pub fn with(self, field: Field, source: Option<Source>) -> Self {
        let mut sources = self.0;
        sources[field as usize] = source;
        Self(sources)
    }

    /// Read from stored names (`stored(field key)`): a missing field takes its
    /// default; an unknown source or "" turns the field off.
    pub fn read(stored: impl Fn(&str) -> Option<String>) -> Self {
        Self(Field::ALL.map(|field| match stored(field.key()) {
            None => field.default_source(),
            Some(name) => Source::from_key(&name),
        }))
    }
}

static DB_DATE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^([0-9]{4})(?:-([0-9]{1,2}))?(?:-([0-9]{1,2}))?"));
static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\d{4}/0?1/0?1$"));

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

/// A database date ("1987-07-00") in the library's `YYYY/M/D` form, or "" when
/// unknown. An unknown month or day becomes 1, as for a year-only tag; a day that
/// does not exist (Feb 31) becomes 1 too.
pub fn release_date(released: &str, year: Option<i64>) -> String {
    let (y, month, day) = if let Some(c) = DB_DATE.captures(released) {
        let part = |i| {
            c.get(i)
                .and_then(|m| m.as_str().parse::<i64>().ok())
                .unwrap_or(0)
        };
        (part(1), part(2), part(3))
    } else if let Some(y) = year.filter(|y| *y != 0) {
        (y, 0, 0)
    } else {
        return String::new();
    };
    if !(1000..=9999).contains(&y) {
        return String::new();
    }
    let (month, mut day) = if (1..=12).contains(&month) {
        (month, day)
    } else {
        (1, 1)
    };
    if !(1..=days_in_month(y, month)).contains(&day) {
        day = 1;
    }
    format!("{y}/{month}/{day}")
}

/// The first release's date: this release's exact date when it is the first
/// pressing, else the master's year (day unknown, so January 1st).
pub fn original_date(r: &Record) -> String {
    match (r.original_year.filter(|y| *y != 0), r.year) {
        (Some(first), None) => format!("{first}/1/1"),
        (Some(first), Some(year)) if first < year => format!("{first}/1/1"),
        _ => release_date(&r.released, r.year),
    }
}

/// `2024/1/1`: a year with no real month or day, as most taggers write it.
pub fn is_placeholder_date(value: &str) -> bool {
    PLACEHOLDER.is_match(value.trim())
}

/// One field a match would fill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub field: Field,
    pub old: String,
    pub new: String,
    pub provider: Provider,
}

/// The fields this match would fill for one track (`current` gives a field's value
/// now). A field is filled only when empty, never overwritten, except a placeholder
/// release date when `replace_placeholder_dates` is set, and then only by a real
/// date. A value that would be empty, or equal to what is there, is skipped.
pub fn planned_changes(
    record: &Record,
    current: impl Fn(Field) -> String,
    mapping: &Mapping,
    replace_placeholder_dates: bool,
) -> Vec<Change> {
    let mut changes = Vec::new();
    for field in Field::ALL {
        let Some(source) = mapping.get(field) else {
            continue;
        };
        if source.is_date() != (field == Field::ReleaseDate) {
            continue;
        }
        let new = source.value(record).trim().to_owned();
        let old = current(field).trim().to_owned();
        if new.is_empty() || new == old {
            continue;
        }
        let replaceable = field == Field::ReleaseDate
            && replace_placeholder_dates
            && is_placeholder_date(&old)
            && !is_placeholder_date(&new);
        if !old.is_empty() && !replaceable {
            continue;
        }
        changes.push(Change {
            field,
            old,
            new,
            provider: record.source_of(source.attr()),
        });
    }
    changes
}

/// [`planned_changes`] for a library track.
pub fn planned_for_row(
    record: &Record,
    row: &TrackRow,
    mapping: &Mapping,
    replace_placeholder_dates: bool,
) -> Vec<Change> {
    planned_changes(
        record,
        |f| f.of(row).to_owned(),
        mapping,
        replace_placeholder_dates,
    )
}

#[cfg(test)]
#[path = "fields_tests.rs"]
mod tests;
