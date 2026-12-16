//! Deleting: tracks out of the collection, and files into the trash. The
//! files go on a thread of their own (a network drive can take seconds
//! each); what the library holds about a file leaves only once the file is
//! in the trash, so a file the trash refuses stays as it was, and the person
//! is asked whether to delete it for good.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use fades_library::KeptTrack;

use super::Browser;
use super::files::is_inside_other_app_data;
use super::trash_desk::{TrashAsk, files_text};
use crate::background_jobs::{Job, JobKind};
use crate::i18n::tr;
use crate::kits::Change as KitChange;
use crate::modal::Ask;
use crate::trash::{self, Identity, Memory, Put, Trash, What};

const DELETE_CHUNK: usize = 50;
const DELETE_BUDGET: Duration = Duration::from_millis(15);
/// How many files wait on the thread: what the library holds about them is
/// read only that much ahead.
const AHEAD: usize = 32;

/// What leaves the library with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum With {
    /// The track's row and all it is in.
    Track(i64),
    /// The track's place in Recordings; its row stays.
    Recording(i64),
    Nothing,
}

/// A file to delete.
#[derive(Debug, Clone)]
pub(super) struct Doomed {
    pub file: PathBuf,
    pub with: With,
    pub what: What,
    /// What the library held about it, read before it changed.
    pub kept: Option<KeptTrack>,
    /// Deleted for good, as the person confirmed; else it goes to the trash.
    pub for_good: bool,
}

impl Doomed {
    pub fn new(file: PathBuf, with: With) -> Self {
        Self {
            file,
            with,
            what: What::File,
            kept: None,
            for_good: false,
        }
    }

    fn track(&self) -> Option<i64> {
        match self.with {
            With::Track(id) | With::Recording(id) => Some(id),
            With::Nothing => None,
        }
    }
}

/// What became of a file.
enum End {
    Gone,
    /// It was gone already, or it is another application's: said, and what
    /// the library holds goes all the same.
    Said(String),
    /// The trash does not take it, and why.
    Refused(String),
    /// It could not be deleted for good.
    Failed(String),
}

/// A file the trash did not take.
#[derive(Debug, Clone)]
pub(super) struct Refused {
    pub doomed: Doomed,
    pub why: String,
}

fn carry_out(trash: &Trash, memory: Option<&Memory>, doomed: &mut Doomed) -> End {
    let file = &doomed.file;
    if is_inside_other_app_data(file) {
        return End::Said(format!(
            "The file {} was not deleted: it is inside the other DJ application's data folder.",
            file.display()
        ));
    }
    if let Some(gone) = trash::gone_already(file, &doomed.what) {
        return End::Said(gone);
    }
    if doomed.for_good {
        return match trash::delete_for_good(file, &doomed.what) {
            Ok(()) => End::Gone,
            Err(e) => End::Failed(e),
        };
    }
    let put = Put {
        file: file.clone(),
        kept: doomed.kept.take(),
        what: doomed.what.clone(),
        ..Put::default()
    };
    // Read while the file is where it was.
    let known = memory
        .zip(put.kept.as_ref())
        .and_then(|(memory, kept)| Some((memory, Identity::of(file, kept)?, kept)));
    match trash.put(&put) {
        Ok(()) => {
            if let Some((memory, who, kept)) = known
                && let Err(e) = memory.remember(&who, kept, trash::now_ms())
            {
                log::warn!("trash: {} is not remembered: {e}", file.display());
            }
            End::Gone
        }
        Err(why) => {
            log::warn!("trash: {} not taken: {why}", file.display());
            doomed.kept = put.kept;
            End::Refused(why)
        }
    }
}

/// The thread the files are deleted on.
struct Mover {
    jobs: Sender<Doomed>,
    ended: Receiver<(Doomed, End)>,
    out: usize,
}

impl Mover {
    fn start(
        trash: Trash,
        memory: Option<Memory>,
        ctx: Option<eframe::egui::Context>,
    ) -> std::io::Result<Self> {
        let (jobs, to_do) = channel::<Doomed>();
        let (done, ended) = channel();
        std::thread::Builder::new()
            .name("trash".into())
            .spawn(move || {
                for mut doomed in to_do {
                    let end = carry_out(&trash, memory.as_ref(), &mut doomed);
                    if done.send((doomed, end)).is_err() {
                        return;
                    }
                    if let Some(ctx) = &ctx {
                        ctx.request_repaint();
                    }
                }
                if let Some(memory) = &memory {
                    memory.prune();
                }
            })?;
        Ok(Self {
            jobs,
            ended,
            out: 0,
        })
    }
}

