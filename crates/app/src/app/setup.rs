//! The setup in the app: whether it opens at launch, what its buttons do,
//! and the checks, downloads and test it follows. What it asks and shows is
//! in `crate::setup`.

use eframe::egui::{Context, Ui};
use fades_engine::EngineState;

use crate::App;
use crate::deck_view::DeckView;
use crate::device_test;
use crate::device_test::performance::flow::{Fetch, Flow};
use crate::setup::view::{self, Show, Test};
use crate::setup::{Action, Answer, READY_FOR_PEOPLE, Step, VERSION, Who, steps};
use crate::storage::move_check::{Ask, Check};
use crate::storage::root::RootKind;

/// How often the files being looked at are asked for.
const CHECK_PACE: std::time::Duration = std::time::Duration::from_millis(100);

impl App {
    /// Once a frame: opens the setup at launch for who has something new in
    /// it, and follows what the open one waits for.
    pub(crate) fn update_setup(&mut self, ctx: &Context) {
        // The move's page first.
        if !self.moving.is_idle() {
            return;
        }
        if READY_FOR_PEOPLE && let Some(first_run) = self.setup.launched.take() {
            let who = if first_run {
                Who::New
            } else {
                Who::Existing {
                    models: (self.setup.env.models)()
                        .iter()
                        .any(|r| r.fetch == Fetch::Installed),
                    tested: self.device_test.tested.is_some(),
                }
            };
            self.open_setup(who);
        }
        self.check_files(ctx);
    }

    /// Opens the setup on its first step for `who`, if it has one.
    pub(crate) fn open_setup(&mut self, who: Who) {
        let steps = steps(who, self.settings.setup.seen);
        if steps.is_empty() {
            return;
        }
        self.prefs.open = false;
        self.performance_look_again();
        self.setup.open(steps, &self.settings);
    }

    /// Opens the setup's first step alone: where the music folder is.
    pub(crate) fn change_music_folder(&mut self) {
        if READY_FOR_PEOPLE && !self.rests_for_move() {
            self.prefs.open = false;
            self.setup.open(vec![Step::Root], &self.settings);
        }
    }

    /// Finds out what would move into the folder chosen, off the interface.
    fn check_files(&mut self, ctx: &Context) {
        let Some(open) = self.setup.view_mut() else {
            return;
        };
        if open.step() != Some(Step::Root) {
            return;
        }
        open.root.poll();
        let root = open.root.to_check().map(std::path::Path::to_path_buf);
        let looking = open.root.looking();
        if let Some(root) = root {
            let ask = Ask {
                places: self.setup.env.places.clone(),
                library: self.setup.env.library.clone(),
                settings: Box::new(self.settings.clone()),
                root: root.clone(),
                loaded: self
                    .decks
                    .iter()
                    .flat_map(DeckView::loaded_paths)
                    .map(std::path::Path::to_path_buf)
                    .collect(),
            };
            if let Some(open) = self.setup.view_mut() {
                open.root.checking(root, Check::start(ask));
            }
        }
        if looking {
            ctx.request_repaint_after(CHECK_PACE);
        }
    }

    /// The setup or the move of the files has the window to itself.
    pub(crate) fn full_page(&self) -> bool {
        self.setup.is_open() || !self.moving.is_idle()
    }

    /// Draws the open setup, instead of the decks, and does what was
    /// pressed.
    pub(crate) fn setup_frame(&mut self, ui: &mut Ui, state: &EngineState) {
        // The browser's work goes on behind it.
        self.prepare_browser(state);
        let (control, phone) = self.setup_sizes(ui.ctx());
        let test = self.setup_test(state);
        let Some(open) = self.setup.view() else {
            return;
        };
        let pressed = view::show(
            ui,
            &Show {
                env: &self.setup.env,
                open,
                flow: self.device_test.setup.flow(),
                test,
                control,
                phone,
            },
        );
        if let Some(action) = pressed {
            self.setup_pressed(action, ui.ctx(), state);
            ui.ctx().request_repaint();
        }
    }

