//! Section cues: hotcues set where a track's sections start (intro, build,
//! drop, break…), one pad per start in time order, each named after its
//! section and coloured like it (`cue_look::colour`). The starts are the
//! deck's section map: the analysis's sections with the user's own section
//! edits (`crate::track_sections::starts`).
//!
//! The rules ([`plan`], [`fill`]) are pure: a track with hotcues of the
//! user's own is left alone by [`plan`], earlier section cues are
//! replaced, new ones fill the free slots in order, and one within a beat
//! of a cue that stays is dropped. With more starts than free slots,
//! [`pick`] keeps the ones that matter most. The automatic filling
//! ([`fill`], after an analysis, on load and when the map is found again)
//! puts them in the empty slots beside the user's hotcues, and never again
//! in a slot the user took back.
//!
//! A section cue the user renamed, moved or gave a colour stays theirs
//! ([`untouched`]). The pads of earlier versions ("auto: Drop", "auto:
//! Break", set at the drops and breaks) are still recognised, so the
//! filling swaps the untouched ones for the section starts.
//!
//! The track's drops and breaks are still looked for on a worker thread
//! ([`SectionJobs`]) and kept as its automatic cues (`crate::automatic_cues`,
//! which the automatic mixing reads), with the track's section map, from
//! its stems when it has them.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use fades_analysis::section_map::PartKind;
use fades_analysis::sections::{self, Candidate};
use fades_engine::HOTCUES;
use fades_formats::tempo::TempoMap;
use fades_library::CuePoint;
pub use fades_library::automatic_cues::FilledSlot;

use crate::background_jobs::{Job as BackgroundJob, JobKind};
use crate::track_sections::Section;

/// Every section cue's name starts with this, so a later run can tell them
/// from the user's own.
pub const PREFIX: &str = fades_library::automatic_cues::SECTION_PREFIX;

/// How far (seconds) a section cue may be from where the filling put it
/// and still count as not moved.
const SAME_PLACE_S: f64 = 1e-3;

/// The stored name of the section cue of a section named `section`:
/// "auto: Drop".
pub fn name(section: &str) -> String {
    format!("{PREFIX}{section}")
}

/// Whether `cue` is an auto hotcue: on a pad, with the name the filling
/// gave it ("auto: Drop"). Renamed by the user it is theirs, as is a cue
/// taken off its pad. How the pads and the cue list show it.
pub fn is_auto(cue: &CuePoint) -> bool {
    cue.hotcue.is_some() && cue.name.starts_with(PREFIX)
}

/// Whether `cue` is a section cue as the filling left it, which a later
/// filling may replace: an auto hotcue ([`is_auto`]) of a section's type
/// (a section start, or the drop or break of earlier versions), without a
/// colour, on the slot and at the place the filling remembers for it
/// (`memory`). Moved (in time or to another pad), retyped or coloured, it
/// is the user's. A track never filled has nothing to compare with: its
/// auto hotcues count as left as they were.
pub fn untouched(cue: &CuePoint, memory: &[FilledSlot]) -> bool {
    let Some(slot) = cue.hotcue else {
        return false;
    };
    let typed = matches!(
        cue.kind,
        CuePoint::SECTION | CuePoint::DROP | CuePoint::BREAK
    );
    let in_place = memory.is_empty()
        || memory.iter().any(|m| {
            m.slot == slot
                && !m.taken_back
                && m.start_s
                    .is_some_and(|s| (s - cue.start_s).abs() < SAME_PLACE_S)
        });
    is_auto(cue) && typed && cue.color.is_none() && in_place
}

fn is_users_hotcue(cue: &CuePoint, memory: &[FilledSlot]) -> bool {
    cue.hotcue.is_some() && !untouched(cue, memory)
}

/// Whether the track has hotcues the user set: section cues leave it alone.
pub fn has_own_hotcues(existing: &[CuePoint], memory: &[FilledSlot]) -> bool {
    existing.iter().any(|c| is_users_hotcue(c, memory))
}

/// The track's cues with `starts` set as section cues, or `None` when the
/// track has hotcues of the user's own (they are never touched), has no
/// section starts, or nothing would change.
pub fn plan(
    existing: &[CuePoint],
    starts: &[Section],
    bpm: f64,
    memory: &[FilledSlot],
) -> Option<Vec<CuePoint>> {
    if starts.is_empty() || has_own_hotcues(existing, memory) {
        return None;
    }
    place(existing, starts, (bpm, memory), &[])
}

