//! Pacing: when it is tight (`realtime_stems::tight`: three decks or more
//! with realtime stems, or the audio near its limit lately), a deck plays
//! and every deck on a realtime job has [`PACE_LEAD_S`] of stems ahead of
//! its playhead (in playing time), the separator rests instead of starting
//! another window, so the graphics processor and the helper threads are not
//! kept busy when no deck needs them. Otherwise it runs back to back, so the
//! tracks finish and are saved soon after they are loaded. The rule is
//! `realtime_stems::pace`.
//!
//! The worker rests on its own thread's park: it looks again after
//! [`PACE_RECHECK`], or at once when a deck is loaded or jumps
//! (`LiveShared::wake`). A window still on its way (the overlap's pending
//! one) is finished before resting, so the decks hold every block the lead
//! counts. The governor is not asked while the worker rests: a dropout then
//! is judged, at the next window, as one that came while the separator was
//! not running.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use fades_separate::Separator;

use super::{LiveShared, LiveWorker, Step};
use crate::realtime_stems::{
    self, DeckLead, PACE_LEAD_S, PACE_RECHECK, Pace, STRAIN_FOR, TIGHT_DECKS, Tight,
};
use crate::stem_jobs::governor::NEAR_PERMILLE;

/// The Diagnose recorder's mark when pacing begins (1) and ends (0).
const PACED_MARK: &str = "stems paced";

/// When the audio was last near its limit, by the governor's own signs: a
/// dropout the engine counted, or a recent load (p99) at the level where
/// the governor holds a window back ([`NEAR_PERMILLE`]). Watched at every
/// step, the resting ones too.
#[derive(Debug, Default)]
pub(super) struct Strain {
    /// The dropouts at the last look; `None` before the first (what the
    /// engine counted before the worker began is not counted).
    dropouts: Option<u64>,
    at: Option<Instant>,
}

impl Strain {
    /// Looks at the engine's `dropouts` so far and its recent load at
    /// `now`: how long ago the audio was last near its limit.
    pub(super) fn observe(
        &mut self,
        now: Instant,
        dropouts: u64,
        load_permille: u64,
    ) -> Option<Duration> {
        let dropped = self
            .dropouts
            .replace(dropouts)
            .is_some_and(|before| dropouts > before);
        if dropped || load_permille >= NEAR_PERMILLE {
            self.at = Some(now);
        }
        self.at.map(|at| now.saturating_duration_since(at))
    }
}

/// What a look at the decks decided.
struct Judged {
    pace: Pace,
    tight: Option<Tight>,
    playing: bool,
    /// The deck nearest its edge (`realtime_stems::least_ahead`).
    least: Option<f64>,
}

impl LiveWorker {
    /// Rests when it is tight and every deck is far enough ahead: the step
    /// it came to; `None`: the next window runs.
    pub(super) fn pace(
        &mut self,
        shared: &Mutex<LiveShared>,
        separator: &mut Separator,
    ) -> Option<Step> {
        let now = Instant::now();
        let judged = {
            let mut shared = shared.lock().ok()?;
            let judged = self.judge(&shared, now);
            self.space(&shared, now, separator.quality());
            if judged.pace == Pace::Wait {
                // Before the lock is let go: a wake from now on is not lost.
                shared.worker = Some(std::thread::current());
            }
            judged
        };
        let tight = match (judged.pace, judged.tight) {
            (Pace::Wait, Some(tight)) => tight,
            // A top-up within a paced stretch: it goes on.
            (Pace::TopUp, _) => return None,
            _ => {
                self.unpace(&run_reason(&judged));
                return None;
            }
        };
        if self.pipe.has_pending() {
            let turn = self.settle(shared, separator);
            return Some(self.close(shared, turn));
        }
        if self.paced.is_none() {
            self.paced = Some(now);
            log::info!("{}", paced_line(tight, judged.least));
            crate::spikes::mark(PACED_MARK, 1);
        }
        std::thread::park_timeout(PACE_RECHECK);
        Some(Step::Paused)
    }

    /// Ends a paced stretch, saying `why`.
    pub(super) fn unpace(&mut self, why: &str) {
        if let Some(since) = self.paced.take() {
            log::info!("{}", unpaced_line(since.elapsed(), why));
            crate::spikes::mark(PACED_MARK, 0);
        }
    }

