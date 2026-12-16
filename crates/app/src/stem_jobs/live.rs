//! Realtime separation in the stems worker: one job per track loaded
//! without stems, fed to its decks block by block, the job whose playhead
//! runs out of stems first served first, one window at a time.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fades_engine::{GrowingStems, StemBlock, Track};
use fades_separate::{Overlap, Progressive, Quality, Separator};

use super::Finished;
use super::governor::{Advice, Audio, Governor};
use crate::realtime_stems::{self, Need};

mod moving;
#[cfg(test)]
pub(crate) use moving::move_asked;
use moving::on_flash;
pub use moving::{MoveCandidate, Written, hint_switch, pick_move, switch_ready};
mod overlap;
use overlap::Turn;
mod pacing;
mod spacing;
#[cfg(test)]
mod stream_tests;

/// A deck asking for realtime stems.
#[derive(Debug, Clone)]
pub struct LiveRequest {
    pub deck: usize,
    pub track: i64,
    /// The track's file (its name names the stem file).
    pub file: PathBuf,
    /// The mix the deck plays.
    pub mix: Arc<Track>,
    /// Where the finished stems go, tried in order.
    pub targets: Vec<PathBuf>,
    /// The cache folder to keep under a size (bytes) after saving.
    pub trim: Option<(PathBuf, u64)>,
    /// The raw file the stems go to and play from, when they stream
    /// (`streaming::live_stems_stream`); `None`: in memory.
    pub stream: Option<PathBuf>,
}

#[derive(Debug)]
struct Sink {
    deck: usize,
    growing: Arc<GrowingStems>,
    playhead_s: f64,
    speed: f64,
    /// When the playhead was given (pacing moves it on from there).
    seen: Instant,
    /// The stems on their way from memory to flash (`moving`).
    moving: moving::Move,
}

#[derive(Debug)]
struct LiveJob {
    id: u64,
    track: i64,
    file: PathBuf,
    mix: Arc<Track>,
    targets: Vec<PathBuf>,
    trim: Option<(PathBuf, u64)>,
    sinks: Vec<Sink>,
}

/// The realtime jobs, shared by the app (which adds decks, moves playheads
/// and stops) and the worker (which separates).
#[derive(Debug, Default)]
pub struct LiveShared {
    jobs: Vec<LiveJob>,
    next_id: u64,
    audio: Audio,
    /// The worker's thread while it rests (`pacing`): a new deck or a jump
    /// wakes it.
    worker: Option<std::thread::Thread>,
}

/// The stems' store for `request`: its raw file when they stream and the
/// file can be made, else memory. The rule that sent them to flash said so
/// and why (`streaming::live_stems_target`).
fn growing_for(request: &LiveRequest) -> GrowingStems {
    let mix = &request.mix;
    let streamed = request.stream.as_ref().and_then(|path| {
        on_flash(mix, path.clone())
            .map_err(|e| {
                log::warn!(
                    "streaming: the live stems of deck {} stay in memory: {e}",
                    request.deck
                );
            })
            .ok()
    });
    streamed.unwrap_or_else(|| GrowingStems::new(Arc::clone(mix)))
}

impl LiveShared {
    /// Starts realtime stems for a deck; a track already separating for
    /// another deck shares that job.
    pub fn start(&mut self, request: LiveRequest) -> Arc<GrowingStems> {
        self.stop(request.deck);
        let growing = Arc::new(growing_for(&request));
        let sink = Sink {
            deck: request.deck,
            growing: Arc::clone(&growing),
            playhead_s: 0.0,
            speed: 0.0,
            seen: Instant::now(),
            moving: moving::Move::default(),
        };
        self.wake();
        if let Some(job) = self.jobs.iter_mut().find(|j| j.track == request.track) {
            if let Some(other) = job.sinks.first() {
                for b in 0..other.growing.blocks() {
                    if let Some(block) = other.growing.block(b) {
                        growing.publish(b, block);
                    }
                }
            }
            job.sinks.push(sink);
            return growing;
        }
        self.next_id += 1;
        self.jobs.push(LiveJob {
            id: self.next_id,
            track: request.track,
            file: request.file,
            mix: request.mix,
            targets: request.targets,
            trim: request.trim,
            sinks: vec![sink],
        });
        growing
    }