/// The slots holding a cue `which` accepts.
fn slots(cues: &[CuePoint], which: impl Fn(&CuePoint) -> bool) -> Vec<u8> {
    cues.iter()
        .filter(|c| which(c))
        .filter_map(|c| c.hotcue)
        .collect()
}

/// The slots the user has taken back from the automatic filling, with the
/// section cue each held: the ones remembered, the ones filled last time
/// that hold no untouched section cue now (the user cleared them, moved
/// the cue or set a cue of their own), and the ones holding a cue of the
/// user's own.
pub fn taken_back(existing: &[CuePoint], memory: &[FilledSlot]) -> Vec<FilledSlot> {
    let ours = slots(existing, |c| untouched(c, memory));
    let mut taken: Vec<FilledSlot> = memory
        .iter()
        .filter(|m| !ours.contains(&m.slot))
        .map(|m| FilledSlot {
            taken_back: true,
            ..*m
        })
        .collect();
    for slot in slots(existing, |c| is_users_hotcue(c, memory)) {
        if !taken.iter().any(|t| t.slot == slot) {
            taken.push(FilledSlot {
                slot,
                start_s: None,
                taken_back: true,
            });
        }
    }
    taken.sort_by_key(|t| t.slot);
    taken
}

/// Whether filling the track could change anything: a section cue to move
/// or an empty slot the user has not taken back.
pub fn worth_filling(existing: &[CuePoint], memory: &[FilledSlot]) -> bool {
    let held = slots(existing, |_| true);
    let taken = taken_back(existing, memory);
    let open = (0..HOTCUES as u8).any(|s| !held.contains(&s) && !taken.iter().any(|t| t.slot == s));
    open || existing.iter().any(|c| untouched(c, memory))
}

/// The automatic filling: the track's empty hotcue slots get `starts` as
/// section cues and the untouched section cues (earlier versions' drops
/// and breaks too) give way to them. The user's hotcues stay as they are;
/// a slot they took back stays theirs and the section cue they removed
/// does not come back. A track without section starts keeps its cues.
/// Returns the new cues (`None` when nothing changes) and what to
/// remember.
pub fn fill(
    existing: &[CuePoint],
    starts: &[Section],
    bpm: f64,
    memory: &[FilledSlot],
) -> (Option<Vec<CuePoint>>, Vec<FilledSlot>) {
    let taken = taken_back(existing, memory);
    let beat_s = beat_s(bpm);
    let wanted: Vec<Section> = starts
        .iter()
        .filter(|s| {
            taken
                .iter()
                .filter_map(|t| t.start_s)
                .all(|gone| (gone - s.start_s).abs() > beat_s)
        })
        .cloned()
        .collect();
    let blocked: Vec<u8> = taken.iter().map(|t| t.slot).collect();
    let cues = if starts.is_empty() {
        None
    } else {
        place(existing, &wanted, (bpm, memory), &blocked)
    };
    // The section cues the filling holds now: the untouched ones it kept
    // and the ones it added.
    let after = cues.as_deref().unwrap_or(existing);
    let ours = |c: &CuePoint| untouched(c, memory) || !existing.contains(c);
    let remembered = taken.into_iter().chain(filled(after, ours)).collect();
    (cues, remembered)
}

/// The section cues of `cues` that `which` accepts, as filled slots.
fn filled<'a>(
    cues: &'a [CuePoint],
    which: impl Fn(&CuePoint) -> bool + 'a,
) -> impl Iterator<Item = FilledSlot> + 'a {
    cues.iter().filter(move |c| which(c)).filter_map(|c| {
        Some(FilledSlot {
            slot: c.hotcue?,
            start_s: Some(c.start_s),
            taken_back: false,
        })
    })
}

/// What to remember after the user asked for section cues themselves
/// (track menu, collection tool): what they took back is given back.
pub fn asked_for(cues: &[CuePoint]) -> Vec<FilledSlot> {
    filled(cues, is_auto).collect()
}

/// What to remember before the user moves a pad to another: a track
/// never filled (`memory` empty) remembers its auto hotcues where they are
/// now, so the one moved stops counting as [`untouched`] and the pad it
/// left as taken back. `None`: the memory stays as it is.
pub fn before_move(cues: &[CuePoint], memory: &[FilledSlot]) -> Option<Vec<FilledSlot>> {
    (memory.is_empty() && cues.iter().any(is_auto)).then(|| asked_for(cues))
}