    /// The pacing rule on what the worker sees at `now`.
    fn judge(&mut self, shared: &LiveShared, now: Instant) -> Judged {
        let leads = self.leads(shared, now);
        let audio = shared.audio;
        let strained = self
            .strain
            .observe(now, audio.dropouts, audio.load_permille);
        let tight = realtime_stems::tight(leads.len(), strained);
        Judged {
            pace: realtime_stems::pace(audio.playing, &leads, tight),
            tight,
            playing: audio.playing,
            least: realtime_stems::least_ahead(&leads),
        }
    }

    /// Every deck on a job this worker separates: its stems ahead of where
    /// its playhead is `now`.
    pub(super) fn leads(&self, shared: &LiveShared, now: Instant) -> Vec<DeckLead> {
        let mut leads = Vec::new();
        for job in &shared.jobs {
            let Some(run) = self.running.get(&job.id) else {
                continue;
            };
            let end_s = job.mix.duration_s();
            for sink in &job.sinks {
                let age_s = now.saturating_duration_since(sink.seen).as_secs_f64();
                let at = realtime_stems::playhead_now(sink.playhead_s, sink.speed, age_s);
                leads.push(DeckLead {
                    lead_s: run.job.lead_s(at),
                    speed: sink.speed,
                    rest_s: end_s - at,
                });
            }
        }
        leads
    }
}

/// Seconds ahead in words: stems to the end of the track last for ever.
fn ahead_text(least: Option<f64>) -> String {
    match least {
        Some(s) if s.is_finite() => format!("{s:.1} s"),
        Some(_) => "to the end of its track".to_owned(),
        None => "none".to_owned(),
    }
}

/// The log line when pacing begins: why it is tight, and the deck nearest
/// its edge.
fn paced_line(tight: Tight, least: Option<f64>) -> String {
    format!(
        "realtime stems: pacing ({}): every deck {PACE_LEAD_S:.0} s ahead or more (least {}), pausing until one is under it",
        tight.text(),
        ahead_text(least)
    )
}

/// Why the separator runs again after a paced stretch.
fn run_reason(judged: &Judged) -> String {
    if judged.tight.is_none() {
        format!(
            "no longer tight (under {TIGHT_DECKS} decks with live stems, the audio calm for {} s)",
            STRAIN_FOR.as_secs()
        )
    } else if judged.playing {
        format!("a deck is {} ahead", ahead_text(judged.least))
    } else {
        "no deck plays".to_owned()
    }
}

/// The log line when a paced stretch of `rested` ends.
fn unpaced_line(rested: Duration, why: &str) -> String {
    format!(
        "realtime stems: pacing ends after {:.1} s: {why}",
        rested.as_secs_f64()
    )
}

#[cfg(test)]
mod tests {
    use super::super::{LiveRequest, Running};
    use super::*;
    use crate::stem_jobs::Audio;
    use fades_engine::Track;
    use fades_separate::{Progressive, Quality};
    use std::path::PathBuf;
    use std::sync::Arc;

    fn request(deck: usize, mix: &Arc<Track>) -> LiveRequest {
        LiveRequest {
            deck,
            track: i64::try_from(deck).unwrap_or(0),
            file: PathBuf::from("song.mp3"),
            mix: Arc::clone(mix),
            targets: Vec::new(),
            trim: None,
            stream: None,
        }
    }

    /// A worker separating `mix` on each of `decks` decks (a track each),
    /// with the first `windows` windows of each done, the decks playing
    /// from the start.
    fn worker_with(mix: &Arc<Track>, decks: usize, windows: usize) -> (LiveWorker, LiveShared) {
        let mut shared = LiveShared::default();
        let mut worker = LiveWorker::default();
        let segment = Quality::Short.geometry().segment;
        for deck in 0..decks {
            shared.start(request(deck, mix));
            shared.set_playhead(deck, 0.0, 1.0);
            let mut job = Progressive::new(Arc::clone(mix), Quality::Short);
            for k in 0..windows {
                job.add(k, &vec![0.1; 2 * 4 * segment]);
            }
            let id = shared.jobs[deck].id;
            let running = Running {
                job,
                started: Instant::now(),
                working: Duration::ZERO,
            };
            worker.running.insert(id, running);
        }
        shared.set_audio(playing(0, 0));
        (worker, shared)
    }

    fn playing(dropouts: u64, load_permille: u64) -> Audio {
        Audio {
            playing: true,
            decks_playing: 1,
            dropouts,
            load_permille,
            ..Audio::default()
        }
    }

    fn pace_of(worker: &mut LiveWorker, shared: &LiveShared) -> Pace {
        worker.judge(shared, Instant::now()).pace
    }