    /// The deck no longer plays the track: its job goes when no deck is
    /// left on it.
    pub fn stop(&mut self, deck: usize) {
        for job in &mut self.jobs {
            job.sinks.retain(|s| s.deck != deck);
        }
        self.jobs.retain(|j| !j.sinks.is_empty());
    }

    pub fn set_playhead(&mut self, deck: usize, playhead_s: f64, speed: f64) {
        let mut jumped = false;
        for sink in self.jobs.iter_mut().flat_map(|j| &mut j.sinks) {
            if sink.deck == deck {
                jumped |= realtime_stems::jumped(sink.playhead_s, playhead_s);
                sink.playhead_s = playhead_s;
                sink.speed = speed;
                sink.seen = Instant::now();
            }
        }
        if jumped {
            self.wake();
        }
    }

    /// Wakes the worker when it rests (a deck may need stems now).
    fn wake(&self) {
        if let Some(worker) = &self.worker {
            worker.unpark();
        }
    }

    /// The stems growing on a deck.
    pub fn growing(&self, deck: usize) -> Option<Arc<GrowingStems>> {
        self.jobs
            .iter()
            .flat_map(|j| &j.sinks)
            .find(|s| s.deck == deck)
            .map(|s| Arc::clone(&s.growing))
    }

    /// What the engine says now: whether a deck plays, and its dropouts.
    pub fn set_audio(&mut self, audio: Audio) {
        self.audio = audio;
    }

    /// Whether a deck plays.
    pub fn playing(&self) -> bool {
        self.audio.playing
    }

    /// Whether a deck other than `deck` has stems separating.
    pub fn others(&self, deck: usize) -> bool {
        self.others_count(deck) > 0
    }

    /// How many decks other than `deck` have realtime stems separating.
    pub fn others_count(&self, deck: usize) -> usize {
        let mut seen = [false; fades_engine::DECKS];
        for s in self.jobs.iter().flat_map(|j| &j.sinks) {
            if s.deck != deck
                && let Some(slot) = seen.get_mut(s.deck)
            {
                *slot = true;
            }
        }
        seen.iter().filter(|&&s| s).count()
    }

    pub fn has_track(&self, track: i64) -> bool {
        self.jobs.iter().any(|j| j.track == track)
    }

    pub fn has_work(&self) -> bool {
        !self.jobs.is_empty()
    }

    /// Ends every job (the decks keep playing the mix); their tracks.
    pub fn clear(&mut self) -> Vec<i64> {
        self.jobs.drain(..).map(|j| j.track).collect()
    }
}

/// What one step of the worker did.
#[derive(Debug)]
pub enum Step {
    Idle,
    Worked,
    /// Stopped to give way to the audio.
    Paused,
    Done(Finished),
}

#[derive(Debug)]
struct Running {
    job: Progressive,
    /// When the job began (for the log).
    started: std::time::Instant,
    /// Time spent inside the separator's windows (for the log).
    working: Duration,
}

/// The worker's side: the separation state of each job.
#[derive(Debug, Default)]
pub struct LiveWorker {
    running: HashMap<u64, Running>,
    governor: Governor,
    /// Windows the separator ran so far (the performance test counts them).
    ran: u64,
    /// The windows on Core ML between steps (`overlap`).
    pipe: overlap::Pipe,
    /// Since when the separator rests while every deck is far ahead
    /// (`pacing`); `None`: it is not paced.
    paced: Option<Instant>,
    /// When the audio was last near its limit (whether pacing may engage).
    strain: pacing::Strain,
    /// The spacing of the windows (`spacing`).
    overlap: Overlap,
    /// The separator's recent seconds per window; `None` before its first.
    recent_window_s: Option<f64>,
}

/// What the worker takes from the shared state for one step.
struct Chosen {
    id: u64,
    playhead_s: f64,
    sinks: Vec<Arc<GrowingStems>>,
    /// Seconds until its deck that needs stems first reaches their end.
    deadline_s: f64,
}

