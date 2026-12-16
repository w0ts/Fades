//! The move of Fades' files into the music folder, in the app: when it
//! starts, what waits for it, and its end in the settings. The work is in
//! `storage::move_run`, the page in `setup::move_view`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{Context, Ui};
use fades_engine::EngineState;

use crate::App;
use crate::collections::Collections;
use crate::deck_view::DeckView;
use crate::i18n::tr;
use crate::setup::READY_FOR_PEOPLE;
use crate::setup::move_view::{self, Action, Page, Report};
use crate::storage::folders;
use crate::storage::move_begin::{Order, Ready};
use crate::storage::move_check::Ask;
use crate::storage::move_run::{self, Answer, Finished, Job, Start};
use crate::storage::mover::{Shared, Way};
use crate::storage::root::MoveState;

/// How often the page is drawn while files move.
const PACE: Duration = Duration::from_millis(100);

/// Where the move stands in this run of the app.
#[derive(Debug, Default)]
pub(crate) enum Moving {
    #[default]
    Idle,
    /// For what works on the files to end.
    Waits(Start, Vec<&'static str>),
    Preparing(Way, Answer<Option<Ready>>),
    Running {
        log: PathBuf,
        way: Way,
        shared: Arc<Shared>,
        answer: Answer<Finished>,
    },
    Over(Report),
}

impl Moving {
    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    /// Nothing is moving, nor waits to.
    pub fn at_rest(&self) -> bool {
        matches!(self, Self::Idle | Self::Over(_))
    }

    /// Files are moving, or about to.
    pub fn works(&self) -> bool {
        matches!(self, Self::Preparing(..) | Self::Running { .. })
    }
}

/// What the app has to remember about the music folder between frames.
#[derive(Debug, Default)]
pub(crate) struct MusicFolder {
    /// New files are looked for once the move is done.
    pub import_waits: bool,
    /// It was away at the last look, and that was said.
    pub away: bool,
}

/// Whether a move cut short goes on at this start of the app: until then
/// nothing may look for new files in folders half moved.
pub(crate) fn goes_on(state: &MoveState) -> bool {
    READY_FOR_PEOPLE
        && matches!(
            state,
            MoveState::Running(_) | MoveState::Undoing(_) | MoveState::Waiting(_)
        )
}

impl App {
    /// At the start: goes on with a move that was cut short, and with the
    /// files the decks had loaded.
    pub(crate) fn resume_move(&mut self) {
        if !goes_on(&self.settings.storage_move) {
            return;
        }
        match self.settings.storage_move.clone() {
            MoveState::Running(log) | MoveState::Waiting(log) => self.start_move(Start::Rest(log)),
            MoveState::Undoing(log) => self.start_move(Start::Undo(log)),
            _ => {}
        }
    }

    /// Moves the files Fades has now into the music folder, if that was
    /// asked for.
    pub(super) fn move_files_offered(&mut self) {
        let Some(root) = self.settings.storage_root.clone() else {
            return;
        };
        if self.settings.storage_move != MoveState::Offered {
            return;
        }
        let env = &self.setup.env;
        let order = Order {
            ask: Ask {
                places: env.places.clone(),
                library: env.library.clone(),
                settings: Box::new(self.settings.clone()),
                root,
                loaded: self.loaded_files().map(Path::to_path_buf).collect(),
            },
            logs: env.logs.clone(),
        };
        self.start_move(Start::New(Box::new(order)));
    }

    /// Nothing moves before people may see the setup.
    pub(crate) fn start_move(&mut self, start: Start) {
        if READY_FOR_PEOPLE && !self.moving.works() {
            self.prefs.open = false;
            self.moving = Moving::Waits(start, Vec::new());
        }
    }

    /// Sharing, backups and transfers rest: files are on their way, or a
    /// move cut short is still to go on.
    pub(crate) fn rests_for_move(&self) -> bool {
        self.moving.works() || (READY_FOR_PEOPLE && self.settings.storage_move.under_way())
    }

    fn loaded_files(&self) -> impl Iterator<Item = &Path> {
        self.decks.iter().flat_map(DeckView::loaded_paths)
    }

