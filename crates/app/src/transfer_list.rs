//! What a transfer of tracks to this device is doing, file by file: the
//! files that arrived, the ones that failed (with why) and the ones still to
//! come, with the totals. One model for every way tracks come in (Fades
//! Sync, a Wi-Fi send, an import from USB or Files); each feeds it what it
//! knows, and `transfer_view` draws it. The memory is bounded: the latest
//! [`KEEP_ARRIVED`] arrivals, the next [`KEEP_WAITING`] files to come with a
//! count of the rest, and the failures up to [`KEEP_FAILED`].

use std::collections::VecDeque;

/// Arrivals kept for the screen, newest first.
pub const KEEP_ARRIVED: usize = 30;
/// Files still to come kept by name; the rest are only counted.
pub const KEEP_WAITING: usize = 20;
/// Failures kept by name; any beyond are only counted.
pub const KEEP_FAILED: usize = 200;

/// Where one file stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Waiting,
    Arrived,
    /// It did not come, and why (plain words).
    Failed(String),
}

/// One file of a transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// What the path that feeds the list knows it by (a path, an ID).
    pub key: String,
    /// What the screen calls it.
    pub name: String,
    pub state: State,
}

impl Entry {
    fn new(key: impl Into<String>, name: impl Into<String>, state: State) -> Self {
        Self {
            key: key.into(),
            name: name.into(),
            state,
        }
    }
}

/// A transfer, file by file (see the module).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransferList {
    total: usize,
    arrived: usize,
    /// Newest first.
    arrivals: VecDeque<Entry>,
    /// Newest first.
    failures: Vec<Entry>,
    /// Failures beyond `KEEP_FAILED`, only counted.
    failed_more: usize,
    /// The next files to come, the one in progress first.
    waiting: Vec<Entry>,
    /// Files to come beyond `waiting`.
    waiting_more: usize,
}

/// The name a file is shown by: its last part without the extension
/// ("u2/Artist - Title.mp3" is "Artist - Title").
pub fn display_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let stem = match last.rfind('.') {
        Some(at) if at > 0 => &last[..at],
        _ => last,
    };
    if stem.trim().is_empty() {
        raw.to_owned()
    } else {
        stem.to_owned()
    }
}

impl TransferList {
    /// A transfer of `total` files, none arrived yet.
    pub fn new(total: usize) -> Self {
        Self {
            total,
            waiting_more: total,
            ..Self::default()
        }
    }

    pub fn total(&self) -> usize {
        self.total
    }

    pub fn arrived(&self) -> usize {
        self.arrived
    }

    /// Files that failed, the ones only counted included.
    pub fn failed(&self) -> usize {
        self.failures.len() + self.failed_more
    }

    /// Files still to come, the ones only counted included.
    pub fn waiting(&self) -> usize {
        self.waiting.len() + self.waiting_more
    }

    /// Files to come beyond the rows listed.
    pub fn waiting_more(&self) -> usize {
        self.waiting_more
    }

    /// Something to show: files still to come, or failures.
    pub fn active(&self) -> bool {
        self.waiting() > 0 || self.failed() > 0
    }