#[derive(Default)]
pub(super) struct Deletion {
    rows: VecDeque<i64>,
    files: VecDeque<Doomed>,
    mover: Option<Mover>,
    /// What can leave the library now: its file is gone.
    ended: Vec<With>,
    /// What is gone of the drum kits.
    kits: Vec<PathBuf>,
    problems: Vec<String>,
    refused: Vec<Refused>,
    trashed: usize,
    pub(super) done: usize,
    /// Something else than tracks is among them.
    others: bool,
    pub(super) total: usize,
    pub(super) check_after: bool,
    started: Option<Instant>,
}

impl Deletion {
    /// "3 tracks", or files when there is more than tracks.
    fn count(&self) -> String {
        if self.others {
            files_text(self.done)
        } else {
            super::analysis::count(self.done)
        }
    }

    fn running(&self) -> bool {
        let out = self.mover.as_ref().is_some_and(|m| m.out > 0);
        out || !(self.rows.is_empty() && self.files.is_empty() && self.ended.is_empty())
    }

    /// Takes what the thread has done.
    fn collect(&mut self) {
        let Some(mover) = &mut self.mover else {
            return;
        };
        loop {
            match mover.ended.try_recv() {
                Ok((doomed, end)) => {
                    mover.out -= 1;
                    let for_good = doomed.for_good;
                    match end {
                        End::Gone | End::Said(_) => {
                            if let End::Said(text) = end {
                                self.problems.push(text);
                            } else {
                                self.trashed += usize::from(!for_good);
                            }
                            if doomed.what != What::File {
                                self.kits.push(doomed.file);
                            }
                            self.ended.push(doomed.with);
                        }
                        End::Refused(why) => {
                            self.total -= 1;
                            self.refused.push(Refused { doomed, why });
                        }
                        End::Failed(text) => {
                            self.total -= 1;
                            self.problems.push(text);
                        }
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    if mover.out > 0 {
                        self.problems
                            .push(tr("Deleting stopped: some files are still there.").to_owned());
                    }
                    self.files.clear();
                    self.mover = None;
                    return;
                }
            }
        }
    }
}

/// The question once the trash refused `refused`: nothing was deleted, and
/// the only other way is for good.
fn refused_question(refused: &[Refused]) -> String {
    const NAMED: usize = 5;
    let mut lines = vec![match refused.len() {
        1 => tr("The Trash does not take this file:").to_owned(),
        n => format!("{n} {}", tr("files: the Trash does not take them.")),
    }];
    lines.extend(refused.iter().take(NAMED).map(|r| {
        let name = r.doomed.file.file_name().unwrap_or_default();
        format!("• {} ({})", name.to_string_lossy(), r.why)
    }));
    if refused.len() > NAMED {
        lines.push(format!("• {} {}", refused.len() - NAMED, tr("more")));
    }
    lines.push(String::new());
    lines.push(
        tr("Nothing was deleted. Delete for good instead? This cannot be undone.").to_owned(),
    );
    lines.join("\n")
}

impl Browser {
    pub(super) fn delete_selection(&mut self) {
        let tracks: Vec<i64> = self
            .acting_selection()
            .into_iter()
            .filter(|&id| id >= 0)
            .collect();
        if tracks.iter().any(|t| self.loaded.contains(t)) {
            crate::toast::warning(
                "The track(s) you attempt to delete are currently loaded into the deck(s). \
                 Please unload them first.",
            );
            return;
        }
        if !tracks.is_empty() {
            self.deleting = Some((tracks, false));
        }
    }

