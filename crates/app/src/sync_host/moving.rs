//! The one-time move of music received before (see
//! `crate::received::moving`) as the Preferences start it: a check that
//! changes nothing, then the move, or the move back. Each on a worker; the
//! page reads where it stands. Nothing of it runs unless the person asks.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::received::moving::{self, DryRun, Job, Outcome};
use crate::received::sweep::{self, Need};

use super::SyncHost;
use super::settings::SyncSettings;

/// Where the move stands.
#[derive(Default)]
pub(crate) enum MoveState {
    #[default]
    Idle,
    Checking(std::thread::JoinHandle<DryRun>),
    Checked(DryRun),
    Moving(std::thread::JoinHandle<Outcome>),
    MovingBack(std::thread::JoinHandle<Outcome>),
    Done {
        outcome: Outcome,
        back: bool,
    },
}

impl MoveState {
    /// A worker of it is at the files.
    pub fn works(&self) -> bool {
        matches!(
            self,
            Self::Checking(_) | Self::Moving(_) | Self::MovingBack(_)
        )
    }
}

/// What the page shows of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MoveView {
    Idle,
    Busy,
    Checked {
        tracks: usize,
        bytes: u64,
        placed: usize,
        senders: Vec<(String, usize)>,
        loaded: usize,
        waiting: usize,
        unknown: usize,
    },
    Done {
        outcome: Outcome,
        back: bool,
    },
}

impl SyncHost {
    /// The move's log: one file, kept until the move is undone.
    fn move_log(&self) -> Option<PathBuf> {
        Some(self.config.dir.as_ref()?.join("received-move.jsonl"))
    }

    /// A move was made and can be undone.
    pub(crate) fn can_move_back(&self) -> bool {
        self.move_log().is_some_and(|l| l.is_file())
    }

    fn move_job(&self, settings: &SyncSettings, shares: BTreeMap<String, String>) -> Option<Job> {
        let (Some(staging), Some(dir)) = (
            self.config.legacy_audio_dir.clone(),
            self.config.dir.clone(),
        ) else {
            return None;
        };
        let fallback = self
            .placing
            .collections
            .as_ref()
            .and_then(|c| c.list().first())
            .map_or_else(String::new, |c| c.name.clone());
        Some(Job {
            sync: sweep::Job {
                staging,
                senders: super::placing::staged_senders(settings, &dir),
                destinations: self.placing.destinations.clone(),
                loaded: self.placing.loaded.clone(),
                hurry: true,
                ..sweep::Job::default()
            },
            imports: self
                .config
                .legacy_audio_dir
                .as_ref()
                .and_then(|d| d.parent())
                .map(PathBuf::from),
            share_collections: shares,
            share_fallback: fallback,
            copies: Some(super::safety_copies_dir(&dir)),
        })
    }

    /// Looks for what would move (after finishing a move that stopped
    /// halfway). `shares`: the collection picked for each Fades Share
    /// sender.
    pub(crate) fn check_move(&mut self, settings: &SyncSettings, shares: BTreeMap<String, String>) {
        let (Ok(lib), Some(job), Some(log)) = (
            self.library(),
            self.move_job(settings, shares),
            self.move_log(),
        ) else {
            return;
        };
        if !matches!(
            self.moving.state,
            MoveState::Idle | MoveState::Checked(_) | MoveState::Done { .. }
        ) {
            return;
        }
        let handle = std::thread::Builder::new()
            .name("received-move".into())
            .spawn(move || {
                moving::resume(&lib, &log);
                moving::dry_run(&lib, &job)
            });
        match handle {
            Ok(h) => self.moving.state = MoveState::Checking(h),
            Err(e) => log::warn!("received: the check cannot start: {e}"),
        }
    }

    /// Moves what the last check found.
    pub(crate) fn start_move(&mut self, settings: &SyncSettings, shares: BTreeMap<String, String>) {
        let MoveState::Checked(dry) = std::mem::take(&mut self.moving.state) else {
            return;
        };
        let (Some(lib), Some(job), Some(log)) = (
            self.library.clone(),
            self.move_job(settings, shares),
            self.move_log(),
        ) else {
            self.moving.state = MoveState::Checked(dry);
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("received-move".into())
            .spawn(move || moving::run(&lib, &job, &dry.ready, &log));
        match spawned {
            Ok(h) => self.moving.state = MoveState::Moving(h),
            Err(e) => log::warn!("received: the move cannot start: {e}"),
        }
    }

    /// Undoes the move.
    pub(crate) fn move_back(&mut self) {
        let (Some(lib), Some(log)) = (self.library.clone(), self.move_log()) else {
            return;
        };
        if !matches!(
            self.moving.state,
            MoveState::Idle | MoveState::Checked(_) | MoveState::Done { .. }
        ) {
            return;
        }
        let loaded = self.placing.loaded.clone();
        let spawned = std::thread::Builder::new()
            .name("received-move".into())
            .spawn(move || moving::undo(&lib, &log, &loaded));
        match spawned {
            Ok(h) => self.moving.state = MoveState::MovingBack(h),
            Err(e) => log::warn!("received: the move back cannot start: {e}"),
        }
    }

    /// Takes in a worker that finished; true when the library changed.
    pub(super) fn follow_move(&mut self) -> bool {
        let state = std::mem::take(&mut self.moving.state);
        let (next, changed) = match state {
            MoveState::Checking(h) if h.is_finished() => {
                let dry = h.join().unwrap_or_default();
                self.moving.needs.clone_from(&dry.needs);
                (MoveState::Checked(dry), false)
            }
            MoveState::Moving(h) if h.is_finished() => {
                let outcome = h.join().unwrap_or_default();
                let changed = outcome.moved > 0;
                (
                    MoveState::Done {
                        outcome,
                        back: false,
                    },
                    changed,
                )
            }
            MoveState::MovingBack(h) if h.is_finished() => {
                let outcome = h.join().unwrap_or_default();
                let changed = outcome.moved > 0;
                (
                    MoveState::Done {
                        outcome,
                        back: true,
                    },
                    changed,
                )
            }
            other => (other, false),
        };
        self.moving.state = next;
        changed
    }

    /// Where the move stands, for the page.
    pub(crate) fn move_view(&self) -> MoveView {
        match &self.moving.state {
            MoveState::Idle => MoveView::Idle,
            MoveState::Checking(_) | MoveState::Moving(_) | MoveState::MovingBack(_) => {
                MoveView::Busy
            }
            MoveState::Checked(dry) => {
                let total = dry.total();
                MoveView::Checked {
                    tracks: total.tracks,
                    bytes: total.bytes,
                    placed: total.placed,
                    senders: dry
                        .senders
                        .iter()
                        .map(|(n, c)| (n.clone(), c.tracks))
                        .collect(),
                    loaded: dry.loaded,
                    waiting: dry.waiting,
                    unknown: dry.unknown,
                }
            }
            MoveState::Done { outcome, back } => MoveView::Done {
                outcome: outcome.clone(),
                back: *back,
            },
        }
    }
}

/// The move's part of the host.
#[derive(Default)]
pub(crate) struct Moving {
    pub state: MoveState,
    /// What the last check needs answered.
    pub needs: BTreeSet<Need>,
}