impl LiveWorker {
    /// The windows the separator ran so far.
    pub fn windows_run(&self) -> u64 {
        self.ran
    }

    /// Runs one window of the job that needs it most.
    pub fn step(&mut self, shared: &Mutex<LiveShared>, separator: &mut Separator) -> Step {
        // Between windows: no block is published while the stems move.
        moving::move_asked(shared);
        self.reopen_ahead(separator.overlaps());
        let Some(chosen) = self.choose(shared, separator.quality()) else {
            self.unpace("no deck has realtime stems to come");
            if self.pipe.has_pending() {
                let turn = self.settle(shared, separator);
                return self.close(shared, turn);
            }
            self.governor.idle();
            return Step::Idle;
        };
        if let Some(step) = self.pace(shared, separator) {
            return step;
        }
        let audio = shared.lock().map_or_else(|_| Audio::default(), |s| s.audio);
        let threads = fades_separate::threads_for_audio(audio.decks_playing, audio.keylock);
        match self
            .governor
            .advise(std::time::Instant::now(), audio, threads, chosen.deadline_s)
        {
            Advice::Wait(left) => {
                let ms = i64::try_from(left.as_millis()).unwrap_or(i64::MAX);
                crate::spikes::mark("stems governor wait ms", ms);
                std::thread::sleep(left.min(Duration::from_millis(100)));
                return Step::Paused;
            }
            Advice::Run(n) => {
                crate::spikes::mark(
                    "stems governor threads",
                    i64::try_from(n).unwrap_or(i64::MAX),
                );
                if let Err(e) = separator.set_threads(n) {
                    log::warn!("realtime stems: cannot change to {n} threads: {e}");
                }
            }
        }
        if separator.overlaps() {
            let turn = self.turn(shared, separator, chosen, overlap::OVERLAP);
            return self.close(shared, turn);
        }
        if self.pipe.has_pending() {
            // Core ML was given up with a window on its way.
            let turn = self.settle(shared, separator);
            return self.close(shared, turn);
        }
        let Some(run) = self.running.get_mut(&chosen.id) else {
            return Step::Idle;
        };
        if let Some(k) = run.job.next_window(Some(chosen.playhead_s)) {
            if run.job.windows_done() == 0 {
                log::info!("realtime stems: separating on the {}", separator.device());
            }
            let first = run.job.windows_done() == 0;
            let phase = crate::memory::phase();
            let began = std::time::Instant::now();
            let span = crate::spikes::span("stems window");
            let ran = separator.run(&mut run.job, k);
            drop(span);
            match ran {
                Ok(()) => {}
                Err(e) if waits(&e) => {
                    // Not a failure: the job keeps what it has and asks
                    // again (the separator logged why, once).
                    std::thread::sleep(MEMORY_WAIT);
                    return Step::Paused;
                }
                Err(e) => return self.fail(shared, chosen.id, &e.to_string()),
            }
            let window = began.elapsed();
            run.working += window;
            self.ran += 1;
            if let Some(line) = pace_line(run.job.windows_done(), run.job.windows(), run.working) {
                log::info!("realtime stems: {line}");
            }
            if first {
                phase.end("stems: first window");
            }
            self.governor.ran(std::time::Instant::now());
            // The decks on the job now: one that joined while the window ran
            // gets the blocks it missed too.
            let sinks = current_sinks(shared, chosen.id).unwrap_or(chosen.sinks);
            publish(&mut run.job, &sinks);
            // The whole window, as the Performance test judges it.
            self.timed(window, separator.quality());
        }
        if self
            .running
            .get(&chosen.id)
            .is_some_and(|run| run.job.is_complete())
        {
            return self.finish(shared, chosen.id);
        }
        Step::Worked
    }

    /// The step a turn on Core ML (`overlap`) comes to.
    fn close(&mut self, shared: &Mutex<LiveShared>, turn: Turn) -> Step {
        match turn {
            Turn::Idle => Step::Idle,
            Turn::Worked => Step::Worked,
            Turn::Paused => Step::Paused,
            Turn::Complete(id) => self.finish(shared, id),
            Turn::Failed(id, error) => self.fail(shared, id, &error),
        }
    }