    /// Takes `tracks` out of the collection; with `from_disk` their files go
    /// to the trash first, and a track whose file stays is kept.
    pub(super) fn delete_tracks(&mut self, tracks: &[i64], from_disk: bool) {
        if tracks.is_empty() {
            return;
        }
        self.selection.clear();
        let (mut rows, mut files) = (Vec::new(), Vec::new());
        for &id in tracks {
            match self.row(id).filter(|_| from_disk) {
                Some(t) => files.push(Doomed::new(
                    PathBuf::from(fades_library::drives::file_part(&t.path)),
                    With::Track(id),
                )),
                None => rows.push(id),
            }
        }
        self.deletion_of(rows, files);
    }

    /// Puts files in the trash, and takes out of the library what goes
    /// `with` each.
    pub(super) fn delete_files(&mut self, files: Vec<Doomed>) {
        self.deletion_of(Vec::new(), files);
    }

    /// Puts a file the library does not hold (a recorded set) in the trash.
    pub(crate) fn trash_file(&mut self, file: PathBuf) {
        self.delete_files(vec![Doomed::new(file, With::Nothing)]);
    }

    /// Puts a drum kit, or a sound of one, in the trash.
    pub(crate) fn trash_of_kit(&mut self, file: PathBuf, what: What) {
        self.delete_files(vec![Doomed {
            what,
            ..Doomed::new(file, With::Nothing)
        }]);
    }

    /// Deletes for good the files the trash refused, as the person
    /// confirmed.
    pub(super) fn delete_refused(&mut self, refused: Vec<Refused>) {
        let for_good = refused.into_iter().map(|r| Doomed {
            for_good: true,
            kept: None,
            ..r.doomed
        });
        self.delete_files(for_good.collect());
    }

    fn deletion_of(&mut self, rows: Vec<i64>, files: Vec<Doomed>) {
        if rows.is_empty() && files.is_empty() {
            return;
        }
        let deletion = self.deletion.get_or_insert_with(Deletion::default);
        deletion.started.get_or_insert_with(Instant::now);
        deletion.others |= files.iter().any(|f| f.with == With::Nothing);
        deletion.total += rows.len() + files.len();
        deletion.rows.extend(rows);
        deletion.files.extend(files);
        self.repaint();
    }

