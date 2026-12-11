//! The worker's side of the windows' spacing (`realtime_stems::spacing`):
//! at every look at the decks it judges the spacing for all its jobs, says
//! in the log when it changes, and has every job space the windows it has
//! not taken yet that way (`Progressive::set_overlap`; a job begun later
//! takes it at the next look). The recent seconds per window are the
//! separator's own time for each window (the whole turn on Core ML), not
//! the rests of pacing.

use std::time::{Duration, Instant};

use fades_separate::Quality;

use super::{LiveShared, LiveWorker};
use crate::realtime_stems::{self, Margin};

impl LiveWorker {
    /// Judges the spacing on what the worker sees at `now`, on the windows
    /// of `quality`, and gives it to every job.
    pub(super) fn space(&mut self, shared: &LiveShared, now: Instant, quality: Quality) {
        let leads = self.leads(shared, now);
        let margin = Margin {
            least_ahead_s: realtime_stems::least_ahead(&leads),
            per_window_s: self.recent_window_s,
            demand: realtime_stems::demand(&leads),
            stride_s: f64::from(crate::device_test::hop_s(quality)),
        };
        let next = realtime_stems::spacing(self.overlap, margin);
        if next != self.overlap {
            log::info!("{}", realtime_stems::spacing_line(next, margin));
            self.overlap = next;
        }
        for run in self.running.values_mut() {
            run.job.set_overlap(next);
        }
    }

    /// A window of `quality` that took `took` in the separator: for the
    /// Performance test and the recent seconds per window.
    pub(super) fn timed(&mut self, took: Duration, quality: Quality) {
        fades_separate::note_window(
            took,
            Duration::from_secs_f32(crate::device_test::hop_s(quality)),
        );
        self.recent_window_s = Some(realtime_stems::recent_window_s(
            self.recent_window_s,
            took.as_secs_f64(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{LiveRequest, Running};
    use super::*;
    use fades_engine::Track;
    use fades_separate::{Overlap, Progressive};
    use std::path::PathBuf;
    use std::sync::Arc;

    #[test]
    fn slow_windows_space_out_every_job_and_fast_ones_bring_them_back() {
        let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 44_100 * 120]));
        let mut shared = LiveShared::default();
        let mut worker = LiveWorker::default();
        for deck in 0..4 {
            shared.start(LiveRequest {
                deck,
                track: i64::try_from(deck).unwrap_or(0),
                file: PathBuf::from("song.mp3"),
                mix: Arc::clone(&mix),
                targets: Vec::new(),
                trim: None,
                stream: None,
            });
            shared.set_playhead(deck, 0.0, 1.0);
            let running = Running {
                job: Progressive::new(Arc::clone(&mix), Quality::Short),
                started: Instant::now(),
                working: Duration::ZERO,
            };
            worker.running.insert(shared.jobs[deck].id, running);
        }
        let windows = |w: &LiveWorker| w.running.values().map(|r| r.job.windows()).sum::<usize>();
        let before = windows(&worker);
        worker.space(&shared, Instant::now(), Quality::Short);
        assert_eq!(worker.overlap, Overlap::Normal, "nothing measured yet");
        worker.timed(Duration::from_millis(750), Quality::Short);
        worker.space(&shared, Instant::now(), Quality::Short);
        assert_eq!(worker.overlap, Overlap::Reduced, "0.75 s for four decks");
        assert!(
            worker
                .running
                .values()
                .all(|r| r.job.overlap() == Overlap::Reduced)
        );
        assert!(windows(&worker) < before, "fewer windows to run");
        // Every deck far ahead, the separator quick again.
        for run in worker.running.values_mut() {
            let out = vec![0.0; 2 * 4 * Quality::Short.geometry().segment];
            for k in 0..6 {
                run.job.add(k, &out);
            }
        }
        for _ in 0..20 {
            worker.timed(Duration::from_millis(400), Quality::Short);
        }
        worker.space(&shared, Instant::now(), Quality::Short);
        assert_eq!(worker.overlap, Overlap::Normal);
        assert!(
            worker
                .running
                .values()
                .all(|r| r.job.overlap() == Overlap::Normal)
        );
    }
}
