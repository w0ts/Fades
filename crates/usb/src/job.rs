//! One export as the page runs it: decode only what needs it,
//! reuse the analysis kept from earlier exports, write the key, the `.m3u8` playlists, the
//! NML collection and playlists, sweep the sidecars again, then check (and on Replace remove) files the key no longer
//! lists. The progress bar counts the four steps that go track by track ([`Step`]) as one run.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::drive_file::{self, Analyses};
use crate::engine;
use crate::export::{DeviceReport, Options, Progress, analysis_plan, export, needs_analysis};
use crate::key_files::{FirstOf, KeyFiles};
use crate::key_read::Exported;
use crate::m3u::{Playlists, write_playlists};
use crate::manifest::read_manifest;
use crate::nml_out::{self, KeyVolume};
use crate::orphans::{find_orphans, remove_orphans};
use crate::plan::strip_macos_metadata;
use crate::pool::run_each;
use crate::track::DeviceTrack;
use crate::waveform::{Waveform, analyse_file};
use crate::waveform_cache::WaveformCache;

/// The steps of an export, in the order they run. Four go track by track and move the bar;
/// the others are short and say what they do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    /// Waveforms from the cache, or decoded.
    #[default]
    Analysing,
    Copying,
    /// Each track's analysis files.
    Writing,
    /// The databases.
    Database,
    /// Reading the content of the files our record has no hash for.
    Recording,
    /// Playlists, the NML files, the sweep: after the last counted step.
    Finishing,
}

impl Step {
    /// The word the page's header shows (translated there).
    pub fn word(self) -> &'static str {
        match self {
            Self::Analysing => "Preparing",
            Self::Copying => "Copying",
            Self::Writing => "Writing analysis",
            Self::Database => "Writing the database",
            Self::Recording => "Recording content",
            Self::Finishing => "Finishing",
        }
    }

    /// Where the step starts on the bar, in whole runs over the tracks: each counted step
    /// is worth one.
    fn start(self) -> usize {
        match self {
            Self::Analysing => 0,
            Self::Copying => 1,
            Self::Writing => 2,
            Self::Database | Self::Recording => 3,
            Self::Finishing => 4,
        }
    }
}

/// How many steps a track is worth on the bar.
const STEPS_ON_THE_BAR: usize = 4;

/// Where the run is: the step, `count` = item `done` of `of` in it (the counted steps), the
/// track it is on, what an uncounted step does (`what`, in English, translated by the page),
/// and the seconds the step has left when they can be told.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub step: Step,
    pub count: Option<(usize, usize)>,
    pub name: String,
    pub what: String,
    pub seconds_left: Option<f64>,
    /// The export's tracks.
    pub tracks: usize,
}

impl Status {
    /// The bar: `(done, total)`. Each counted step moves it by as much, however few items it
    /// has; an uncounted step holds it where the step before left it.
    pub fn bar(&self) -> (usize, usize) {
        let n = self.tracks.max(1);
        let within = self
            .count
            .filter(|&(_, of)| of > 0)
            .map_or(0, |(done, of)| n * done.min(of) / of);
        (self.step.start() * n + within, STEPS_ON_THE_BAR * n)
    }

    /// The line under the bar, through `tr`: "Copying 12 of 300 tracks — name · about 3 min
    /// left", or what an uncounted step does.
    pub fn line(&self, tr: &dyn Fn(&str) -> String) -> String {
        let Some((done, of)) = self.count else {
            return tr(if self.what.is_empty() {
                self.step.word()
            } else {
                &self.what
            });
        };
        let mut line = tr("{step} {done} of {of} tracks")
            .replace("{step}", &tr(self.step.word()))
            .replace("{done}", &done.to_string())
            .replace("{of}", &of.to_string());
        if !self.name.is_empty() {
            line = format!("{line} — {}", self.name);
        }
        let eta = format_eta(self.seconds_left, tr);
        if eta.is_empty() {
            line
        } else {
            format!("{line}   ·   {eta}")
        }
    }
}

