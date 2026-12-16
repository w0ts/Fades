//! Files that turn up and are tracks deleted here before, on computers: the
//! system's Trash gives back only the file, `trash::Memory` the track. Files
//! are looked up by their audio, on threads: a scan's new files before they
//! are added, files the person adds right after. The library takes the
//! tracks back here, a few at a time.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use fades_library::FileFacts;

use super::Browser;
use crate::trash::{Found, Memory};

/// How long a frame may spend on giving tracks back.
const BUDGET: Duration = Duration::from_millis(10);

/// A new file of a scan that is a deleted track.
pub(super) type Returning = (PathBuf, FileFacts, Found);

/// What a thread found about files that were added.
struct Answer {
    found: Vec<(i64, Found)>,
    /// What waits for it to be analysed.
    analyse: Vec<i64>,
}

pub(super) struct Recall {
    memory: Option<Memory>,
    asked: usize,
    answer: Sender<Answer>,
    answers: Receiver<Answer>,
    found: VecDeque<(i64, Found)>,
    analyse: Vec<i64>,
    /// Remembered tracks that are in the library again.
    used: Vec<String>,
    /// Tracks changed since the list was last read.
    gave: Vec<i64>,
}

impl Default for Recall {
    fn default() -> Self {
        let (answer, answers) = channel();
        Self {
            memory: None,
            asked: 0,
            answer,
            answers,
            found: VecDeque::new(),
            analyse: Vec::new(),
            used: Vec::new(),
            gave: Vec::new(),
        }
    }
}

impl Recall {
    pub(super) fn memory(&self) -> Option<&Memory> {
        self.memory.as_ref()
    }

    /// The tracks used are in the library: the memory lets go of them.
    fn forget_used(&mut self) {
        let names = std::mem::take(&mut self.used);
        let Some(memory) = self.memory.clone().filter(|_| !names.is_empty()) else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("deleted tracks".into())
            .spawn(move || {
                for name in &names {
                    memory.forget(name);
                }
            });
        if let Err(e) = spawned {
            log::warn!("deleted tracks: {e}");
        }
    }
}

impl Browser {
    /// Where deleted tracks are remembered; until it is set none is.
    pub(crate) fn set_memory(&mut self, memory: Option<Memory>) {
        self.recall.memory = memory;
    }

    /// Takes the deleted tracks a scan found back into the library, a few a
    /// frame: gives the ids, and the files that are new tracks after all.
    pub(super) fn bring_back_returning(
        &mut self,
        returning: &mut VecDeque<Returning>,
    ) -> (Vec<i64>, Vec<(PathBuf, FileFacts)>) {
        let (mut back, mut new) = (Vec::new(), Vec::new());
        let start = Instant::now();
        while start.elapsed() < BUDGET
            && let Some((file, facts, found)) = returning.pop_front()
        {
            let id =
                self.with_lib_value(|lib| lib.bring_back_found(&found.kept, &found.uid, &file));
            match id {
                Ok(Some(id)) => {
                    back.push(id);
                    self.recall.used.push(found.name);
                }
                Ok(None) => new.push((file, facts)),
                Err(e) => {
                    log::warn!("deleted tracks: {} is added anew: {e}", file.display());
                    new.push((file, facts));
                }
            }
        }
        if returning.is_empty() {
            self.recall.forget_used();
        }
        (back, new)
    }

    /// Of files just added, with their ids, those the list did not have when
    /// it was last read.
    pub(super) fn not_listed(&self, added: &[(i64, PathBuf)]) -> Vec<(i64, PathBuf)> {
        let listed = |file: &PathBuf| self.by_path.contains_key(file.to_string_lossy().as_ref());
        let new = added.iter().filter(|(_, file)| !listed(file));
        new.cloned().collect()
    }

    /// Looks whether the files of tracks just added are of tracks deleted
    /// here before. The tracks `to_analyse` are analysed once that is known.
    pub(super) fn recall(&mut self, new: Vec<(i64, PathBuf)>, to_analyse: &[i64]) {
        let Some(memory) = self.recall.memory.clone().filter(|_| !new.is_empty()) else {
            self.analyse_imported(to_analyse);
            return;
        };
        let (answer, ctx) = (self.recall.answer.clone(), self.ctx.clone());
        let analyse = to_analyse.to_vec();
        let spawned = std::thread::Builder::new()
            .name("deleted tracks".into())
            .spawn(move || {
                crate::background_pace::lowest_priority();
                let index = memory.index();
                let found = new
                    .into_iter()
                    .filter_map(|(id, file)| Some((id, index.find(&file)?)))
                    .collect();
                // The app may have closed meanwhile.
                drop(answer.send(Answer { found, analyse }));
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            });
        match spawned {
            Ok(_) => self.recall.asked += 1,
            Err(e) => {
                log::warn!("deleted tracks: {e}");
                self.analyse_imported(to_analyse);
            }
        }
    }

    /// Every frame: the tracks found again get back what they were.
    pub(super) fn tick_recall(&mut self) {
        while let Ok(answer) = self.recall.answers.try_recv() {
            self.recall.asked -= 1;
            self.recall.found.extend(answer.found);
            self.recall.analyse.extend(answer.analyse);
        }
        let start = Instant::now();
        while start.elapsed() < BUDGET
            && let Some((id, found)) = self.recall.found.pop_front()
        {
            // On a deck it plays as it was loaded.
            if self.loaded.contains(&id) {
                continue;
            }
            match self.with_lib_value(|lib| lib.give_back(id, &found.kept, &found.uid)) {
                Ok(true) => {
                    self.recall.used.push(found.name);
                    self.recall.gave.push(id);
                }
                Ok(false) => {}
                Err(e) => log::warn!("deleted tracks: track {id} stays new: {e}"),
            }
        }
        if !self.recall.found.is_empty() {
            self.repaint();
            return;
        }
        let gave = std::mem::take(&mut self.recall.gave);
        if !gave.is_empty() {
            self.recall.forget_used();
            self.refresh_changed(&gave);
            self.refresh_soon();
        }
        if !self.recall.analyse.is_empty() {
            let ids = std::mem::take(&mut self.recall.analyse);
            self.analyse_imported(&ids);
        }
    }

    /// Waits until the added files are looked up (tests).
    #[cfg(test)]
    pub(crate) fn wait_for_recall(&mut self) {
        // Generous: a busy machine leaves a low-priority thread waiting.
        for _ in 0..100_000 {
            self.tick_recall();
            if self.recall.asked == 0 && self.recall.found.is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the added files are still looked up");
    }
}