    fn mix() -> Arc<Track> {
        Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 44_100 * 60]))
    }

    #[test]
    fn three_decks_rest_once_far_ahead_and_not_after_a_jump() {
        let mix = mix();
        let (mut worker, shared) = worker_with(&mix, 3, 1);
        assert_eq!(pace_of(&mut worker, &shared), Pace::Run, "about 3 s ahead");
        let (mut worker, shared) = worker_with(&mix, 3, 3);
        assert_eq!(pace_of(&mut worker, &shared), Pace::TopUp, "about 9 s");
        let (mut worker, mut shared) = worker_with(&mix, 3, 5);
        assert_eq!(pace_of(&mut worker, &shared), Pace::Wait, "about 15 s");
        shared.set_playhead(1, 40.0, 1.0);
        assert_eq!(pace_of(&mut worker, &shared), Pace::Run, "jumped past");
        shared.set_playhead(1, 0.0, 1.0);
        shared.set_audio(Audio::default());
        assert_eq!(
            pace_of(&mut worker, &shared),
            Pace::Run,
            "nothing plays: it goes on"
        );
    }

    #[test]
    fn two_decks_rest_only_after_the_audio_was_near_its_limit() {
        let mix = mix();
        let (mut worker, mut shared) = worker_with(&mix, 2, 5);
        assert_eq!(
            pace_of(&mut worker, &shared),
            Pace::Run,
            "calm: back to back, so the tracks finish"
        );
        shared.set_audio(playing(3, 0));
        let judged = worker.judge(&shared, Instant::now());
        assert_eq!(judged.pace, Pace::Wait, "a dropout");
        assert!(matches!(judged.tight, Some(Tight::Audio(_))));
        let (mut worker, mut shared) = worker_with(&mix, 2, 5);
        shared.set_audio(playing(0, NEAR_PERMILLE));
        assert_eq!(pace_of(&mut worker, &shared), Pace::Wait, "a load near");
    }

    #[test]
    fn the_strain_is_the_last_dropout_or_load_near_the_limit() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut strain = Strain::default();
        assert_eq!(strain.observe(t0, 5, 0), None, "dropouts before it began");
        assert_eq!(strain.observe(at(1), 5, NEAR_PERMILLE - 1), None);
        assert_eq!(strain.observe(at(2), 6, 0), Some(Duration::ZERO));
        assert_eq!(strain.observe(at(14), 6, 0), Some(Duration::from_secs(12)));
        assert_eq!(
            strain.observe(at(20), 6, NEAR_PERMILLE),
            Some(Duration::ZERO)
        );
        assert_eq!(strain.observe(at(21), 2, 0), Some(Duration::from_secs(1)));
    }

    #[test]
    fn a_new_deck_or_a_jump_wakes_the_resting_worker() {
        let mix = mix();
        let mut shared = LiveShared {
            worker: Some(std::thread::current()),
            ..LiveShared::default()
        };
        let wait = || {
            let began = Instant::now();
            std::thread::park_timeout(Duration::from_secs(20));
            began.elapsed() < Duration::from_secs(10)
        };
        shared.start(request(0, &mix));
        assert!(wait(), "a deck needs stems");
        shared.set_playhead(0, 30.0, 1.0);
        assert!(wait(), "a jump");
    }

    #[test]
    fn the_log_says_why_pacing_begins_and_why_it_ends() {
        assert_eq!(
            paced_line(Tight::Decks(3), Some(10.04)),
            "realtime stems: pacing (3 decks with live stems): every deck 10 s ahead or more (least 10.0 s), pausing until one is under it"
        );
        assert!(
            paced_line(Tight::Audio(Duration::from_secs(12)), Some(f64::INFINITY))
                .contains("pacing (audio near its limit 12 s ago): every deck")
        );
        let judged = |tight, playing, least| Judged {
            pace: Pace::Run,
            tight,
            playing,
            least,
        };
        let three = Some(Tight::Decks(3));
        assert_eq!(
            run_reason(&judged(three, true, Some(3.24))),
            "a deck is 3.2 s ahead"
        );
        assert_eq!(run_reason(&judged(three, false, None)), "no deck plays");
        assert_eq!(
            run_reason(&judged(None, true, Some(30.0))),
            "no longer tight (under 3 decks with live stems, the audio calm for 30 s)"
        );
        assert_eq!(
            unpaced_line(Duration::from_millis(42_500), "a deck is 0.0 s ahead"),
            "realtime stems: pacing ends after 42.5 s: a deck is 0.0 s ahead"
        );
    }
}
