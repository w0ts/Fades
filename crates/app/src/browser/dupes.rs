//! The Duplicates page's work: finding the tracks that are one recording
//! (`fades_library::duplicates`) off the interface thread, and merging each
//! group into the copy the user keeps. The page itself is in `dupes_page`.
//!
//! The search reads the library on a connection of its own. Tracks without
//! an audio identity yet are read for one only when another track looks like
//! an exact copy (`duplicates::worth_identifying`); the rest are compared by
//! their sound vectors, which the analysis stores.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use fades_library::Library;
use fades_library::duplicates::{self, Facts};

use super::Browser;
use super::dialogs::BrowserAsk;
use crate::i18n::tr;
use crate::modal::Ask;

/// What happens to a group: the others merge into the kept track (their
/// files stay, or go to the Trash), or the group is set aside for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Then {
    #[default]
    Merge,
    Trash,
    Apart,
}

/// One group of duplicates on the page, with the user's choices.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Group {
    pub tracks: Vec<i64>,
    pub keep: i64,
    pub then: Then,
    /// How many playlists each track is in.
    pub lists: HashMap<i64, usize>,
}

impl Group {
    pub fn plan(&self) -> Plan {
        Plan {
            keep: self.keep,
            others: self
                .tracks
                .iter()
                .copied()
                .filter(|&t| t != self.keep)
                .collect(),
            then: self.then,
        }
    }
}

/// What applying a group does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub keep: i64,
    pub others: Vec<i64>,
    pub then: Then,
}

/// What the last search found.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Found {
    pub groups: Vec<Group>,
    /// Tracks with no sound vector yet: found only as exact copies.
    pub unmeasured: usize,
}

/// What the search tells the page.
#[derive(Debug)]
enum Event {
    /// Files read for an identity, of those to read.
    Reading(usize, usize),
    Done(Result<Scan, String>),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Scan {
    pub groups: Vec<Vec<i64>>,
    pub unmeasured: usize,
}

/// Where the search reads the library.
enum Source {
    /// A connection of its own to the library's file.
    File(PathBuf),
    /// What was read already (a library in memory, in the tests).
    Read {
        facts: Vec<Facts>,
        aside: HashSet<(i64, i64)>,
    },
}

#[derive(Debug)]
struct Job {
    events: Receiver<Event>,
    stop: Arc<AtomicBool>,
    reading: Option<(usize, usize)>,
    started: std::time::Instant,
}

/// Moves a file to the system's Trash.
pub(crate) type Trasher = fn(&Path) -> Result<(), String>;

/// The page's state.
#[derive(Debug)]
pub(crate) struct Dupes {
    pub page: bool,
    job: Option<Job>,
    pub found: Option<Found>,
    /// What the last merge or search said.
    pub status: String,
    trasher: Trasher,
}

impl Default for Dupes {
    fn default() -> Self {
        Self {
            page: false,
            job: None,
            found: None,
            status: String::new(),
            trasher: system_trash,
        }
    }
}

#[cfg(not(target_os = "ios"))]
fn system_trash(file: &Path) -> Result<(), String> {
    #[cfg_attr(
        not(target_os = "macos"),
        expect(unused_mut, reason = "set on macOS only")
    )]
    let mut context = trash::TrashContext::default();
    // The system's own call: no request to control the Finder, no sound.
    #[cfg(target_os = "macos")]
    trash::macos::TrashContextExtMacos::set_delete_method(
        &mut context,
        trash::macos::DeleteMethod::NsFileManager,
    );
    context.delete(file).map_err(|e| e.to_string())
}

#[cfg(target_os = "ios")]
fn system_trash(_: &Path) -> Result<(), String> {
    Err("There is no Trash on this device.".into())
}

/// Whether files can go to the Trash here.
#[cfg(not(target_os = "ios"))]
pub(crate) const HAS_TRASH: bool = true;
#[cfg(target_os = "ios")]
pub(crate) const HAS_TRASH: bool = false;

/// The groups and how many tracks have no sound vector, from what was read.
pub(crate) fn scan_of(
    facts: &[Facts],
    sounds: &HashMap<i64, Vec<f32>>,
    aside: &HashSet<(i64, i64)>,
) -> Scan {
    Scan {
        groups: duplicates::groups(facts, sounds, aside),
        unmeasured: facts.iter().filter(|f| !sounds.contains_key(&f.id)).count(),
    }
}