/// Everything one export needs, resolved before it starts.
#[derive(Debug)]
pub struct Job {
    pub tracks: Vec<DeviceTrack>,
    pub dest: PathBuf,
    pub seed: Vec<u8>,
    pub playlists: Playlists,
    pub options: Options,
    /// Replace: files the key no longer lists are deleted.
    pub sweep_orphans: bool,
    pub cache: Option<WaveformCache>,
    /// The timing nudge the tracks' cues and grids were shifted by; the NML files take it
    /// back off.
    pub offset_ms: f64,
    /// The app's background pace: decoding takes a turn per track, so while a deck plays
    /// it goes one track at a time at the lowest priority. `None`: full speed.
    pub pace: Option<Pace>,
    /// What the app's Next ranks the tracks on, by their source file: written to the
    /// key's analysis file for the tracks it now holds (`drive_file`).
    pub drive_analysis: Analyses,
    /// Also write the library Engine DJ players read (`engine`).
    pub engine: bool,
}

/// Waits for the right to work on one track; the value it returns is held, on the same
/// thread, while that track is worked on.
#[derive(Clone)]
pub struct Pace(pub std::sync::Arc<dyn Fn() -> Box<dyn std::any::Any> + Send + Sync>);

impl Pace {
    /// A turn, held until the value is dropped.
    pub fn turn(&self) -> Box<dyn std::any::Any> {
        (self.0)()
    }
}

impl std::fmt::Debug for Pace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pace")
    }
}

/// What the page says once it is done.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub report: Option<DeviceReport>,
    pub from_cache: usize,
    pub cached_now: usize,
    pub m3u_written: usize,
    /// NML files written: the collection and the playlists.
    pub nml_written: usize,
    pub stopped: bool,
    /// Stopped before anything on the key was replaced: it keeps the library it had, with
    /// no file removed. The audio copied so far stays beside it.
    pub kept_library: bool,
    pub orphans_found: usize,
    pub orphans_bytes: u64,
    pub orphans_removed: usize,
    /// Tracks that went on the key without a waveform: their audio could not be read.
    pub no_waveform: Vec<String>,
    /// Tracks written to the key's analysis file for Fades.
    pub drive_analysis: usize,
    /// What the Engine library write did, when it was asked for and went through.
    pub engine: Option<engine::Counts>,
}

/// How many tracks are decoded at once: at most eight, so the machine stays usable.
pub fn worker_count(tracks: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    tracks.min(cores).clamp(1, 8)
}

/// "about 3 min left", through `tr`; rough on purpose.
pub fn format_eta(seconds: Option<f64>, tr: &dyn Fn(&str) -> String) -> String {
    let Some(seconds) = seconds else {
        return String::new();
    };
    if seconds <= 0.0 {
        return tr("almost done");
    }
    if seconds < 60.0 {
        return tr("under a minute left");
    }
    let minutes = (seconds / 60.0).round_ties_even() as i64;
    if minutes < 60 {
        return tr("about {n} min left").replace("{n}", &minutes.to_string());
    }
    let (hours, rest) = (minutes / 60, minutes % 60);
    if rest == 0 {
        tr("about {h} h left").replace("{h}", &hours.to_string())
    } else {
        tr("about {h} h {m} left")
            .replace("{h}", &hours.to_string())
            .replace("{m}", &format!("{rest:02}"))
    }
}

/// Time left in one phase, from the rate that phase has shown.
#[derive(Debug)]
struct Eta {
    t0: Instant,
    of: usize,
}

impl Eta {
    fn start(of: usize) -> Self {
        Self {
            t0: Instant::now(),
            of,
        }
    }

    /// Seconds left once `done` items took the time so far; none before two are done.
    fn left(&self, done: usize) -> Option<f64> {
        if done >= self.of {
            return Some(0.0);
        }
        let elapsed = self.t0.elapsed().as_secs_f64();
        if done < 2 || elapsed <= 0.0 {
            return None;
        }
        Some((self.of - done) as f64 * elapsed / done as f64)
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// The export's progress, written where the page reads it.
struct Reporter<'a> {
    status: &'a Mutex<Status>,
    stop: &'a AtomicBool,
    n: usize,
    eta: Eta,
    /// The step last shown: the bar never goes back.
    last: Step,
}

impl Reporter<'_> {
    fn set(&mut self, status: Status) {
        self.last = status.step;
        if let Ok(mut s) = self.status.lock() {
            *s = Status {
                tracks: self.n,
                ..status
            };
        }
    }

