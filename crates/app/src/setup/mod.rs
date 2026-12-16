//! The setup: a view of its own over the whole window that asks where Fades
//! keeps its files, downloads the models and starts the performance test.
//! What it remembers and which steps it shows is in `steps`, the answers to
//! the first one in `root_choice`; the rest here is what the open setup
//! holds. The views draw and say what was pressed (`Action`); the app acts
//! on it (`app/setup.rs`).

mod done_view;
mod models_view;
pub(crate) mod move_view;
pub(crate) mod root_choice;
mod steps;
mod storage_view;
mod test_view;
pub(crate) mod view;

use std::collections::BTreeMap;
use std::path::PathBuf;

pub use steps::SetupState;
pub(crate) use steps::{Step, VERSION, Who, steps};

use crate::device_test::performance::catalog;
use crate::device_test::performance::flow::{Model, ModelRow};
use crate::folder_choices::IOS;
use crate::prefs::Settings;
use crate::storage::move_plan::Places;
use crate::storage::root::RootKind;
use root_choice::RootChoice;

/// Whether people get to see the setup, at launch and from the Preferences,
/// and whether a move of their files may start. Only the tests do until it
/// was tried on a copy of a real library (`storage::move_rehearsal`).
pub(crate) const READY_FOR_PEOPLE: bool = cfg!(test);

/// What the setup knows of the device. The app's own, or a test's.
#[derive(Debug, Clone)]
pub(crate) struct Env {
    /// An iPhone or iPad: its own places to choose from.
    pub ios: bool,
    /// The person's home folder, left out of the paths shown.
    pub home: PathBuf,
    /// Where Fades keeps its files when nothing is chosen.
    pub root: PathBuf,
    pub places: Places,
    pub library: Option<PathBuf>,
    /// Where the log of a move and the copies made before it are kept.
    pub logs: PathBuf,
    /// The models to offer, as they are on the disk now.
    pub models: fn() -> Vec<ModelRow>,
    /// The system's folder picker.
    pub pick: fn() -> Option<PathBuf>,
}

impl Env {
    fn system() -> Self {
        use crate::dirs;
        let root = crate::received::destination::default_root();
        #[cfg(not(target_os = "ios"))]
        let homes = vec![root.clone(), dirs::music(), dirs::earlier_music()];
        #[cfg(target_os = "ios")]
        let homes = vec![root.clone(), dirs::music()];
        Self {
            ios: IOS,
            home: dirs::home(),
            root,
            places: Places {
                homes,
                imports: crate::storage::imports_dir(),
                imports_are_copies: IOS,
                stay: !IOS,
            },
            library: Some(crate::browser::library_path()),
            logs: dirs::data().join("music-move"),
            models: catalog::setup_rows,
            pick: || crate::native_dialog::FileDialog::new().pick_folder(),
        }
    }

    /// For tests: nothing of this machine.
    fn offline() -> Self {
        let root = std::env::temp_dir().join("fades-offline-setup");
        Self {
            ios: false,
            home: root.clone(),
            places: Places {
                homes: vec![root.clone()],
                imports: root.join("Imported"),
                imports_are_copies: false,
                stay: false,
            },
            root: root.clone(),
            library: None,
            logs: root.join("music-move"),
            models: Vec::new,
            pick: || None,
        }
    }
}

/// The setup in the app: closed, or open on a page.
#[derive(Debug)]
pub(crate) struct Setup {
    pub env: Env,
    /// The app just started, for the first time here or not: whether the
    /// setup opens is still to be decided.
    pub launched: Option<bool>,
    open: Option<Open>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            env: Env::offline(),
            launched: None,
            open: None,
        }
    }
}

impl Setup {
    /// The app's own setup, at its start.
    pub fn at_launch(first_run: bool) -> Self {
        Self {
            env: Env::system(),
            launched: Some(first_run),
            open: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn open(&mut self, steps: Vec<Step>, settings: &Settings) {
        self.open = Some(Open {
            steps,
            at: 0,
            root: RootChoice::new(&self.env.root, settings),
            answers: BTreeMap::new(),
        });
    }

    pub fn close(&mut self) {
        self.open = None;
    }

    pub fn view(&self) -> Option<&Open> {
        self.open.as_ref()
    }

    pub fn view_mut(&mut self) -> Option<&mut Open> {
        self.open.as_mut()
    }
}

/// How a step was left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Done,
    Skipped,
}

/// The open setup.
#[derive(Debug)]
pub(crate) struct Open {
    steps: Vec<Step>,
    /// The step shown; past the last one, the summary.
    at: usize,
    pub root: RootChoice,
    answers: BTreeMap<Step, Answer>,
}

impl Open {
    /// The step shown; `None` on the summary.
    pub fn step(&self) -> Option<Step> {
        self.steps.get(self.at).copied()
    }

    /// The steps gone through, each with how it was left.
    pub fn answers(&self) -> impl Iterator<Item = (Step, Answer)> + '_ {
        self.steps
            .iter()
            .filter_map(|s| self.answers.get(s).map(|a| (*s, *a)))
    }

    /// Which step this is of how many, from 1.
    fn place(&self) -> (usize, usize) {
        ((self.at + 1).min(self.steps.len()), self.steps.len())
    }

    fn can_go_back(&self) -> bool {
        self.at > 0
    }

    pub fn back(&mut self) {
        self.at = self.at.saturating_sub(1);
    }

    /// Leaves the step shown with `answer`, for the next one.
    pub fn leave(&mut self, answer: Answer) {
        if let Some(step) = self.step() {
            self.answers.insert(step, answer);
            self.at += 1;
        }
    }
}

/// What was pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Back,
    Skip,
    Continue,
    /// A place for the files, from the list.
    Choose(RootKind),
    /// The folder for this kind of place, in the system's picker.
    Pick(RootKind),
    MoveFiles(bool),
    Want(Model, bool),
    Download,
    Test,
    Cancel,
    /// The last button: Fades opens.
    Finish,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_left_in_order_and_can_be_gone_back_to() {
        let mut setup = Setup::default();
        setup.open(vec![Step::Root, Step::Test], &Settings::default());
        let open = setup.view_mut().expect("open");
        assert_eq!((open.step(), open.place()), (Some(Step::Root), (1, 2)));
        assert!(!open.can_go_back());
        open.leave(Answer::Skipped);
        assert_eq!((open.step(), open.place()), (Some(Step::Test), (2, 2)));
        open.back();
        open.leave(Answer::Done);
        open.leave(Answer::Skipped);
        assert_eq!((open.step(), open.place()), (None, (2, 2)), "the summary");
        assert_eq!(
            open.answers().collect::<Vec<_>>(),
            [(Step::Root, Answer::Done), (Step::Test, Answer::Skipped)],
            "the last answer counts"
        );
        open.leave(Answer::Done);
        assert_eq!(open.step(), None);
        open.back();
        assert_eq!(open.step(), Some(Step::Test));
    }
}