    /// A control's least height, and whether this is a phone.
    pub(super) fn setup_sizes(&self, ctx: &Context) -> (f32, bool) {
        let phone = crate::phone::on(ctx);
        let touch = self.compact_hub().then(|| {
            if phone {
                crate::phone::metrics(ctx).row
            } else {
                crate::phone::TOUCH_TARGET
            }
        });
        (view::control_height(touch), phone)
    }

    fn setup_test(&self, state: &EngineState) -> Test {
        Test {
            refusal: device_test::may_start(&self.device_test_env(state))
                .err()
                .map(device_test::Refusal::message),
            secs: self.promised_secs(),
            stopped: self.device_test.stopped.map(device_test::Abort::text),
            result: self
                .device_test
                .tested
                .as_ref()
                .map(|(_, limits)| (limits.max_decks, limits.live_stems_decks)),
        }
    }

    pub(super) fn setup_pressed(&mut self, action: Action, ctx: &Context, state: &EngineState) {
        match action {
            Action::Back => self.with_setup(crate::setup::Open::back),
            Action::Skip => self.with_setup(|open| open.leave(Answer::Skipped)),
            Action::Continue => self.setup_continue(),
            Action::Choose(kind) => self.choose_place(kind),
            Action::Pick(kind) => self.pick_folder(kind),
            Action::MoveFiles(on) => self.with_setup(|open| open.root.move_files = on),
            Action::Want(model, true) => self.performance_want(model),
            Action::Want(model, false) => self.performance_skip(model),
            Action::Download => self.performance_download(ctx),
            Action::Test => self.performance_test(ctx, state),
            Action::Cancel => self.performance_cancel(),
            Action::Finish => self.finish_setup(),
        }
    }

    pub(super) fn with_setup(&mut self, change: impl FnOnce(&mut crate::setup::Open)) {
        if let Some(open) = self.setup.view_mut() {
            change(open);
        }
    }

    /// Continue keeps the step's answer. A models step with nothing on the
    /// device and nothing on its way was skipped.
    pub(super) fn setup_continue(&mut self) {
        let models = self.device_test.setup.flow().is_some_and(|f: &Flow| {
            f.downloading() || f.models().iter().any(|r| r.fetch == Fetch::Installed)
        });
        let Some(open) = self.setup.view_mut() else {
            return;
        };
        let answer = match open.step() {
            Some(Step::Root) => {
                // It is there from now on, or it is not chosen.
                if let Some(root) = open.root.chosen()
                    && let Err(e) = crate::storage::folders::prepare(root)
                {
                    crate::toast::error(format!("{}: {e}", root.display()));
                    return;
                }
                let next = open.root.saved_in(&self.settings);
                self.browser.set_collections(next.collections.clone());
                self.settings = next;
                Answer::Done
            }
            Some(Step::Models) if !models => Answer::Skipped,
            _ => Answer::Done,
        };
        open.leave(answer);
    }

    /// The setup was gone through: kept, so that it is not shown again.
    fn finish_setup(&mut self) {
        let Some(open) = self.setup.view() else {
            return;
        };
        let done = open
            .answers()
            .filter(|(_, answer)| *answer == Answer::Done)
            .map(|(step, _)| step);
        let mut setup = self.settings.setup.clone();
        setup.done.extend(done);
        setup.seen = VERSION;
        self.settings.setup = setup;
        self.setup.close();
        // Earlier versions open Preferences once while this is not set.
        self.device_test.store.offered = true;
        self.save_device_store();
        self.move_files_offered();
    }

    /// A place from the list. One that needs a folder asks for it at once,
    /// but for the one with the line that says what to pick.
    fn choose_place(&mut self, kind: RootKind) {
        self.with_setup(|open| open.root.kind = kind);
        let missing = self
            .setup
            .view()
            .is_some_and(|open| open.root.chosen().is_none());
        if kind == RootKind::Custom && missing {
            self.pick_folder(kind);
        }
    }

    fn pick_folder(&mut self, kind: RootKind) {
        self.dialog.open(self.setup.env.pick, move |app, folder| {
            app.with_setup(|open| open.root.picked(kind, folder));
        });
    }
}