    /// The job to serve, starting the separation of new ones (on the
    /// windows of `quality`, the separator's) and forgetting stopped ones,
    /// and ones begun on the windows of another model.
    fn choose(&mut self, shared: &Mutex<LiveShared>, quality: Quality) -> Option<Chosen> {
        let new: Vec<(u64, Arc<Track>)> = {
            let shared = shared.lock().ok()?;
            self.running.retain(|id, run| {
                let wanted = shared.jobs.iter().any(|j| j.id == *id);
                let same = run.job.quality() == quality;
                if !(wanted && same) {
                    log::info!(
                        "realtime stems: job stopped at {}/{} windows: {}",
                        run.job.windows_done(),
                        run.job.windows(),
                        if wanted {
                            "the model changed"
                        } else {
                            "no deck plays the track any more"
                        }
                    );
                }
                wanted && same
            });
            shared
                .jobs
                .iter()
                .filter(|j| !self.running.contains_key(&j.id))
                .map(|j| (j.id, Arc::clone(&j.mix)))
                .collect()
        };
        for (id, mix) in new {
            let job = Progressive::new(Arc::clone(&mix), quality);
            self.running.insert(
                id,
                Running {
                    job,
                    started: std::time::Instant::now(),
                    working: Duration::ZERO,
                },
            );
        }
        let shared = shared.lock().ok()?;
        let mut needs = Vec::new();
        let mut options = Vec::new();
        for job in &shared.jobs {
            let Some(run) = self.running.get(&job.id) else {
                continue;
            };
            let left = run.job.windows() - run.job.windows_done();
            let soonest = job
                .sinks
                .iter()
                .map(|s| Need {
                    lead_s: run.job.lead_s(s.playhead_s),
                    speed: s.speed,
                    left: left.max(1),
                })
                .zip(&job.sinks)
                .min_by(|(a, _), (b, _)| a.deadline_s().total_cmp(&b.deadline_s()));
            if let Some((need, sink)) = soonest {
                needs.push(need);
                options.push(Chosen {
                    id: job.id,
                    playhead_s: sink.playhead_s,
                    deadline_s: need.deadline_s(),
                    sinks: job.sinks.iter().flat_map(Sink::stores).collect(),
                });
            }
        }
        let i = realtime_stems::pick(&needs)?;
        options.into_iter().nth(i)
    }

    fn fail(&mut self, shared: &Mutex<LiveShared>, id: u64, error: &str) -> Step {
        let done = self
            .running
            .remove(&id)
            .map(|r| (r.job.windows_done(), r.job.windows()));
        let track = remove(shared, id).map_or(-1, |j| j.track);
        log::warn!(
            "realtime stems: track {track} stopped at {}/{} windows: {error}",
            done.map_or(0, |d| d.0),
            done.map_or(0, |d| d.1)
        );
        Step::Done(Finished::Separated {
            track,
            result: Err(error.to_string()),
            refresh: false,
        })
    }

    fn finish(&mut self, shared: &Mutex<LiveShared>, id: u64) -> Step {
        let Some(run) = self.running.remove(&id) else {
            return Step::Idle;
        };
        let Some(job) = remove(shared, id) else {
            return Step::Worked;
        };
        log::info!(
            "realtime stems: track {} done, {}/{} windows in {:.0} s",
            job.track,
            run.job.windows_done(),
            run.job.windows(),
            run.started.elapsed().as_secs_f64()
        );
        let run_quality = run.job.quality();
        // The sum is gone (its blocks went to the decks): the stems are the
        // decks' blocks, put end to end.
        drop(run);
        // One stem at a time, put end to end from the decks' blocks: the four
        // whole together would be a second copy of what the deck holds.
        let growing = job.sinks.first().map(|s| Arc::clone(&s.growing));
        let phase = crate::memory::phase();
        let scratch = job.targets.first().filter(|_| job.track < 0);
        let work = scratch.map_or_else(
            || super::work_file(&job.file),
            |target| super::scratch_work_file(target),
        );
        let result = super::save_with(
            &work,
            job.mix.sample_rate(),
            &fades_separate::separation_for(run_quality),
            &job.targets,
            &mut |_| {},
            |t| {
                growing
                    .as_ref()
                    .and_then(|g| g.stem(t))
                    .map(std::borrow::Cow::Owned)
                    .ok_or_else(|| {
                        fades_encode::Error::Encode("the stems are not all there".into())
                    })
            },
        );
        phase.end("stems: encode the finished track");
        if let (Ok(_), Some((dir, limit))) = (&result, &job.trim) {
            realtime_stems::trim_cache(dir, *limit);
        }
        Step::Done(Finished::Separated {
            track: job.track,
            result,
            refresh: false,
        })
    }
}