fn beat_s(bpm: f64) -> f64 {
    if bpm > 0.0 { 60.0 / bpm } else { 0.0 }
}

/// How much a section's start matters on a pad, the most first: the drop,
/// the breakdown and the build, then a section the user named with a word
/// of their own, the intro and the outro, and the rest.
const RANK: [Option<PartKind>; 11] = [
    Some(PartKind::Drop),
    Some(PartKind::Down),
    Some(PartKind::Build),
    None,
    Some(PartKind::Intro),
    Some(PartKind::Outro),
    Some(PartKind::Break),
    Some(PartKind::Vocal),
    Some(PartKind::Chorus),
    Some(PartKind::Bridge),
    Some(PartKind::Groove),
];

/// How [`pick`] orders the starts, the first kept first: a repeat of the
/// kind before it, how many of its kind came before, its kind's [`RANK`],
/// its place in time.
type PickKey = (bool, usize, usize, usize);

/// At most `room` of `starts` (in time order), in time order. With more
/// starts than room, a start of the same kind as the one before it goes
/// first, then the later times a kind comes back (the third drop before
/// the second, any second before a first), and among equals the kind that
/// matters least ([`RANK`]), then the later one.
pub fn pick(starts: &[Section], room: usize) -> Vec<&Section> {
    if starts.len() <= room {
        return starts.iter().collect();
    }
    let rank = |kind: Option<PartKind>| RANK.iter().position(|&k| k == kind).unwrap_or(RANK.len());
    let mut keyed: Vec<(PickKey, &Section)> = starts
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let repeat = i > 0 && starts[i - 1].kind == s.kind;
            let before = starts[..i].iter().filter(|p| p.kind == s.kind).count();
            ((repeat, before, rank(s.kind), i), s)
        })
        .collect();
    keyed.sort_by_key(|&(key, _)| key);
    keyed.truncate(room);
    keyed.sort_by_key(|&((.., i), _)| i);
    keyed.into_iter().map(|(_, s)| s).collect()
}

/// Untouched section cues out, `starts` in the slots neither taken nor
/// `blocked`, in slot order; with more starts than slots, [`pick`]
/// chooses.
fn place(
    existing: &[CuePoint],
    starts: &[Section],
    (bpm, memory): (f64, &[FilledSlot]),
    blocked: &[u8],
) -> Option<Vec<CuePoint>> {
    let kept: Vec<CuePoint> = existing
        .iter()
        .filter(|c| !untouched(c, memory))
        .cloned()
        .collect();
    let taken: Vec<u8> = kept.iter().filter_map(|c| c.hotcue).collect();
    let free: Vec<u8> = (0..HOTCUES as u8)
        .filter(|s| !taken.contains(s) && !blocked.contains(s))
        .collect();
    let beat_s = beat_s(bpm);
    // The section starts the user keeps among the cues are what the pads
    // show, not cues in their way.
    let in_the_way = |c: &&CuePoint| {
        !c.is_beatgrid()
            && c.kind != CuePoint::NO_SECTION
            && !(c.kind == CuePoint::SECTION && c.hotcue.is_none())
    };
    let clear: Vec<Section> = starts
        .iter()
        .filter(|s| {
            kept.iter()
                .filter(in_the_way)
                .all(|c| (c.start_s - s.start_s).abs() > beat_s)
        })
        .cloned()
        .collect();
    let added: Vec<CuePoint> = free
        .iter()
        .zip(pick(&clear, free.len()))
        .map(|(&slot, s)| CuePoint {
            kind: CuePoint::SECTION,
            name: name(&s.name),
            start_s: s.start_s,
            len_s: 0.0,
            hotcue: Some(slot),
            display_order: i32::from(slot),
            repeats: -1,
            color: None,
        })
        .collect();
    let cues: Vec<CuePoint> = kept.into_iter().chain(added).collect();
    (!same_cues(&cues, existing)).then_some(cues)
}

/// Whether two lists hold the same cues, in whatever order.
fn same_cues(a: &[CuePoint], b: &[CuePoint]) -> bool {
    a.len() == b.len() && a.iter().all(|c| b.contains(c))
}

/// One track to look at: its id, file and stored grid.
pub type Job = (i64, PathBuf, TempoMap);