/// The search, on its own thread.
/// The tracks the search looks at: the active collections' (`scope`), or
/// all of them without collections (`None`).
type Scope = Option<HashSet<i64>>;

/// Whether track `id` is in `scope`.
fn in_scope(scope: &Scope, id: i64) -> bool {
    scope.as_ref().is_none_or(|s| s.contains(&id))
}

fn search(
    source: Source,
    scope: &Scope,
    sounds: &HashMap<i64, Vec<f32>>,
    stop: &AtomicBool,
    tx: &Sender<Event>,
) {
    let result = match source {
        Source::Read { mut facts, aside } => {
            facts.retain(|f| in_scope(scope, f.id));
            Ok(scan_of(&facts, sounds, &aside))
        }
        Source::File(path) => Library::open(&path)
            .map_err(|e| e.to_string())
            .and_then(|mut lib| read_and_group(&mut lib, scope, sounds, stop, tx)),
    };
    let _ = tx.send(Event::Done(result));
}

/// Reads an identity for the tracks that look like exact copies, then
/// groups the tracks of `scope`.
fn read_and_group(
    lib: &mut Library,
    scope: &Scope,
    sounds: &HashMap<i64, Vec<f32>>,
    stop: &AtomicBool,
    tx: &Sender<Event>,
) -> Result<Scan, String> {
    let text = |e: fades_library::Error| e.to_string();
    let mut copies = lib.copy_facts().map_err(text)?;
    copies.retain(|c| in_scope(scope, c.id));
    let wanted = duplicates::worth_identifying(&copies);
    for (done, &id) in wanted.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err(tr("The search was stopped.").to_owned());
        }
        let _ = tx.send(Event::Reading(done, wanted.len()));
        if let Err(e) = lib.track_uid(id) {
            log::warn!("duplicates: no identity for track {id}: {e}");
        }
    }
    let mut facts = lib.duplicate_facts().map_err(text)?;
    facts.retain(|f| in_scope(scope, f.id));
    let aside = lib.not_duplicates().map_err(text)?;
    Ok(scan_of(&facts, sounds, &aside))
}

/// The page's footer: what was found, and what the search cannot see.
pub(crate) fn summary(found: &Found) -> String {
    let groups = match found.groups.len() {
        0 => tr("No duplicates found.").to_owned(),
        1 => tr("1 group of duplicates.").to_owned(),
        n => format!("{n} {}", tr("groups of duplicates.")),
    };
    match found.unmeasured {
        0 => groups,
        1 => format!(
            "{groups}   ·   {}",
            tr("1 track is not measured yet: it is found only as an exact copy.")
        ),
        n => format!(
            "{groups}   ·   {n} {}",
            tr("tracks are not measured yet: they are found only as exact copies.")
        ),
    }
}

/// The question before plans that remove tracks: what each choice does.
pub(crate) fn confirmation(plans: &[Plan]) -> String {
    let merged = plans.iter().filter(|p| p.then != Then::Apart);
    let leaving: usize = merged.clone().map(|p| p.others.len()).sum();
    let trashed: usize = plans
        .iter()
        .filter(|p| p.then == Then::Trash)
        .map(|p| p.others.len())
        .sum();
    let apart = plans.iter().filter(|p| p.then == Then::Apart).count();
    let mut parts = vec![format!(
        "{} {} {leaving} {}",
        merged.count(),
        tr("group(s) are merged:"),
        tr(
            "track(s) leave the collection; their playlist places, plays and cues go to the copy kept."
        )
    )];
    if trashed > 0 {
        parts.push(format!("{trashed} {}", tr("file(s) go to the Trash.")));
    }
    if apart > 0 {
        parts.push(format!(
            "{apart} {}",
            tr("group(s) are set aside as not duplicates.")
        ));
    }
    parts.join(" ")
}

impl Browser {
    /// Shows the Duplicates page in place of the track list.
    pub(crate) fn open_dupes_page(&mut self) {
        self.addon_page = None;
        self.close_editor_page();
        self.retag.page = false;
        self.sets_page = false;
        self.suggestions.open = false;
        self.dupes.page = true;
    }