/// How long a job waits before it asks again when the system allows too
/// little memory for its next window.
const MEMORY_WAIT: Duration = Duration::from_millis(500);

/// Whether the job waits and asks again after this error, instead of ending
/// with an error for the user.
fn waits(error: &fades_separate::Error) -> bool {
    matches!(error, fades_separate::Error::MemoryLow(_))
}

/// How often (in windows) the log tells the pace of a job: whether the
/// separation keeps up with the playing is read from it.
const PACE_EVERY: usize = 10;

/// The log line on the pace of a job after `done` of `windows` windows that
/// took `working` in the separator; `None` between the reports.
fn pace_line(done: usize, windows: usize, working: Duration) -> Option<String> {
    if done == 0 || (done != 1 && !done.is_multiple_of(PACE_EVERY)) {
        return None;
    }
    let each = working.as_secs_f64() / f64::from(u32::try_from(done).unwrap_or(u32::MAX));
    Some(format!(
        "{done}/{windows} windows, {each:.2} s a window in the separator"
    ))
}

fn remove(shared: &Mutex<LiveShared>, id: u64) -> Option<LiveJob> {
    let mut shared = shared.lock().ok()?;
    let at = shared.jobs.iter().position(|j| j.id == id)?;
    Some(shared.jobs.remove(at))
}

/// The decks on job `id` now.
fn current_sinks(shared: &Mutex<LiveShared>, id: u64) -> Option<Vec<Arc<GrowingStems>>> {
    let shared = shared.lock().ok()?;
    let job = shared.jobs.iter().find(|j| j.id == id)?;
    Some(job.sinks.iter().flat_map(Sink::stores).collect())
}