    /// How far it is, 0 to 1 (a failed file counts as done with).
    #[allow(clippy::cast_precision_loss, reason = "a file count shown as a bar")]
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            ((self.arrived + self.failed()) as f32 / self.total as f32).min(1.0)
        }
    }

    /// The counts as a source that recounts them knows them (Fades Sync
    /// reads what is here and what is needed every few seconds).
    pub fn set_counts(&mut self, arrived: usize, total: usize) {
        self.arrived = arrived.min(total);
        self.total = total;
    }

    /// The files still to come, in the order they come: the first
    /// [`KEEP_WAITING`] are kept by name, a failed one left out (it shows as
    /// failed until it arrives); `count` is how many there are in all.
    pub fn set_waiting(&mut self, files: impl IntoIterator<Item = (String, String)>, count: usize) {
        let mut taken = 0;
        let mut waiting = Vec::with_capacity(KEEP_WAITING);
        for (key, name) in files {
            if waiting.len() == KEEP_WAITING {
                break;
            }
            taken += 1;
            if !self.failures.iter().any(|f| f.key == key) {
                waiting.push(Entry::new(key, name, State::Waiting));
            }
        }
        self.waiting = waiting;
        self.waiting_more = count.saturating_sub(taken);
    }

    /// A file arrived (a retry of a failed one too).
    pub fn arrive(&mut self, key: &str, name: &str) {
        self.take_waiting(key);
        self.failures.retain(|f| f.key != key);
        self.arrivals.retain(|a| a.key != key);
        self.arrivals
            .push_front(Entry::new(key, name, State::Arrived));
        self.arrivals.truncate(KEEP_ARRIVED);
        self.arrived += 1;
        self.total = self.total.max(self.arrived);
    }

    /// A file did not come, and why. A file that fails again keeps one row.
    pub fn fail(&mut self, key: &str, name: &str, reason: &str) {
        self.take_waiting(key);
        self.failures.retain(|f| f.key != key);
        if self.failures.len() == KEEP_FAILED {
            self.failed_more += 1;
            return;
        }
        let state = State::Failed(reason.to_owned());
        self.failures.insert(0, Entry::new(key, name, state));
    }

    /// Keeps only the failures `still` says are still to come (a source
    /// that lists what it needs drops the files it no longer wants).
    pub fn retain_failed(&mut self, still: impl Fn(&str) -> bool) {
        self.failures.retain(|f| still(&f.key));
    }

    /// The rows to draw: failures first (they stay in sight), then the
    /// newest arrivals, then the files to come.
    pub fn rows(&self) -> impl Iterator<Item = &Entry> {
        self.failures
            .iter()
            .chain(self.arrivals.iter())
            .chain(self.waiting.iter())
    }

    /// Takes `key` off the files to come: from the listed ones, or from the
    /// count of the rest.
    fn take_waiting(&mut self, key: &str) {
        let before = self.waiting.len();
        self.waiting.retain(|w| w.key != key);
        if self.waiting.len() == before {
            self.waiting_more = self.waiting_more.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(n: usize) -> Vec<(String, String)> {
        (0..n)
            .map(|i| (format!("k{i}"), format!("Track {i}")))
            .collect()
    }

    fn names(list: &TransferList) -> Vec<(&str, &State)> {
        list.rows().map(|e| (e.name.as_str(), &e.state)).collect()
    }

    #[test]
    fn a_name_is_the_file_without_folder_and_extension() {
        assert_eq!(display_name("u2/Artist - Title.mp3"), "Artist - Title");
        assert_eq!(display_name("C:\\Music\\a.b.flac"), "a.b");
        assert_eq!(display_name("plain"), "plain");
        assert_eq!(display_name(".hidden"), ".hidden");
        assert_eq!(display_name("dir/"), "dir/");
    }

    #[test]
    fn arrivals_come_first_newest_on_top_and_leave_the_waiting_rows() {
        let mut list = TransferList::new(3);
        list.set_waiting(files(3), 3);
        list.arrive("k0", "Track 0");
        list.arrive("k1", "Track 1");
        assert_eq!(
            names(&list),
            [
                ("Track 1", &State::Arrived),
                ("Track 0", &State::Arrived),
                ("Track 2", &State::Waiting),
            ]
        );
        assert_eq!((list.arrived(), list.total(), list.waiting()), (2, 3, 1));
        assert!(list.active());
        list.arrive("k2", "Track 2");
        assert!(!list.active(), "all here");
        assert!((list.fraction() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn memory_is_bounded_and_the_rest_is_counted() {
        let mut list = TransferList::new(1000);
        list.set_waiting(files(1000), 1000);
        assert_eq!(list.rows().count(), KEEP_WAITING);
        assert_eq!(list.waiting_more(), 1000 - KEEP_WAITING);
        for (key, name) in files(100) {
            list.arrive(&key, &name);
        }
        assert_eq!(list.arrived(), 100);
        assert_eq!(
            list.waiting(),
            900,
            "a file not listed is taken off the count"
        );
        assert_eq!(list.rows().count(), KEEP_ARRIVED);
        assert_eq!(list.rows().next().unwrap().name, "Track 99");
        for i in 0..KEEP_FAILED + 5 {
            list.fail(&format!("f{i}"), "x", "no");
        }
        assert_eq!(list.failed(), KEEP_FAILED + 5);
    }

    #[test]
    fn a_failure_stays_in_sight_until_the_file_arrives() {
        let mut list = TransferList::new(2);
        list.set_waiting(files(2), 2);
        list.fail("k0", "Track 0", "the network dropped");
        list.fail("k0", "Track 0", "again");
        assert_eq!(list.failed(), 1, "one row per file");
        // A source that lists what it needs again: the failed one is not
        // listed twice.
        list.set_waiting(files(2), 2);
        assert_eq!(
            names(&list),
            [
                ("Track 0", &State::Failed("again".to_owned())),
                ("Track 1", &State::Waiting),
            ]
        );
        list.arrive("k0", "Track 0");
        assert_eq!(list.failed(), 0);
        list.fail("k1", "Track 1", "gone");
        list.retain_failed(|key| key != "k1");
        assert_eq!(list.failed(), 0, "no longer wanted");
    }

    #[test]
    fn a_recounting_source_sets_the_counts() {
        let mut list = TransferList::default();
        assert!(!list.active());
        list.set_counts(12, 340);
        assert_eq!((list.arrived(), list.total()), (12, 340));
        list.arrive("a", "A");
        assert_eq!(list.arrived(), 13);
        list.set_counts(400, 340);
        assert_eq!(list.arrived(), 340, "never more than the total");
    }
}
