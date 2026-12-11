//! From what the runner observed in one scenario run to the capability
//! crate's [`Measured`]: the aggregation of the callback histogram, the
//! footprint and the live windows. Pure.

use fades_capability::model::{load_pct, max_load_pct, mean_load_pct};
use fades_capability::{Measured, Scenario, StemMode};

use crate::device_test::audio::PhaseStats;
use crate::device_test::stems::median;

const MIB: u64 = 1 << 20;

/// What the runner saw during the counted time of one run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Observed {
    /// The callbacks' histogram, dropouts and worst callback.
    pub stats: PhaseStats,
    /// The app's highest footprint, when the system tells (MiB).
    pub footprint_peak_mib: Option<u32>,
    /// What the platform lets the app use (MiB), where it is limited.
    pub ceiling_mib: Option<u32>,
    /// The seconds each window of live separation took, in order.
    pub windows: Vec<f32>,
    /// The seconds a window of the model has (its hop).
    pub hop_s: f32,
    /// The least seconds of ready stems any deck had ahead of its playhead,
    /// each deck from its second window on (live stems).
    pub min_stem_buffer_s: Option<f32>,
    /// How long the slowest deck waited from play to its first stems (live
    /// stems).
    pub first_stems_s: Option<f32>,
    /// The callback's period in milliseconds.
    pub period_ms: f32,
}

/// A run's counted numbers so far, while it plays: what its row shows until
/// the result comes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoFar {
    pub dropouts: u32,
    /// The mean load, the 99th slowest callback's and the slowest one's, in
    /// percent of the callback's time, as the result has them.
    pub avg_load_pct: f32,
    pub p99_load_pct: f32,
    pub max_load_pct: f32,
}

/// The numbers so far of a run whose counted callbacks so far are `stats`
/// (their histogram, dropouts and slowest callback), each `period_ms` long,
/// read as [`measured`] reads them at the end; none before a callback is
/// counted.
pub fn so_far(stats: &PhaseStats, period_ms: f32) -> Option<SoFar> {
    stats.headroom_pct().map(|headroom| SoFar {
        dropouts: stats.dropouts,
        avg_load_pct: stats.mean_permille.map_or(0.0, mean_load_pct),
        p99_load_pct: load_pct(headroom),
        max_load_pct: max_load_pct(stats.worst_ms, period_ms),
    })
}

/// The preparer's slowest recent start and the blocks a start lands after
/// (K), for Light and Fine on a track and on stems (in that order), as the
/// run's log line has them.
pub fn prepare_text(worst_ns: [u64; 4], leads: [usize; 4]) -> String {
    let ms = |ns: u64| ns as f64 / 1e6;
    format!(
        "preparer worst Light {:.2}/{:.2} ms, Fine {:.2}/{:.2} ms (track/stems), K Light {}/{}, Fine {}/{}",
        ms(worst_ns[0]),
        ms(worst_ns[1]),
        ms(worst_ns[2]),
        ms(worst_ns[3]),
        leads[0],
        leads[1],
        leads[2],
        leads[3],
    )
}

/// The callback's period in milliseconds.
pub fn period_ms(frames: u32, rate: u32) -> f32 {
    frames as f32 / rate.max(1) as f32 * 1e3
}

/// The most the app may use on a memory-limited platform: the footprint now
/// plus what the system still allows (the figure the platform stops the app
/// at); none where the platform does not limit it or does not tell.
pub fn ceiling_mib(limited: bool, footprint: Option<u64>, available: Option<u64>) -> Option<u32> {
    if !limited {
        return None;
    }
    let total = footprint?.checked_add(available?)?;
    Some(u32::try_from(total / MIB).unwrap_or(u32::MAX))
}