    pub(crate) fn dupes_running(&self) -> bool {
        self.dupes.job.is_some()
    }

    /// Files read and to read, while the search reads files.
    pub(crate) fn dupes_reading(&self) -> Option<(usize, usize)> {
        self.dupes.job.as_ref().and_then(|j| j.reading)
    }

    /// The search running, as the status row shows it: the files read
    /// while it reads them.
    pub(super) fn dupes_job(&self) -> Option<crate::background_jobs::Job> {
        use crate::background_jobs::{Job as BackgroundJob, JobKind};
        let job = self.dupes.job.as_ref()?;
        let bar = BackgroundJob::new(JobKind::Duplicates, "Finding duplicates")
            .since(job.started)
            .stoppable();
        Some(match job.reading {
            Some((done, total)) => bar.counted(done, total),
            None => bar,
        })
    }

    /// Stops the search running.
    pub(super) fn stop_dupes(&self) {
        if let Some(job) = &self.dupes.job {
            job.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Starts a search, or stops the one running.
    pub(crate) fn find_dupes(&mut self) {
        if let Some(job) = &self.dupes.job {
            job.stop.store(true, Ordering::Relaxed);
            return;
        }
        let Ok(lib) = &self.lib else { return };
        let source = match lib.file_path() {
            Some(path) => Source::File(path),
            None => match (lib.duplicate_facts(), lib.not_duplicates()) {
                (Ok(facts), Ok(aside)) => Source::Read { facts, aside },
                (Err(e), _) | (_, Err(e)) => {
                    crate::toast::error(e.to_string());
                    return;
                }
            },
        };
        let sounds = self.sounds.clone();
        // Only the tracks of the collections ticked in the library.
        let scope: Scope = self.collections.members.clone();
        let (tx, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let ctx = self.ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("duplicates".into())
            .spawn(move || {
                crate::background_pace::lowest_priority();
                search(source, &scope, &sounds, &flag, &tx);
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            });
        if let Err(e) = spawned {
            crate::toast::error(format!("Cannot search for duplicates: {e}"));
            return;
        }
        self.dupes.status.clear();
        self.dupes.job = Some(Job {
            events,
            stop,
            reading: None,
            started: std::time::Instant::now(),
        });
    }

    /// Takes in what the search said since the last frame.
    pub(super) fn poll_dupes(&mut self) {
        let Some(job) = &mut self.dupes.job else {
            return;
        };
        let mut done = None;
        loop {
            match job.events.try_recv() {
                Ok(Event::Reading(n, total)) => job.reading = Some((n, total)),
                Ok(Event::Done(result)) => done = Some(result),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    done.get_or_insert_with(|| Err(tr("The search stopped.").to_owned()));
                    break;
                }
            }
        }
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
        let Some(result) = done else { return };
        self.dupes.job = None;
        match result {
            Ok(scan) => {
                // Identities read by the search are in the rows from now on.
                self.refresh();
                self.dupes.found = Some(self.found_of(&scan));
            }
            Err(e) => self.dupes.status = e,
        }
    }

    /// The page's groups: the tracks still in the collection, the best copy
    /// chosen to keep.
    fn found_of(&mut self, scan: &Scan) -> Found {
        let groups = scan
            .groups
            .iter()
            .filter_map(|tracks| {
                let tracks: Vec<i64> = tracks
                    .iter()
                    .copied()
                    .filter(|&t| self.row(t).is_some())
                    .collect();
                let keep = duplicates::best(tracks.iter().filter_map(|&t| self.row(t)))?;
                (tracks.len() > 1).then_some((tracks, keep))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(tracks, keep)| {
                let lists = tracks
                    .iter()
                    .map(|&t| {
                        let n = self
                            .with_lib_value(|lib| lib.playlists_with(t))
                            .map_or(0, |l| l.len());
                        (t, n)
                    })
                    .collect();
                Group {
                    tracks,
                    keep,
                    then: Then::default(),
                    lists,
                }
            })
            .collect();
        Found {
            groups,
            unmeasured: scan.unmeasured,
        }
    }

    /// Applies the group's choice; merging files into the Trash is asked first.
    pub(crate) fn apply_dupes_group(&mut self, index: usize) {
        let Some(group) = self.dupes.found.as_ref().and_then(|f| f.groups.get(index)) else {
            return;
        };
        let plan = group.plan();
        if plan.then == Then::Trash {
            self.ask_merge(vec![plan], "Merge and Move to the Trash");
        } else {
            self.merge_now(&[plan]);
        }
    }

    /// Applies every group's choice, once confirmed.
    pub(crate) fn merge_all_dupes(&mut self) {
        let plans: Vec<Plan> = self
            .dupes
            .found
            .as_ref()
            .map_or_else(Vec::new, |f| f.groups.iter().map(Group::plan).collect());
        if !plans.is_empty() {
            self.ask_merge(plans, "Merge All");
        }
    }

    fn ask_merge(&mut self, plans: Vec<Plan>, title: &str) {
        self.ask = Some(
            Ask::new(title, confirmation(&plans))
                .cancel("Cancel")
                .danger("Merge", BrowserAsk::MergeDuplicates(plans)),
        );
    }

    /// Carries the plans out: each group set aside, or merged into its kept
    /// track (the others' files then go to the Trash when asked). A group
    /// with a track on a deck is left for later.
    pub(super) fn merge_now(&mut self, plans: &[Plan]) {
        let (mut merged, mut problems) = (0, Vec::new());
        let mut done: Vec<&Plan> = Vec::new();
        for plan in plans {
            if plan.then != Then::Apart && plan.others.iter().any(|t| self.loaded.contains(t)) {
                problems.push(
                    tr("A group was not merged: one of its tracks is loaded on a deck.").to_owned(),
                );
                continue;
            }
            let files: Vec<PathBuf> = plan
                .others
                .iter()
                .filter_map(|&t| self.row(t))
                .map(|r| PathBuf::from(fades_library::drives::file_part(&r.path)))
                .collect();
            let result = match plan.then {
                Then::Apart => {
                    let mut all = plan.others.clone();
                    all.push(plan.keep);
                    self.with_lib(|lib| lib.set_not_duplicates(&all))
                }
                Then::Merge | Then::Trash => {
                    self.with_lib(|lib| lib.merge_duplicates(plan.keep, &plan.others))
                }
            };
            match result {
                Ok(()) => {
                    if plan.then != Then::Apart {
                        merged += plan.others.len();
                        self.undo_notes
                            .push(crate::undo::Note::Removed(plan.others.clone()));
                    }
                    if plan.then == Then::Trash {
                        problems.extend(self.to_trash(&files));
                    }
                    done.push(plan);
                }
                Err(e) => problems.push(e.to_string()),
            }
        }
        if let Some(found) = &mut self.dupes.found {
            found
                .groups
                .retain(|g| !done.iter().any(|p| p.keep == g.keep));
        }
        if !problems.is_empty() {
            crate::toast::error(problems.join("\n"));
        }
        if merged > 0 {
            self.dupes.status = format!("{} {merged}", tr("Merged, tracks out of the collection:"));
            self.activity
                .push(crate::activity::Level::Done, self.dupes.status.clone());
        }
        self.refresh();
    }

    /// Moves the files to the Trash; what could not be moved, said.
    fn to_trash(&self, files: &[PathBuf]) -> Vec<String> {
        files
            .iter()
            .filter_map(|file| {
                let shown = file.display();
                if super::files::is_inside_other_app_data(file) {
                    return Some(format!(
                        "The file {shown} was kept: it is inside the other DJ application's data folder."
                    ));
                }
                (self.dupes.trasher)(file)
                    .err()
                    .map(|e| format!("The file {shown} could not go to the Trash: {e}"))
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn set_trasher(&mut self, trasher: Trasher) {
        self.dupes.trasher = trasher;
    }

    /// Waits for the search to end (tests): up to a minute, it runs at the
    /// lowest priority beside every other test.
    #[cfg(test)]
    pub(crate) fn wait_for_dupes(&mut self) {
        for _ in 0..6000 {
            self.poll_dupes();
            if self.dupes.job.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the duplicates search did not end");
    }
}
