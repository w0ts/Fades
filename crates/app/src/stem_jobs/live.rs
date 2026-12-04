//! Realtime separation in the stems worker: one job per track loaded
//! without stems, fed to its decks block by block, the job whose playhead
//! runs out of stems first served first, one window at a time.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fades_engine::{GrowingStems, StemBlock, Track};
use fades_separate::{Progressive, Separator};

use super::Finished;
use crate::realtime_stems::{self, Need};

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
}

#[derive(Debug)]
struct Sink {
    deck: usize,
    growing: Arc<GrowingStems>,
    playhead_s: f64,
    speed: f64,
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
}

impl LiveShared {
    /// Starts realtime stems for a deck; a track already separating for
    /// another deck shares that job.
    pub fn start(&mut self, request: LiveRequest) -> Arc<GrowingStems> {
        self.stop(request.deck);
        let growing = Arc::new(GrowingStems::new(Arc::clone(&request.mix)));
        let sink = Sink {
            deck: request.deck,
            growing: Arc::clone(&growing),
            playhead_s: 0.0,
            speed: 0.0,
        };
        if let Some(job) = self.jobs.iter_mut().find(|j| j.track == request.track) {
            if let Some(other) = job.sinks.first() {
                for b in 0..other.growing.blocks() {
                    if let Some(block) = other.growing.block(b) {
                        growing.publish(b, Arc::clone(block));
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
        for sink in self.jobs.iter_mut().flat_map(|j| &mut j.sinks) {
            if sink.deck == deck {
                sink.playhead_s = playhead_s;
                sink.speed = speed;
            }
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
    Done(Finished),
}

#[derive(Debug)]
struct Running {
    job: Progressive,
    published: Vec<bool>,
}

/// The worker's side: the separation state of each job.
#[derive(Debug, Default)]
pub struct LiveWorker {
    running: HashMap<u64, Running>,
}

/// What the worker takes from the shared state for one step.
struct Chosen {
    id: u64,
    playhead_s: f64,
    sinks: Vec<Arc<GrowingStems>>,
}

impl LiveWorker {
    /// Runs one window of the job that needs it most.
    pub fn step(&mut self, shared: &Mutex<LiveShared>, separator: &mut Separator) -> Step {
        let Some(chosen) = self.choose(shared) else {
            return Step::Idle;
        };
        let Some(run) = self.running.get_mut(&chosen.id) else {
            return Step::Idle;
        };
        if let Some(k) = run.job.next_window(Some(chosen.playhead_s)) {
            if run.job.windows_done() == 0 {
                log::info!("realtime stems: separating on the {}", separator.device());
            }
            if let Err(e) = separator.run(&mut run.job, k) {
                return self.fail(shared, chosen.id, &e.to_string());
            }
            publish(run, &chosen.sinks);
        }
        if run.job.is_complete() {
            return self.finish(shared, chosen.id);
        }
        Step::Worked
    }

    /// The job to serve, starting the separation of new ones and forgetting
    /// stopped ones.
    fn choose(&mut self, shared: &Mutex<LiveShared>) -> Option<Chosen> {
        let new: Vec<(u64, Arc<Track>)> = {
            let shared = shared.lock().ok()?;
            self.running
                .retain(|id, _| shared.jobs.iter().any(|j| j.id == *id));
            shared
                .jobs
                .iter()
                .filter(|j| !self.running.contains_key(&j.id))
                .map(|j| (j.id, Arc::clone(&j.mix)))
                .collect()
        };
        for (id, mix) in new {
            let job = Progressive::new(Arc::clone(&mix));
            let blocks = GrowingStems::new(mix).blocks();
            self.running.insert(
                id,
                Running {
                    job,
                    published: vec![false; blocks],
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
                    sinks: job.sinks.iter().map(|s| Arc::clone(&s.growing)).collect(),
                });
            }
        }
        let i = realtime_stems::pick(&needs)?;
        options.into_iter().nth(i)
    }

    fn fail(&mut self, shared: &Mutex<LiveShared>, id: u64, error: &str) -> Step {
        log::warn!("realtime stems: {error}");
        self.running.remove(&id);
        let track = remove(shared, id).map_or(-1, |j| j.track);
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
        let frames = run.job.track().frames();
        let stems = run.job.stems(0..frames);
        drop(run);
        let result = super::save(
            &job.file,
            job.mix.sample_rate(),
            &stems,
            &job.targets,
            &mut |_| {},
        );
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

fn remove(shared: &Mutex<LiveShared>, id: u64) -> Option<LiveJob> {
    let mut shared = shared.lock().ok()?;
    let at = shared.jobs.iter().position(|j| j.id == id)?;
    Some(shared.jobs.remove(at))
}

/// Hands every block that became final to the decks.
fn publish(run: &mut Running, sinks: &[Arc<GrowingStems>]) {
    let Some(first) = sinks.first() else {
        return;
    };
    for (b, done) in run.published.iter_mut().enumerate() {
        let frames = first.block_frames(b);
        if *done || !run.job.is_ready(frames.clone()) {
            continue;
        }
        *done = true;
        let block = Arc::new(StemBlock(run.job.stems(frames).map(Vec::into_boxed_slice)));
        for sink in sinks {
            sink.publish(b, Arc::clone(&block));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(deck: usize, track: i64, mix: &Arc<Track>) -> LiveRequest {
        LiveRequest {
            deck,
            track,
            file: PathBuf::from("song.mp3"),
            mix: Arc::clone(mix),
            targets: Vec::new(),
            trim: None,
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
        let block = Arc::new(StemBlock(std::array::from_fn(|_| {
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
}
