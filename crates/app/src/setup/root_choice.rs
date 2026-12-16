//! The answer to "where does Fades keep your music": the kind of place, the
//! folder picked for it, and whether the files there are now move along.

use std::path::{Path, PathBuf};

use crate::prefs::Settings;
use crate::storage::folders::with_root;
use crate::storage::move_check::{Check, Checked};
use crate::storage::root::{MoveState, RootKind};

#[derive(Debug)]
pub(crate) struct RootChoice {
    pub kind: RootKind,
    /// Fades' own place.
    own: PathBuf,
    /// The folders picked for the two other kinds.
    device_music: Option<PathBuf>,
    custom: Option<PathBuf>,
    pub move_files: bool,
    /// What would move, and the folder it was found out for.
    check: Option<(PathBuf, Check)>,
}

impl RootChoice {
    /// What the settings say now, or Fades' own place (`own`).
    pub fn new(own: &Path, settings: &Settings) -> Self {
        let mut choice = Self {
            kind: RootKind::InFades,
            own: own.to_path_buf(),
            device_music: None,
            custom: None,
            move_files: settings.storage_move != MoveState::Declined,
            check: None,
        };
        if let Some(root) = &settings.storage_root {
            choice.picked(settings.storage_root_kind, root.clone());
        }
        choice
    }

    /// A folder was picked for `kind`, which is the choice from then on.
    pub fn picked(&mut self, kind: RootKind, folder: PathBuf) {
        self.kind = kind;
        match kind {
            RootKind::InFades => {}
            RootKind::DeviceMusic => self.device_music = Some(folder),
            RootKind::Custom => self.custom = Some(folder),
        }
    }

    /// The folder of `kind`; `None` until one was picked.
    pub fn folder(&self, kind: RootKind) -> Option<&Path> {
        match kind {
            RootKind::InFades => Some(&self.own),
            RootKind::DeviceMusic => self.device_music.as_deref(),
            RootKind::Custom => self.custom.as_deref(),
        }
    }

    /// The folder chosen.
    pub fn chosen(&self) -> Option<&Path> {
        self.folder(self.kind)
    }

    /// The folder to find out about: chosen, and not looked at yet.
    pub fn to_check(&self) -> Option<&Path> {
        self.chosen()
            .filter(|c| self.check.as_ref().is_none_or(|(root, _)| root != c))
    }

    pub fn checking(&mut self, root: PathBuf, check: Check) {
        self.check = Some((root, check));
    }

    pub fn poll(&mut self) {
        if let Some((_, check)) = &mut self.check {
            check.poll();
        }
    }

    fn check(&self) -> Option<&Check> {
        self.check
            .as_ref()
            .filter(|(root, _)| Some(root.as_path()) == self.chosen())
            .map(|(_, check)| check)
    }

    /// What was found out about the folder chosen.
    pub fn checked(&self) -> Option<&Checked> {
        self.check().and_then(Check::done)
    }

    /// The files are still being looked at.
    pub fn looking(&self) -> bool {
        matches!(self.check(), Some(Check::Looking(_))) || self.to_check().is_some()
    }

    /// Some files can move, and there is room for them.
    pub fn can_move(&self) -> bool {
        self.checked()
            .is_some_and(|c| c.plan.total().files > 0 && c.plan.short_of(c.free).is_none())
    }

    /// The settings with this answer in them. Nothing is said about moving
    /// when there is nothing to move.
    pub fn saved_in(&self, settings: &Settings) -> Settings {
        let Some(root) = self.chosen() else {
            return settings.clone();
        };
        let next = with_root(settings, root, self.kind);
        let found = self
            .checked()
            .is_some_and(|c| c.plan.total().files + c.plan.later.len() > 0);
        let storage_move = match (found, self.can_move() && self.move_files) {
            (false, _) => next.storage_move.clone(),
            (true, true) => MoveState::Offered,
            (true, false) => MoveState::Declined,
        };
        Settings {
            storage_move,
            ..next
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::move_plan::{Group, Move, Plan};

    /// `choice` with one file to move found, `free` bytes there.
    fn with_a_file(mut choice: RootChoice, free: u64) -> RootChoice {
        let plan = Plan {
            moves: vec![Move {
                from: PathBuf::from("/a"),
                to: PathBuf::from("/b"),
                bytes: 10,
                group: Group::Music,
                ..Move::default()
            }],
            copied: 10,
            ..Plan::default()
        };
        let root = choice.chosen().expect("chosen").to_path_buf();
        let free = Some(free);
        choice.checking(root, Check::Done(Checked { plan, free }));
        choice
    }

    fn fresh() -> RootChoice {
        RootChoice::new(Path::new("/own"), &Settings::default())
    }

    #[test]
    fn it_starts_on_fades_own_place_or_what_was_chosen_before() {
        assert_eq!(fresh().chosen(), Some(Path::new("/own")));
        let before = Settings {
            storage_root: Some(PathBuf::from("/usb")),
            storage_root_kind: RootKind::Custom,
            storage_move: MoveState::Declined,
            ..Settings::default()
        };
        let again = RootChoice::new(Path::new("/own"), &before);
        assert_eq!(
            (again.kind, again.chosen(), again.move_files),
            (RootKind::Custom, Some(Path::new("/usb")), false)
        );
    }

    #[test]
    fn a_place_without_a_folder_is_no_answer() {
        let mut choice = fresh();
        choice.kind = RootKind::Custom;
        assert_eq!((choice.chosen(), choice.looking()), (None, false));
        let saved = choice.saved_in(&Settings::default());
        assert_eq!(saved, Settings::default());
        choice.picked(RootKind::Custom, PathBuf::from("/usb"));
        assert_eq!(choice.chosen(), Some(Path::new("/usb")));
    }

    #[test]
    fn another_folder_is_looked_at_anew() {
        let mut choice = with_a_file(fresh(), 100);
        assert!(choice.to_check().is_none() && choice.can_move());
        choice.picked(RootKind::Custom, PathBuf::from("/usb"));
        assert_eq!(choice.to_check(), Some(Path::new("/usb")));
        assert!(choice.looking() && !choice.can_move());
        choice.kind = RootKind::InFades;
        assert!(choice.can_move(), "known already");
    }

    #[test]
    fn the_move_is_asked_for_only_when_it_can_be_made() {
        let state = |choice: &RootChoice| choice.saved_in(&Settings::default()).storage_move;
        assert_eq!(state(&fresh()), MoveState::Never, "nothing found yet");
        assert_eq!(state(&with_a_file(fresh(), 100)), MoveState::Offered);
        assert_eq!(state(&with_a_file(fresh(), 9)), MoveState::Declined, "full");
        let mut unticked = with_a_file(fresh(), 100);
        unticked.move_files = false;
        assert_eq!(state(&unticked), MoveState::Declined);
    }
}