    /// Item `done` of `total` of a counted step, on `name`.
    fn counted(&mut self, step: Step, done: usize, total: usize, name: &str) {
        if done == 1 {
            self.eta = Eta::start(total);
        }
        let seconds_left = self.eta.left(done - 1);
        self.set(Status {
            step,
            count: Some((done, total)),
            name: name.to_owned(),
            seconds_left,
            ..Status::default()
        });
    }

    /// An uncounted step, saying what it does.
    fn doing(&mut self, step: Step, what: &str) {
        self.set(Status {
            step,
            what: what.to_owned(),
            ..Status::default()
        });
    }
}

impl Progress for Reporter<'_> {
    fn copying(&mut self, done: usize, total: usize, name: &str) {
        self.counted(Step::Copying, done, total, name);
    }

    fn analysing(&mut self, done: usize, total: usize, name: &str) {
        self.counted(Step::Writing, done, total, name);
    }

    fn recording(&mut self, done: usize, total: usize, name: &str) {
        self.counted(Step::Recording, done, total, name);
    }

    /// The export's own uncounted steps: the databases, then the sweep after the record.
    fn phase(&mut self, what: &str) {
        self.doing(self.last.max(Step::Database), what);
    }

    fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Decodes `paths` across up to [`worker_count`] threads; each result is handed to `each`
/// as it lands, in no particular order.
pub fn analyse_many(
    paths: &[PathBuf],
    stop: &AtomicBool,
    pace: Option<&Pace>,
    each: &mut dyn FnMut(usize, Option<Waveform>),
) {
    let work = |i: usize| {
        let _turn = pace.map(Pace::turn);
        analyse_file(&paths[i])
    };
    run_each(paths.len(), worker_count(paths.len()), stop, &work, each);
}

/// Fills in the analysis the export will need, from the cache or by decoding. False when
/// stopped.
fn analyse(job: &mut Job, out: &mut Outcome, rep: &mut Reporter) -> bool {
    let plan = analysis_plan(
        &job.dest,
        &job.tracks,
        job.options.merge,
        job.options.refresh_existing,
        job.options.reanalyse,
    );
    let mut needed = needs_analysis(&plan);
    if !job.options.reanalyse
        && !needed.is_empty()
        && let Some(cache) = &job.cache
    {
        rep.doing(Step::Analysing, "Looking for waveforms prepared before…");
        needed.retain(|&i| {
            let t = &mut job.tracks[i];
            let Some(hit) = cache.load(&t.source) else {
                return true;
            };
            t.waveform.clone_from(&hit.preview);
            t.analysis = Some(hit);
            out.from_cache += 1;
            false
        });
    }
    if rep.should_stop() {
        return false;
    }
    let n = job.tracks.len();
    let mut analysed = n - needed.len();
    rep.set(Status {
        step: Step::Analysing,
        count: Some((analysed, n)),
        ..Status::default()
    });
    let eta = Eta::start(needed.len());
    let paths: Vec<PathBuf> = needed
        .iter()
        .map(|&i| job.tracks[i].source.clone())
        .collect();
    let mut done = 0;
    analyse_many(&paths, rep.stop, job.pace.as_ref(), &mut |k, wave| {
        let t = &mut job.tracks[needed[k]];
        analysed += 1;
        done += 1;
        if let Some(w) = wave {
            if let Some(cache) = &job.cache {
                cache.store(&t.source, &w);
                out.cached_now += 1;
            }
            t.waveform.clone_from(&w.preview);
            t.analysis = Some(w);
        } else {
            log::warn!(
                "no waveform for {}: its audio could not be read",
                t.source.display()
            );
            out.no_waveform.push(file_name(&t.source));
        }
        rep.set(Status {
            step: Step::Analysing,
            count: Some((analysed, n)),
            name: file_name(&t.source),
            seconds_left: eta.left(done),
            ..Status::default()
        });
    });
    !rep.should_stop()
}