/// What a detection is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Set section cues on the tracks without hotcues of their own.
    Hotcues,
    /// Only keep the track's automatic cues.
    Store,
    /// Keep them and fill the track's empty hotcue slots ([`fill`]).
    Fill,
    /// Add the section map to the track's stored cues (the drops and breaks
    /// already kept for its grid stay), then fill the track's empty hotcue
    /// slots from it when the filling is on.
    Map,
}

/// What the detection found in one track.
pub struct Found {
    pub track: i64,
    /// The grid the changes were found on.
    pub grid: TempoMap,
    /// Every change found, scored: more than the hotcue slots hold.
    pub sections: Result<Vec<Candidate>, String>,
    /// The track's section map; empty when read from the library (it is
    /// there already) or when the track is too short for one.
    pub map: crate::track_sections::FoundMap,
    pub purpose: Purpose,
    /// Read from the library's automatic cues instead of the audio.
    pub from_store: bool,
}

/// What the detection threads share with the queue: the tracks waiting and
/// being looked at, the one taken last, and the run's generation (a
/// [`SectionJobs::cancel`] starts a new one: the batches of the older one
/// stop before their next track).
#[derive(Debug, Default)]
struct Counts {
    waiting: usize,
    working: usize,
    current: Option<i64>,
    generation: usize,
}

/// Runs the detection for a batch of tracks, one after the other, on a
/// thread of its own at the lowest priority, paced with the other
/// background work: while a deck plays each track waits for its turn
/// ([`crate::background_pace`]), and nothing starts while the app sleeps.
pub struct SectionJobs {
    done: Vec<Receiver<Found>>,
    /// Results already known (the library's automatic cues), for the next
    /// [`Self::poll`].
    ready: Vec<Found>,
    counts: Arc<Mutex<Counts>>,
    /// The tracks looked at in this run (since the queue was idle).
    finished: usize,
    started: Instant,
    /// The threads wait here, before their next track, while the app sleeps.
    pub(crate) hold: crate::idle_sleep::Hold,
    /// One track at a time while sound plays (shared with the other queues).
    pub(crate) pace: crate::background_pace::Pace,
}

impl Default for SectionJobs {
    fn default() -> Self {
        Self {
            done: Vec::new(),
            ready: Vec::new(),
            counts: Arc::default(),
            finished: 0,
            started: Instant::now(),
            hold: crate::idle_sleep::Hold::default(),
            pace: crate::background_pace::Pace::default(),
        }
    }
}

impl std::fmt::Debug for SectionJobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SectionJobs")
            .field("batches", &self.done.len())
            .finish_non_exhaustive()
    }
}

impl SectionJobs {
    /// A result known without looking at the audio, given back by the next
    /// [`Self::poll`].
    pub fn ready(&mut self, found: Found) {
        self.ready.push(found);
    }

    /// The tracks waiting or being looked at.
    fn left(&self) -> usize {
        self.counts.lock().map_or(0, |c| c.waiting + c.working)
    }

    /// Looks at `jobs`, each with the file of its stems when it has some
    /// (`stems`, in the same order).
    pub fn add(
        &mut self,
        jobs: Vec<Job>,
        stems: Vec<Option<PathBuf>>,
        purpose: Purpose,
        wake: &eframe::egui::Context,
    ) {
        if jobs.is_empty() {
            return;
        }
        if self.left() == 0 {
            self.finished = 0;
            self.started = Instant::now();
        }
        let generation = match self.counts.lock() {
            Ok(mut c) => {
                if c.waiting + c.working == 0 {
                    c.current = None;
                }
                c.waiting += jobs.len();
                c.generation
            }
            Err(_) => return,
        };
        let (tx, rx) = mpsc::channel();
        let batch = Batch {
            counts: Arc::clone(&self.counts),
            generation,
            hold: self.hold.clone(),
            pace: self.pace.clone(),
            purpose,
            wake: wake.clone(),
        };
        let count = jobs.len();
        let spawned = std::thread::Builder::new()
            .name("section cues".into())
            .spawn(move || batch.run(jobs, stems, &tx));
        match spawned {
            Ok(_) => self.done.push(rx),
            Err(e) => {
                log::warn!("section cues: cannot start a worker: {e}");
                if let Ok(mut c) = self.counts.lock() {
                    c.waiting = c.waiting.saturating_sub(count);
                }
            }
        }
    }