/// The measured scenario: the 99th slowest callback's headroom (none counted
/// is none left), the mean load, the dropouts, and for live separation the
/// middle window (for information) and the least stem buffer.
pub fn measured(s: Scenario, o: &Observed) -> Measured {
    let live = s.stems == StemMode::Realtime;
    Measured {
        decks: s.decks,
        stems: s.stems,
        dropouts: o.stats.dropouts,
        // The stream's stalls are counted in its dropouts already.
        stalls: 0,
        headroom_p99_pct: o.stats.headroom_pct().unwrap_or(0.0),
        avg_load_pct: o.stats.mean_permille.map_or(0.0, mean_load_pct),
        worst_ms: o.stats.worst_ms,
        period_ms: o.period_ms,
        footprint_peak_mib: o.footprint_peak_mib,
        memory_ceiling_mib: o.ceiling_mib,
        window_s: (live && !o.windows.is_empty()).then(|| median(o.windows.clone())),
        hop_s: o.hop_s,
        min_stem_buffer_s: o.min_stem_buffer_s.filter(|_| live),
        first_stems_s: o.first_stems_s.filter(|_| live),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_capability::KeylockQuality;

    #[test]
    fn the_log_line_has_the_preparers_times_and_leads() {
        let text = prepare_text([210_000, 800_000, 2_100_000, 5_300_000], [1, 1, 2, 3]);
        assert_eq!(
            text,
            "preparer worst Light 0.21/0.80 ms, Fine 2.10/5.30 ms (track/stems), K Light 1/1, Fine 2/3"
        );
    }

    fn scenario(stems: StemMode) -> Scenario {
        Scenario {
            decks: 4,
            stems,
            keylock: KeylockQuality::Fine,
        }
    }

    fn stats(p99_permille: u64, dropouts: u32) -> PhaseStats {
        PhaseStats {
            calls: 800,
            p99_permille: Some(p99_permille),
            mean_permille: Some(300),
            dropouts,
            worst_ms: 3.5,
        }
    }

    #[test]
    fn the_histogram_becomes_headroom_dropouts_and_the_worst_callback() {
        let o = Observed {
            stats: stats(400, 2),
            period_ms: 5.8,
            ..Observed::default()
        };
        let m = measured(scenario(StemMode::None), &o);
        assert!((m.headroom_p99_pct - 60.0).abs() < 1e-3);
        assert_eq!((m.dropouts, m.stalls), (2, 0));
        assert!((m.worst_ms - 3.5).abs() < 1e-6 && (m.period_ms - 5.8).abs() < 1e-6);
        assert_eq!((m.decks, m.stems), (4, StemMode::None));
        assert_eq!(m.window_s, None, "no live windows outside live stems");
    }

    #[test]
    fn nothing_counted_leaves_no_headroom_so_it_fails() {
        let o = Observed::default();
        let m = measured(scenario(StemMode::Offline), &o);
        assert!(m.headroom_p99_pct.abs() < f32::EPSILON);
    }

    #[test]
    fn live_windows_give_the_middle_one_and_the_buffer_only_in_live_stems() {
        let o = Observed {
            stats: stats(300, 0),
            windows: vec![1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 1.5],
            hop_s: 7.8,
            min_stem_buffer_s: Some(3.2),
            first_stems_s: Some(1.4),
            period_ms: 5.8,
            ..Observed::default()
        };
        let m = measured(scenario(StemMode::Realtime), &o);
        // Sorted: 1 1 1 1.5 2 2 2; the middle is 1.5.
        assert_eq!(m.window_s, Some(1.5));
        assert!((m.hop_s - 7.8).abs() < 1e-6);
        assert_eq!(m.min_stem_buffer_s, Some(3.2));
        assert_eq!(m.first_stems_s, Some(1.4));
        let plain = measured(scenario(StemMode::Offline), &o);
        assert_eq!(plain.min_stem_buffer_s, None, "only live stems have one");
        assert_eq!(plain.first_stems_s, None);
        let none = Observed {
            min_stem_buffer_s: None,
            ..o
        };
        assert_eq!(
            measured(scenario(StemMode::Realtime), &none).min_stem_buffer_s,
            None,
            "never measured stays unmeasured"
        );
    }

    #[test]
    fn the_mean_load_comes_from_the_histogram_in_percent() {
        let o = Observed {
            stats: stats(400, 0),
            ..Observed::default()
        };
        let m = measured(scenario(StemMode::None), &o);
        assert!((m.avg_load_pct - 30.0).abs() < 1e-3);
        assert!(
            measured(scenario(StemMode::None), &Observed::default())
                .avg_load_pct
                .abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn the_ceiling_is_the_footprint_and_what_is_left_only_where_memory_is_limited() {
        let gib = 1u64 << 30;
        assert_eq!(ceiling_mib(true, Some(gib), Some(gib)), Some(2048));
        assert_eq!(ceiling_mib(false, Some(gib), Some(gib)), None);
        assert_eq!(ceiling_mib(true, None, Some(gib)), None);
        assert_eq!(ceiling_mib(true, Some(gib), None), None);
    }

    #[test]
    fn the_numbers_so_far_read_the_histogram_as_the_result_will() {
        use crate::device_test::audio::{Snap, between};
        use fades_capability::model::load_pct;
        use fades_engine::load_hist::LoadHistogram;
        use std::time::Duration;

        let before = Snap::default();
        assert_eq!(
            so_far(&between(&before, &before, Duration::ZERO), 5.0),
            None
        );
        let mut hist = LoadHistogram::default();
        for load in [300, 400, 500, 650, 1200] {
            hist.record(load);
        }
        let mut after = Snap {
            hist,
            ..Snap::default()
        };
        after.stats.overruns = 1;
        after.stats.xruns = 2;
        let stats = between(&before, &after, Duration::from_millis(4));
        let now = so_far(&stats, 5.0).expect("callbacks counted");
        let at_the_end = measured(
            scenario(StemMode::None),
            &Observed {
                stats,
                ..Observed::default()
            },
        );
        assert_eq!(now.dropouts, 3, "overruns and stream errors");
        assert_eq!(now.dropouts, at_the_end.dropouts);
        assert!((now.avg_load_pct - at_the_end.avg_load_pct).abs() < f32::EPSILON);
        assert!((now.p99_load_pct - load_pct(at_the_end.headroom_p99_pct)).abs() < f32::EPSILON);
        assert!(now.p99_load_pct > now.avg_load_pct && now.avg_load_pct > 50.0);
        assert!((now.max_load_pct - 80.0).abs() < 1e-3, "4 ms of 5 ms");
    }

    #[test]
    fn the_period_is_in_milliseconds() {
        assert!((period_ms(512, 48_000) - 10.666_667).abs() < 1e-3);
        assert!(period_ms(512, 0) > 0.0, "a rate of zero does not divide");
    }
}
