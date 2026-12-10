//! When the Diagnose recorder writes a spike file: the rules, apart from the
//! thread that applies them (`watch`).

use fades_engine::callback_ring::CallbackRecord;

/// A callback that takes this share of its budget (permille) is a spike.
pub const THRESHOLD_PERMILLE: u64 = 800;
/// The file holds this long before the spike...
pub const BEFORE_NS: u64 = 2_000_000_000;
/// ...and this long after it: the watcher waits that long to write it.
pub const AFTER_NS: u64 = 1_000_000_000;
/// At most one file this often; the spikes between are counted.
pub const GAP_NS: u64 = 5_000_000_000;
/// Spike files kept in the folder; the oldest go first.
pub const KEEP_FILES: usize = 50;

/// Why a callback set a spike off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// It took this share of its budget (permille).
    Slow(u64),
    /// The device counted dropouts since the record before.
    Dropouts(u32),
}

impl Reason {
    pub fn describe(self) -> String {
        match self {
            Self::Slow(permille) => format!(
                "a callback took {} % of its budget (threshold {} %)",
                permille / 10,
                THRESHOLD_PERMILLE / 10
            ),
            Self::Dropouts(n) => format!("the device counted {n} dropout(s)"),
        }
    }
}

/// Whether `record` (following `before`, when there is one) sets a spike off.
pub fn spike_reason(
    record: &CallbackRecord,
    before: Option<&CallbackRecord>,
    sample_rate: u32,
) -> Option<Reason> {
    let dropouts = before.map_or(0, |b| record.xruns.wrapping_sub(b.xruns));
    // A counter that went down (a new engine) is not a dropout.
    if dropouts > 0 && dropouts < u32::MAX / 2 {
        return Some(Reason::Dropouts(dropouts));
    }
    let load = record.load_permille(sample_rate);
    (load >= THRESHOLD_PERMILLE).then_some(Reason::Slow(load))
}

/// The files to come: one spike waits until it is [`AFTER_NS`] old, the
/// spikes until the next file may start are counted, not written.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Schedule {
    /// The spike a file waits for, and why.
    pending: Option<(u64, Reason)>,
    /// The spike of the last file written.
    last: Option<u64>,
    /// Spikes not written since the last file.
    skipped: u64,
}

/// A file to write now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub spike_ns: u64,
    pub reason: Reason,
    /// Spikes not written since the file before.
    pub skipped: u64,
}

impl Schedule {
    /// A spike at `at_ns`.
    pub fn spike(&mut self, at_ns: u64, reason: Reason) {
        if let Some((pending, _)) = self.pending {
            // Inside the coming file's window: it will be in it.
            if at_ns <= pending + AFTER_NS {
                return;
            }
        }
        let too_soon = self.last.is_some_and(|last| at_ns < last + GAP_NS);
        if too_soon || self.pending.is_some() {
            self.skipped += 1;
        } else {
            self.pending = Some((at_ns, reason));
        }
    }

    /// The file to write at `now_ns`, if one is due.
    pub fn due(&mut self, now_ns: u64) -> Option<Due> {
        let (spike_ns, reason) = self.pending?;
        if now_ns < spike_ns + AFTER_NS {
            return None;
        }
        self.pending = None;
        self.last = Some(spike_ns);
        Some(Due {
            spike_ns,
            reason,
            skipped: std::mem::take(&mut self.skipped),
        })
    }
}

/// The spike files to delete so that `keep` stay, of the folder's `names`:
/// the oldest (the names sort by time).
pub fn to_delete(names: &[String], keep: usize) -> Vec<String> {
    let mut spikes: Vec<&String> = names.iter().filter(|n| is_spike_file(n)).collect();
    spikes.sort();
    let over = spikes.len().saturating_sub(keep);
    spikes.into_iter().take(over).cloned().collect()
}

/// Whether `name` is a spike file's name.
pub fn is_spike_file(name: &str) -> bool {
    name.starts_with("spike-")
        && std::path::Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(super::file::EXTENSION))
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = 1_000_000_000;

    fn record(took_ns: u32, xruns: u32) -> CallbackRecord {
        CallbackRecord {
            took_ns,
            frames: 256,
            xruns,
            ..CallbackRecord::default()
        }
    }

    #[test]
    fn a_callback_from_eighty_percent_of_its_budget_is_a_spike() {
        // 256 frames at 48 kHz: 5.33 ms.
        assert_eq!(spike_reason(&record(4_200_000, 0), None, 48_000), None);
        assert_eq!(
            spike_reason(&record(4_300_000, 0), None, 48_000),
            Some(Reason::Slow(806))
        );
    }

    #[test]
    fn dropouts_counted_by_the_device_are_a_spike_too() {
        let before = record(1_000_000, 3);
        assert_eq!(
            spike_reason(&record(1_000_000, 5), Some(&before), 48_000),
            Some(Reason::Dropouts(2))
        );
        assert_eq!(
            spike_reason(&record(1_000_000, 3), Some(&before), 48_000),
            None
        );
        assert_eq!(
            spike_reason(&record(1_000_000, 0), Some(&before), 48_000),
            None,
            "a counter that went down"
        );
    }

    #[test]
    fn a_file_waits_a_second_after_its_spike() {
        let mut schedule = Schedule::default();
        assert_eq!(schedule.due(10 * S), None);
        schedule.spike(10 * S, Reason::Slow(900));
        assert_eq!(schedule.due(10 * S + AFTER_NS - 1), None);
        let due = schedule.due(11 * S).unwrap();
        assert_eq!((due.spike_ns, due.skipped), (10 * S, 0));
        assert_eq!(schedule.due(12 * S), None, "once");
    }

    #[test]
    fn spikes_in_the_coming_files_window_are_in_it_and_later_ones_are_counted() {
        let mut schedule = Schedule::default();
        schedule.spike(10 * S, Reason::Slow(900));
        schedule.spike(10 * S + S / 2, Reason::Slow(950));
        assert_eq!(schedule.due(11 * S).unwrap().skipped, 0, "in the file");
        // Until five seconds after the last file's spike: counted.
        schedule.spike(12 * S, Reason::Slow(900));
        schedule.spike(14 * S, Reason::Dropouts(1));
        assert_eq!(schedule.due(20 * S), None, "none written");
        schedule.spike(15 * S, Reason::Slow(1200));
        let due = schedule.due(16 * S).unwrap();
        assert_eq!(due.spike_ns, 15 * S);
        assert_eq!(due.reason, Reason::Slow(1200));
        assert_eq!(due.skipped, 2);
    }

    #[test]
    fn the_folder_keeps_the_newest_spike_files_only() {
        let names: Vec<String> = [
            "spike-20261210-185130.json",
            "Fades.log",
            "spike-20261210-185129.json",
            "spike-20261211-090000.json",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(to_delete(&names, 2), ["spike-20261210-185129.json"]);
        assert_eq!(to_delete(&names, 50), Vec::<String>::new());
    }
}