    /// Once a frame, before sharing has its turn.
    pub(crate) fn update_move(&mut self, ctx: &Context) {
        if let Some(root) = self.settings.storage_root.as_deref()
            && !self.rests_for_move()
            && let Some(next) = folders::homed(&self.settings.collections, root)
        {
            self.set_collections(next);
        }
        match std::mem::take(&mut self.moving) {
            Moving::Idle => {}
            Moving::Waits(start, _) => self.settle(start),
            Moving::Preparing(way, answer) => match answer.take() {
                None => self.moving = Moving::Preparing(way, answer),
                Some(ready) => self.run_move(way, ready),
            },
            Moving::Running {
                log,
                way,
                shared,
                answer,
            } => {
                if let Some(finished) = answer.take() {
                    self.end_move(way, &log, finished);
                } else {
                    shared.set_loaded(self.loaded_files());
                    self.moving = Moving::Running {
                        log,
                        way,
                        shared,
                        answer,
                    };
                }
            }
            over @ Moving::Over(_) => self.moving = over,
        }
        if !self.moving.at_rest() {
            ctx.request_repaint_after(PACE);
        }
    }

    /// Waits until nothing else works on the files, then has the move got
    /// ready.
    fn settle(&mut self, start: Start) {
        let mut busy = self.browser.running_tasks();
        if !self.sync.borrow().files_at_rest() {
            busy.push("Sync");
        }
        if self.wifi.borrow().pulling() {
            busy.push("Receiving music");
        }
        if self.recorder.recording() || self.set_recording() || self.set_saving() {
            busy.push("Recording");
        }
        if self.compaction_runs() {
            busy.push("Looking after the library");
        }
        if start.way() == Way::Back && self.loaded_files().next().is_some() {
            busy.push("Tracks on the decks: unload them");
        }
        if !busy.is_empty() {
            self.moving = Moving::Waits(start, busy);
            return;
        }
        let Some(outcome) = self.sync.borrow_mut().pause(tr("Paused while files move")) else {
            self.moving = Moving::Waits(start, vec!["Sync"]);
            return;
        };
        if let Some(next) = self
            .settings
            .collections
            .with_left_folders(outcome.left_folders.iter())
        {
            self.set_collections(next);
        }
        self.browser.hold_background(true);
        let way = start.way();
        // What changed while it waited counts.
        let start = match start {
            Start::New(mut order) => {
                *order.ask.settings = self.settings.clone();
                order.ask.loaded = self.loaded_files().map(Path::to_path_buf).collect();
                Start::New(order)
            }
            other => other,
        };
        match move_run::prepare(start, self.settings.collections.clone()) {
            Ok(answer) => self.moving = Moving::Preparing(way, answer),
            Err(e) => self.move_over(Report::failed(way, e)),
        }
    }

    /// The log is written: the settings say so on the disk, and then the
    /// first file moves.
    fn run_move(&mut self, way: Way, ready: Result<Option<Ready>, String>) {
        let ready = match ready {
            Ok(Some(ready)) => ready,
            Ok(None) => {
                self.settings.storage_move = MoveState::Never;
                return self.move_over(Report::nothing(way));
            }
            Err(e) => return self.move_over(Report::failed(way, e)),
        };
        let before = self.settings.clone();
        let log = ready.log;
        self.settings.storage_move = match way {
            Way::There => MoveState::Running(log.clone()),
            Way::Back => MoveState::Undoing(log.clone()),
        };
        self.set_collections(ready.collections);
        let shared = Arc::new(Shared::default());
        shared.set_loaded(self.loaded_files());
        let job = Job {
            log: log.clone(),
            way,
            library: self.setup.env.library.clone(),
            sharing: self.sync.borrow().leaving_file(),
            stay: ready.stay,
        };
        let started = self
            .save_settings_now()
            .and_then(|()| move_run::start(job, &shared));
        match started {
            Ok(answer) => {
                self.moving = Moving::Running {
                    log,
                    way,
                    shared,
                    answer,
                };
            }
            Err(e) => {
                self.set_collections(before.collections.clone());
                self.settings = before;
                self.move_over(Report::failed(way, e));
            }
        }
    }

    /// The settings on the disk at once. The app's own keeping of them comes
    /// at the end of a frame.
    fn save_settings_now(&mut self) -> Result<(), String> {
        if !self.persist {
            return Ok(());
        }
        let failed = |e: std::io::Error| format!("{} {e}", tr("Cannot save the settings:"));
        self.settings.save().map_err(failed)?;
        std::fs::File::open(crate::prefs::settings_path())
            .and_then(|f| f.sync_all())
            .map_err(failed)
    }