/// Hands every block that is final to the decks that lack it (a deck that
/// joined the job meanwhile, or after a restart of the job, has some of
/// them already), and gives the job's sum back for every block the decks
/// have: what a deck holds is the only copy that is kept. A block a deck
/// has goes to the others as it is; only a new one is read from the sum.
fn publish(job: &mut Progressive, sinks: &[Arc<GrowingStems>]) {
    let Some(first) = sinks.first() else {
        return;
    };
    for b in 0..first.blocks() {
        let frames = first.block_frames(b);
        if sinks.iter().all(|s| s.is_ready(b)) {
            job.release(frames);
            continue;
        }
        let block = match sinks.iter().find_map(|s| s.block(b)) {
            Some(block) => block,
            None if job.is_ready(frames.clone()) => Arc::new(StemBlock::new(
                job.stems(frames.clone()).map(Vec::into_boxed_slice),
            )),
            None => continue,
        };
        for sink in sinks {
            sink.publish(b, Arc::clone(&block));
        }
        job.release(frames);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pace_is_told_after_the_first_window_and_every_tenth() {
        use super::{Duration, pace_line};
        let spent = Duration::from_secs(50);
        assert_eq!(pace_line(0, 80, Duration::ZERO), None);
        assert_eq!(
            pace_line(1, 80, Duration::from_secs(5)).as_deref(),
            Some("1/80 windows, 5.00 s a window in the separator")
        );
        assert_eq!(pace_line(2, 80, spent), None);
        assert_eq!(
            pace_line(10, 80, spent).as_deref(),
            Some("10/80 windows, 5.00 s a window in the separator")
        );
        assert_eq!(pace_line(11, 80, spent), None);
    }

    use super::*;

    #[test]
    fn low_memory_makes_a_job_wait_and_other_errors_end_it() {
        use fades_separate::Error;
        assert!(waits(&Error::MemoryLow(300 << 20)));
        assert!(!waits(&Error::Runtime("Core ML failed".into())));
        assert!(!waits(&Error::Cancelled));
    }

    fn request(deck: usize, track: i64, mix: &Arc<Track>) -> LiveRequest {
        LiveRequest {
            deck,
            track,
            file: PathBuf::from("song.mp3"),
            mix: Arc::clone(mix),
            targets: Vec::new(),
            trim: None,
            stream: None,
        }
    }

    fn mix() -> Arc<Track> {
        Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 200_000]))
    }

    #[test]
    fn two_decks_on_one_track_share_its_job() {
        let mut shared = LiveShared::default();
        let (a, b) = (mix(), mix());
        let first = shared.start(request(0, 7, &a));
        let block = Arc::new(StemBlock::new(std::array::from_fn(|_| {
            vec![0.5; 2 * first.block_frames(0).len()].into_boxed_slice()
        })));
        first.publish(0, block);
        let second = shared.start(request(1, 7, &b));
        assert_eq!(shared.jobs.len(), 1);
        assert!(second.is_ready(0), "what is separated already is there");
        assert!(
            Arc::ptr_eq(second.mix_arc(), &b),
            "each deck keeps its own mix"
        );
        shared.stop(0);
        assert!(shared.has_track(7), "deck B still plays it");
        assert!(shared.growing(0).is_none() && shared.growing(1).is_some());
        shared.stop(1);
        assert!(!shared.has_work());
    }

    #[test]
    fn the_other_decks_separating_are_counted_once_each() {
        let mut shared = LiveShared::default();
        assert_eq!(shared.others_count(2), 0, "a lone deck C is free to start");
        shared.start(request(0, 7, &mix()));
        shared.start(request(1, 7, &mix()));
        shared.start(request(3, 9, &mix()));
        assert_eq!(shared.others_count(2), 3);
        assert_eq!(shared.others_count(3), 2, "its own deck is not counted");
        shared.stop(0);
        assert_eq!(shared.others_count(2), 2);
    }

    #[test]
    fn a_deck_holds_one_job_and_playheads_reach_it() {
        let mut shared = LiveShared::default();
        shared.start(request(2, 1, &mix()));
        shared.start(request(2, 3, &mix()));
        assert!(
            !shared.has_track(1),
            "loading another track stops the first"
        );
        shared.set_playhead(2, 12.5, 1.1);
        let sink = &shared.jobs[0].sinks[0];
        assert!((sink.playhead_s - 12.5).abs() < 1e-9 && (sink.speed - 1.1).abs() < 1e-9);
    }

    fn fake(job: &mut Progressive, k: usize) {
        let segment = Quality::Short.geometry().segment;
        job.add(k, &vec![0.1; 2 * 4 * segment]);
    }

    #[test]
    fn a_deck_joining_during_a_window_still_gets_every_block() {
        let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 44_100 * 30]));
        let mut shared = LiveShared::default();
        let a = shared.start(request(0, 7, &mix));
        let mut job = Progressive::new(Arc::clone(&mix), Quality::Short);
        for k in 0..3 {
            fake(&mut job, k);
            publish(&mut job, &[Arc::clone(&a)]);
        }
        // Window 3 is being separated with the sinks taken before B joined.
        let taken = vec![Arc::clone(&a)];
        let b = shared.start(request(1, 7, &mix));
        let windows = job.windows();
        for k in 3..windows {
            fake(&mut job, k);
            if k == 3 {
                publish(&mut job, &taken);
            } else {
                let sinks = vec![Arc::clone(&a), Arc::clone(&b)];
                publish(&mut job, &sinks);
            }
        }
        assert!(job.is_complete());
        assert!(a.is_complete(), "deck A has all of it");
        let missing: Vec<usize> = (0..b.blocks()).filter(|&i| !b.is_ready(i)).collect();
        assert!(missing.is_empty(), "deck B lacks blocks {missing:?}");
    }

    #[test]
    fn seeks_and_restarts_leave_no_block_unpublished() {
        let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 44_100 * 41]));
        let mut shared = LiveShared::default();
        let a = shared.start(request(0, 7, &mix));
        let fresh = || Progressive::new(Arc::clone(&mix), Quality::Short);
        let mut job = fresh();
        let playheads = [0.0, 30.0, 12.0, 5.0, 38.0, 20.0];
        let mut n = 0;
        while let Some(k) = job.next_window(Some(playheads[n % playheads.len()])) {
            fake(&mut job, k);
            publish(&mut job, &[Arc::clone(&a)]);
            n += 1;
            if n == 4 {
                job = fresh();
            }
        }
        assert!(job.is_complete());
        let missing: Vec<usize> = (0..a.blocks()).filter(|&i| !a.is_ready(i)).collect();
        assert!(missing.is_empty(), "blocks {missing:?}");
    }

    /// The old way of handing blocks on: every one read from the sum, which
    /// is kept whole.
    fn publish_keeping(job: &Progressive, sinks: &[Arc<GrowingStems>]) {
        let first = &sinks[0];
        for b in 0..first.blocks() {
            let frames = first.block_frames(b);
            if sinks.iter().all(|s| s.is_ready(b)) || !job.is_ready(frames.clone()) {
                continue;
            }
            let block = Arc::new(StemBlock::new(job.stems(frames).map(Vec::into_boxed_slice)));
            for sink in sinks {
                sink.publish(b, Arc::clone(&block));
            }
        }
    }

    /// What a deck with realtime stems on a 10 minute track holds, on the
    /// short windows, with the sum kept whole (as it was) and handed back:
    /// `cargo test -p fades-app --lib live_stems_footprint -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "a measurement"]
    fn live_stems_footprint() {
        use crate::alloc_count::{measure, mib};
        let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 44_100 * 600]));
        println!("decoded mix (f32): {:.0} MiB", mib(8 * mix.frames()));
        for release in [false, true] {
            let ((job, growing), c) = measure(|| {
                let mut shared = LiveShared::default();
                let growing = shared.start(request(0, 7, &mix));
                let mut job = Progressive::new(Arc::clone(&mix), Quality::Short);
                let after_new = job.sum_bytes();
                while let Some(k) = job.next_window(Some(0.0)) {
                    fake(&mut job, k);
                    if release {
                        publish(&mut job, &[Arc::clone(&growing)]);
                    } else {
                        publish_keeping(&job, &[Arc::clone(&growing)]);
                    }
                }
                println!("  sum after new: {after_new}");
                (job, growing)
            });
            println!(
                "release={release}: job peak {:.0} MiB, kept {:.0} MiB (sum still held {:.0} MiB), growing blocks {} of {}",
                mib(c.peak),
                mib(c.kept),
                mib(job.sum_bytes()),
                growing.ready_blocks(),
                growing.blocks()
            );
            let held: usize = (0..growing.blocks())
                .filter_map(|b| growing.block(b))
                .map(|b| b.bytes())
                .sum();
            println!(
                "  stems held (i16): {:.0} MiB, as f32 it was {:.0} MiB",
                mib(held),
                mib(2 * held)
            );
            let (stems, c) = measure(|| whole_stems_of(&growing));
            println!("  finish: whole stems {:.0} MiB extra peak", mib(c.peak));
            drop(stems);
            drop(job);
        }
        let (_, c) = measure(|| {
            let peaks: Vec<_> = (0..4)
                .map(|_| crate::waveform::Peaks::silent(mix.frames(), 44_100))
                .collect();
            peaks.len()
        });
        println!("4 x Peaks::silent: kept {:.2} MiB", mib(c.kept));
    }

    fn whole_stems_of(growing: &Arc<GrowingStems>) -> Vec<Vec<f32>> {
        (0..4).filter_map(|t| growing.stem(t)).collect()
    }
}
