//! The snapshots as the browser's right pane lists them: which rows show
//! (all, or one device type's), in what order, and each cell's text.

use fades_library::clock::LocalTime;

use super::Entry;

/// A column of the snapshots' table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    DeviceType,
    Model,
    Firmware,
    Project,
    Saved,
    Size,
}

impl Column {
    /// Every column, left to right.
    pub const ALL: [Self; 7] = [
        Self::Name,
        Self::DeviceType,
        Self::Model,
        Self::Firmware,
        Self::Project,
        Self::Saved,
        Self::Size,
    ];

    /// Its heading (translated where it is drawn).
    pub fn title(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::DeviceType => "Device type",
            Self::Model => "Model",
            Self::Firmware => "Firmware",
            Self::Project => "Project",
            Self::Saved => "Saved",
            Self::Size => "Size",
        }
    }
}

/// The order of the rows: by one column, up or down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub column: Column,
    pub ascending: bool,
}

impl Default for Sort {
    /// The newest first.
    fn default() -> Self {
        Self {
            column: Column::Saved,
            ascending: false,
        }
    }
}

/// The order after a click on `column`'s heading: the same column turns
/// round, another one sorts up.
pub fn clicked(sort: Sort, column: Column) -> Sort {
    if sort.column == column {
        Sort {
            column,
            ascending: !sort.ascending,
        }
    } else {
        Sort {
            column,
            ascending: true,
        }
    }
}

/// The firmware a snapshot was taken from: "Wishes" and its version, or the
/// box's own OS version.
pub fn firmware_text(e: &Entry) -> String {
    let m = &e.meta;
    if m.firmware == "wishes" || !m.wishes_version.is_empty() {
        return match m.wishes_version.as_str() {
            "" => "Wishes".to_owned(),
            v => format!("Wishes {v}"),
        };
    }
    m.os_version.clone()
}

/// When a snapshot was saved, local time: "2026-12-21 14:05".
pub fn saved_text(t: LocalTime) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        t.year,
        t.month,
        t.day,
        t.seconds / 3600,
        t.seconds / 60 % 60
    )
}

fn compare(a: &Entry, b: &Entry, column: Column) -> std::cmp::Ordering {
    let text = |e: &Entry| match column {
        Column::Name => e.name.to_lowercase(),
        Column::DeviceType => e.device_type.to_lowercase(),
        Column::Model => e.meta.model.to_lowercase(),
        Column::Firmware => firmware_text(e).to_lowercase(),
        Column::Project => e.meta.project_name.to_lowercase(),
        Column::Saved | Column::Size => String::new(),
    };
    match column {
        Column::Saved => a.meta.saved_at.cmp(&b.meta.saved_at),
        Column::Size => a.meta.bytes.cmp(&b.meta.bytes),
        _ => text(a).cmp(&text(b)),
    }
}

/// The rows shown: every snapshot, or those of `device_type`, in `sort`'s
/// order; ties by name, then by file, so the order never jumps.
pub fn rows<'a>(entries: &'a [Entry], device_type: Option<&str>, sort: Sort) -> Vec<&'a Entry> {
    let mut rows: Vec<&Entry> = entries
        .iter()
        .filter(|e| device_type.is_none_or(|t| e.device_type == t))
        .collect();
    rows.sort_by(|a, b| {
        let first = compare(a, b, sort.column);
        let first = if sort.ascending {
            first
        } else {
            first.reverse()
        };
        first
            .then_with(|| compare(a, b, Column::Name))
            .then_with(|| a.path.cmp(&b.path))
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshots::fsnap::Meta;
    use std::path::PathBuf;

    fn entry(name: &str, device_type: &str, saved_at: u64, bytes: u64) -> Entry {
        Entry {
            device_type: device_type.into(),
            name: name.into(),
            path: PathBuf::from(format!("/s/{device_type}/{name}.fsnap")),
            meta: Meta {
                name: name.into(),
                device_type: device_type.into(),
                saved_at,
                bytes,
                ..Meta::default()
            },
        }
    }

    fn names(rows: &[&Entry]) -> Vec<String> {
        rows.iter().map(|e| e.name.clone()).collect()
    }

    fn sample() -> Vec<Entry> {
        vec![
            entry("beta", "Wishes", 300, 10),
            entry("Alpha", "Syntakt", 100, 30),
            entry("gamma", "Wishes", 200, 20),
        ]
    }

    #[test]
    fn the_newest_come_first_at_first() {
        let e = sample();
        assert_eq!(
            names(&rows(&e, None, Sort::default())),
            ["beta", "gamma", "Alpha"]
        );
    }

    #[test]
    fn a_device_type_shows_only_its_own() {
        let e = sample();
        assert_eq!(
            names(&rows(&e, Some("Wishes"), Sort::default())),
            ["beta", "gamma"]
        );
        assert_eq!(rows(&e, Some("Digitone II"), Sort::default()).len(), 0);
    }

    #[test]
    fn names_sort_without_case_and_sizes_by_number() {
        let e = sample();
        let by = |column, ascending| names(&rows(&e, None, Sort { column, ascending }));
        assert_eq!(by(Column::Name, true), ["Alpha", "beta", "gamma"]);
        assert_eq!(by(Column::Size, false), ["Alpha", "gamma", "beta"]);
        // Ties fall back to the name.
        assert_eq!(by(Column::DeviceType, true), ["Alpha", "beta", "gamma"]);
    }

    #[test]
    fn a_click_on_the_same_heading_turns_the_order_round() {
        let s = clicked(Sort::default(), Column::Saved);
        assert_eq!(
            s,
            Sort {
                column: Column::Saved,
                ascending: true
            }
        );
        let s = clicked(s, Column::Name);
        assert_eq!(
            s,
            Sort {
                column: Column::Name,
                ascending: true
            }
        );
        assert!(!clicked(s, Column::Name).ascending);
    }

    #[test]
    fn the_firmware_says_wishes_and_its_version_or_the_os() {
        let mut e = entry("a", "Wishes", 0, 0);
        e.meta.firmware = "wishes".into();
        e.meta.os_version = "1.12".into();
        assert_eq!(firmware_text(&e), "Wishes");
        e.meta.wishes_version = "0.9".into();
        assert_eq!(firmware_text(&e), "Wishes 0.9");
        e.meta.firmware = "stock".into();
        e.meta.wishes_version.clear();
        assert_eq!(firmware_text(&e), "1.12");
    }

    #[test]
    fn the_saved_time_reads_as_date_and_minutes() {
        let t = LocalTime {
            year: 2026,
            month: 3,
            day: 7,
            seconds: 9 * 3600 + 5 * 60 + 59,
        };
        assert_eq!(saved_text(t), "2026-03-07 09:05");
    }
}