    /// Drops the tracks not started yet; those being looked at finish.
    pub fn cancel(&mut self) {
        if let Ok(mut c) = self.counts.lock() {
            c.generation += 1;
            c.waiting = 0;
        }
    }

    /// The run as the status row shows it, `name` naming its tracks;
    /// `None` while nothing waits.
    pub fn job(&self, name: &dyn Fn(i64) -> String) -> Option<BackgroundJob> {
        let (left, current) = self
            .counts
            .lock()
            .ok()
            .map(|c| (c.waiting + c.working, c.current))?;
        (left > 0).then(|| {
            BackgroundJob::new(JobKind::Sections, "Detecting sections")
                .counted(self.finished, self.finished + left)
                .since(self.started)
                .on(current.map(name))
                .paced(self.pace.is_paced())
                .stoppable()
        })
    }

    /// The tracks finished since the last call.
    pub fn poll(&mut self) -> Vec<Found> {
        let mut found = std::mem::take(&mut self.ready);
        let known = found.len();
        self.done.retain(|rx| {
            loop {
                match rx.try_recv() {
                    Ok(f) => found.push(f),
                    Err(mpsc::TryRecvError::Empty) => break true,
                    Err(mpsc::TryRecvError::Disconnected) => break false,
                }
            }
        });
        self.finished += found.len() - known;
        found
    }
}

/// One batch's thread: what it shares with the queue and how it goes.
struct Batch {
    counts: Arc<Mutex<Counts>>,
    generation: usize,
    hold: crate::idle_sleep::Hold,
    pace: crate::background_pace::Pace,
    purpose: Purpose,
    wake: eframe::egui::Context,
}

impl Batch {
    fn run(self, jobs: Vec<Job>, stems: Vec<Option<PathBuf>>, tx: &mpsc::Sender<Found>) {
        crate::background_pace::lowest_priority();
        let mut left = jobs.len();
        let stems = stems.into_iter().chain(std::iter::repeat(None));
        for ((track, path, grid), stems) in jobs.into_iter().zip(stems) {
            self.hold.wait();
            if self.cancelled() {
                break;
            }
            let turn = self.pace.turn();
            if !self.take(track) {
                break;
            }
            left -= 1;
            let (sections, map) =
                crate::support::crash::job(|| Ok(look(&path, stems.as_deref(), &grid)))
                    .unwrap_or_else(|e| (Err(e), crate::track_sections::FoundMap::default()));
            drop(turn);
            if let Ok(mut c) = self.counts.lock() {
                c.working = c.working.saturating_sub(1);
            }
            let found = Found {
                track,
                grid,
                sections,
                map,
                purpose: self.purpose,
                from_store: false,
            };
            if tx.send(found).is_err() {
                break;
            }
            self.wake.request_repaint();
        }
        // The tracks not taken leave the count, unless a cancel took them.
        if let Ok(mut c) = self.counts.lock()
            && c.generation == self.generation
        {
            c.waiting = c.waiting.saturating_sub(left);
        }
        self.wake.request_repaint();
    }

    fn cancelled(&self) -> bool {
        self.counts
            .lock()
            .map_or(true, |c| c.generation != self.generation)
    }

    /// Takes `track` from the waiting ones: `false` once cancelled.
    fn take(&self, track: i64) -> bool {
        let Ok(mut c) = self.counts.lock() else {
            return false;
        };
        if c.generation != self.generation {
            return false;
        }
        c.waiting = c.waiting.saturating_sub(1);
        c.working += 1;
        c.current = Some(track);
        true
    }
}

/// The drops and breaks of the track at `path` and its section map, from
/// the stems at `stems` when they read (else from the mix).
fn look(
    path: &std::path::Path,
    stems: Option<&std::path::Path>,
    grid: &TempoMap,
) -> (
    Result<Vec<Candidate>, String>,
    crate::track_sections::FoundMap,
) {
    let mix = match fades_decode::decode_file(path) {
        Ok(t) => t,
        Err(e) => {
            return (
                Err(e.to_string()),
                crate::track_sections::FoundMap::default(),
            );
        }
    };
    let changes = sections::find_all(&mix, grid);
    let stems = stems.and_then(|file| match fades_decode::decode_stems(file) {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!("section map: cannot read the stems {}: {e}", file.display());
            None
        }
    });
    let map = crate::track_sections::find(&mix, stems.as_deref(), grid);
    (Ok(changes), map)
}

#[cfg(test)]
mod tests;