    fn end_move(&mut self, way: Way, log: &Path, finished: Result<Finished, String>) {
        let finished = match finished {
            Ok(finished) => finished,
            Err(e) => {
                // Nothing says how far it came: the next start finds out.
                self.move_over(Report::failed(way, e));
                return;
            }
        };
        let Finished {
            end, head, gone, ..
        } = &finished;
        let collections = self.settings.collections.without_folders(gone);
        let log = log.to_path_buf();
        if end.halted.is_some() {
            self.settings.storage_move = MoveState::Stopped(log);
        } else if way == Way::There {
            self.settings.storage_move = if end.loaded > 0 {
                MoveState::Waiting(log)
            } else {
                MoveState::Done(log)
            };
        } else {
            self.settings = folders::root_before(&self.settings);
        }
        let collections = if way == Way::Back && end.halted.is_none() {
            marks_back(&collections, &head.marks)
        } else {
            collections
        };
        let before = self.settings.collections.all_folders();
        self.release_unused(&before, &collections.all_folders());
        self.set_collections(collections);
        let left = self.settings.storage_move.log().is_some() && end.halted.is_some();
        self.move_over(Report::of(way, finished, left));
        if let Err(e) = self.save_settings_now() {
            crate::toast::error(e);
        }
    }

    fn move_over(&mut self, report: Report) {
        self.browser.files_moved();
        self.browser.hold_background(false);
        self.sync.borrow_mut().place_soon();
        self.moving = Moving::Over(report);
        if std::mem::take(&mut self.music_folder.import_waits) {
            self.browser.import_music_folders();
        }
    }

    /// Draws the move's page, instead of the decks.
    pub(crate) fn move_frame(&mut self, ui: &mut Ui, state: &EngineState) {
        self.prepare_browser(state);
        let page = match &self.moving {
            Moving::Idle => return,
            Moving::Waits(_, busy) => Page::Waits(busy.clone()),
            Moving::Preparing(..) => Page::Preparing,
            Moving::Running { way, shared, .. } => Page::Running {
                way: *way,
                at: shared.at(),
                stopping: shared.stopping(),
            },
            Moving::Over(report) => Page::Over {
                report: report.clone(),
                undo: folders::undoable(&self.settings).is_some(),
            },
        };
        let (control, phone) = self.setup_sizes(ui.ctx());
        if let Some(action) = move_view::show(ui, &page, control, phone) {
            self.move_pressed(action);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn move_pressed(&mut self, action: Action) {
        match action {
            Action::Stop => match &self.moving {
                Moving::Running { shared, .. } => shared.stop(),
                // Nothing moved yet. A move cut short stays one.
                Moving::Waits(..) => {
                    if let MoveState::Running(log) | MoveState::Undoing(log) =
                        self.settings.storage_move.clone()
                    {
                        self.settings.storage_move = MoveState::Stopped(log);
                    }
                    self.moving = Moving::Idle;
                }
                _ => {}
            },
            Action::Close => self.moving = Moving::Idle,
            Action::Undo => {
                if let Some(log) = folders::undoable(&self.settings).map(Path::to_path_buf) {
                    self.start_move(Start::Undo(log));
                }
            }
            Action::Rest => self.move_the_rest(),
        }
    }

    /// Goes on with a move that was stopped, or begins one that could not.
    pub(crate) fn move_the_rest(&mut self) {
        match self.settings.storage_move.clone() {
            MoveState::Stopped(log) | MoveState::Waiting(log) | MoveState::Running(log) => {
                self.start_move(Start::Rest(log));
            }
            MoveState::Undoing(log) => self.start_move(Start::Undo(log)),
            MoveState::Offered => self.move_files_offered(),
            _ => {}
        }
    }
}

/// The folders marked for receiving before the move, for the collections
/// that have none now.
fn marks_back(
    collections: &Collections,
    marks: &std::collections::BTreeMap<String, PathBuf>,
) -> Collections {
    collections.with_marks(|c| c.receive.clone().or_else(|| marks.get(&c.id).cloned()))
}