/// Runs the whole export, telling `status` where it is; `stop` ends it at the next track.
pub fn run(mut job: Job, status: &Mutex<Status>, stop: &AtomicBool) -> Outcome {
    let mut out = Outcome::default();
    let mut rep = Reporter {
        status,
        stop,
        n: job.tracks.len().max(1),
        eta: Eta::start(0),
        last: Step::Analysing,
    };
    if !analyse(&mut job, &mut out, &mut rep) {
        out.stopped = true;
        return out;
    }
    let (mut report, mut files) = export(
        &mut job.tracks,
        &job.dest,
        &job.seed,
        &job.playlists,
        &job.options,
        job.offset_ms,
        &mut rep,
    );
    out.stopped = stop.load(Ordering::Relaxed);
    if report.kept_library {
        out.kept_library = true;
        return out;
    }
    rep.doing(Step::Finishing, "Writing .m3u8 playlists…");
    match write_playlists(&job.dest, &job.tracks, &job.playlists) {
        Ok(written) => out.m3u_written = written.len(),
        Err(e) => report.errors.push(format!("m3u8: {e}")),
    }
    // From the database just written, so the collection holds what an earlier export left
    // too: their cues and grids are read back from their analysis files. Like the m3u8, a
    // failure here never costs the export.
    if let Some(pdb) = report.db_path.clone() {
        rep.doing(Step::Finishing, "Writing the NML collection and playlists…");
        let named: Vec<_> = job.playlists.iter().map(|(k, _)| k.clone()).collect();
        let exported = Exported::new(&job.tracks, job.offset_ms);
        let on_key = KeyFiles::new(&job.dest, &read_manifest(&job.dest));
        let written = nml_out::write_from_key(
            &job.dest,
            &pdb,
            &named,
            &KeyVolume::of(&job.dest),
            &FirstOf(&exported, &on_key),
        );
        match written {
            Ok(w) => out.nml_written = w.playlists.len() + 1,
            Err(e) => report.errors.push(format!("NML: {e}")),
        }
    }
    // Beside the players' database, never instead of it: a failure costs only this part.
    if job.engine && report.db_path.is_some() {
        rep.doing(Step::Finishing, "Writing the Engine library…");
        let replace = !job.options.merge;
        match engine::write_key(
            &job.dest,
            &job.tracks,
            &job.playlists,
            replace,
            job.offset_ms,
            &mut files,
        ) {
            Ok(written) => {
                out.engine = Some(written.counts);
                let errors = written.cover_errors.iter();
                report
                    .errors
                    .extend(errors.map(|e| format!("Engine library: {e}")));
            }
            Err(e) => report.errors.push(format!("Engine library: {e}")),
        }
    }
    rep.doing(Step::Finishing, "Writing the analysis for Fades…");
    match drive_file::write(&job.dest, &job.tracks, &job.drive_analysis) {
        Ok(written) => out.drive_analysis = written,
        Err(e) => report.errors.push(format!("Fades analysis: {e}")),
    }
    rep.doing(Step::Finishing, "Removing macOS sidecars…");
    report.sidecars_removed += strip_macos_metadata(&job.dest);
    if report.db_path.is_some() {
        rep.doing(Step::Finishing, "Checking for files no longer listed…");
        let orphans = find_orphans(&job.dest);
        out.orphans_found = orphans.count();
        out.orphans_bytes = orphans.bytes;
        if job.sweep_orphans && !orphans.is_empty() {
            let (removed, errors) = remove_orphans(&job.dest, &orphans);
            out.orphans_removed = removed;
            report.errors.extend(errors);
        }
    }
    rep.doing(Step::Finishing, "Finishing…");
    out.report = Some(report);
    out
}

#[cfg(test)]
#[path = "job_tests.rs"]
mod tests;