    pub(super) fn repaint(&self) {
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    pub(super) fn collect_deletion(&mut self) {
        let Some(mut deletion) = self.deletion.take() else {
            return;
        };
        let start = Instant::now();
        deletion.collect();
        let kits = deletion.kits.drain(..).map(KitChange::Gone);
        self.kit_changes.extend(kits);
        self.send_files(&mut deletion, start);
        while start.elapsed() < DELETE_BUDGET {
            let mut batch = std::mem::take(&mut deletion.ended);
            let room = DELETE_CHUNK
                .saturating_sub(batch.len())
                .min(deletion.rows.len());
            batch.extend(deletion.rows.drain(..room).map(With::Track));
            if batch.is_empty() {
                break;
            }
            deletion.done += batch.len();
            self.drop_from_library(&batch);
        }
        if deletion.running() {
            // The thread asks for a frame itself when a file is done.
            if !deletion.rows.is_empty() {
                self.repaint();
            }
            self.deletion = Some(deletion);
            return;
        }
        self.deletion_ended(deletion);
    }

    /// Hands files to the thread, each with what the library holds about it
    /// when the trash keeps that, or this computer remembers it.
    fn send_files(&mut self, deletion: &mut Deletion, start: Instant) {
        if deletion.files.is_empty() {
            return;
        }
        if deletion.mover.is_none() {
            let memory = self.recall.memory().cloned();
            match Mover::start(self.trash.trash().clone(), memory, self.ctx.clone()) {
                Ok(mover) => deletion.mover = Some(mover),
                Err(e) => {
                    deletion.problems.push(e.to_string());
                    deletion.files.clear();
                }
            }
        }
        let keeps = self.trash.trash().own().is_some();
        let remembers = self.recall.memory().is_some();
        while let Some(mover) = &mut deletion.mover
            && mover.out < AHEAD
            && start.elapsed() < DELETE_BUDGET
            && let Some(mut doomed) = deletion.files.pop_front()
        {
            // (The row of a recording stays: there is nothing to remember.)
            if (keeps || remembers && matches!(doomed.with, With::Track(_)))
                && !doomed.for_good
                && doomed.kept.is_none()
                && let Some(id) = doomed.track()
                && let Ok(lib) = &self.lib
            {
                doomed.kept = lib.keep_track(id).unwrap_or_else(|e| {
                    log::warn!("trash: the library's rows of track {id} are not kept: {e}");
                    None
                });
            }
            if mover.jobs.send(doomed).is_ok() {
                mover.out += 1;
            }
        }
    }

    /// The library lets go of what went with files that are gone.
    fn drop_from_library(&mut self, gone: &[With]) {
        let ids = |wanted: fn(&With) -> Option<i64>| gone.iter().filter_map(wanted).collect();
        let tracks: Vec<i64> = ids(|w| match w {
            With::Track(id) => Some(*id),
            _ => None,
        });
        let recordings: Vec<i64> = ids(|w| match w {
            With::Recording(id) => Some(*id),
            _ => None,
        });
        if !tracks.is_empty() {
            let result = self.with_lib(|lib| lib.delete_tracks(&tracks));
            if result.is_ok() {
                self.undo_notes.push(crate::undo::Note::Removed(tracks));
            }
            Self::report(result);
        }
        if let Some(list) = self.recordings.filter(|_| !recordings.is_empty()) {
            let result = self.with_lib(|lib| {
                let held = lib.node_tracks(list)?;
                let entries: Vec<usize> = (0..held.len())
                    .filter(|&i| recordings.contains(&held[i]))
                    .collect();
                lib.remove_entries(list, &entries)
            });
            Self::report(result);
        }
    }

    fn deletion_ended(&mut self, deletion: Deletion) {
        if !deletion.problems.is_empty() {
            crate::toast::error(deletion.problems.join("\n"));
        }
        if deletion.done > 0 {
            let what = if deletion.trashed > 0 {
                tr("Moved to the Trash:")
            } else {
                tr("Deleted:")
            };
            self.activity.push(
                crate::activity::Level::Done,
                format!("{what} {}", deletion.count()),
            );
        }
        if deletion.mover.is_some() {
            self.trash.changed(self.ctx.as_ref());
        }
        if !deletion.refused.is_empty() {
            let question = refused_question(&deletion.refused);
            self.trash.ask(
                Ask::new("Delete for Good", question)
                    .cancel("Cancel")
                    .danger("Delete for Good", TrashAsk::Refused(deletion.refused)),
            );
        }
        self.refresh_changed(&[]);
        if deletion.check_after {
            self.check_consistency();
        }
    }

    /// The deletion running, as the status row shows it.
    pub(super) fn deletion_job(&self) -> Option<Job> {
        let deletion = self.deletion.as_ref()?;
        let job = Job::new(JobKind::Deletion, "Deleting").counted(deletion.done, deletion.total);
        Some(match deletion.started {
            Some(started) => job.since(started),
            None => job,
        })
    }

    pub(super) fn purge_recordings(&mut self) {
        if self.selection.len() > 0 {
            self.ask = Some(Ask::destructive(
                "Delete",
                "Move the files of the selected recordings to the Trash?",
                "Delete",
                super::dialogs::BrowserAsk::PurgeRecordings,
            ));
        }
    }

    /// The selected recordings' files go to the trash and leave Recordings.
    pub(super) fn delete_recordings(&mut self) {
        let files = self
            .selected_rows()
            .iter()
            .filter_map(|&(_, id)| self.row(id))
            .map(|t| Doomed::new(PathBuf::from(&t.path), With::Recording(t.id)))
            .collect();
        self.selection.clear();
        self.delete_files(files);
    }

    /// Deletes `tracks` and their files, as once confirmed (tests).
    #[cfg(test)]
    pub(crate) fn delete_from_disk(&mut self, tracks: &[i64]) {
        self.delete_tracks(tracks, true);
    }

    /// The first question about deleting `tracks`, or none (tests).
    #[cfg(test)]
    pub(crate) fn ask_delete(&mut self, tracks: &[i64]) {
        self.deleting = (!tracks.is_empty()).then(|| (tracks.to_vec(), true));
    }

    /// Runs the deletion to its end (tests).
    #[cfg(test)]
    pub(crate) fn wait_for_deletion(&mut self) {
        // Generous: a busy machine leaves a low-priority thread waiting.
        for _ in 0..100_000 {
            self.collect_deletion();
            if self.deletion.is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the deletion did not end");
    }
}
