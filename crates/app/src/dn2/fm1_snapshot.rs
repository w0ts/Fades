//! An FM-1's snapshot work for its deck: what is asked becomes a transfer
//! over its port (`fm1_files`), and how that goes becomes what the deck
//! says and the library keeps. The project a load replaces is in the
//! library while the load runs, and stays there when the box lost it.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::fm1_files::{End, Transfer, Why};
use super::fm1_line::Fm1Line;
use super::snapshot_job::{Ask, Told, Work, copying_text};
use crate::i18n::tr;
use crate::snapshots::Store;
use crate::snapshots::fsnap::Meta;

/// The work under way.
#[derive(Debug)]
pub struct Fm1Snapshot {
    ask: Ask,
    /// The snapshot being loaded, as its file describes it.
    meta: Meta,
    /// The project the load replaces, in the library.
    before: Option<PathBuf>,
    /// What was said last, in whole percent.
    shown: Option<u32>,
    done: bool,
}

fn trouble(text: &str) -> Told {
    Told::Work(Work::Trouble(text.to_owned()))
}

/// The box left before the work was done.
pub fn gone() -> Told {
    trouble(tr("The box is gone: the snapshot work stopped."))
}

fn why_text(why: Why) -> &'static str {
    match why {
        Why::Silent => tr("The box does not answer: the snapshot did not work."),
        Why::Missing => tr("This box's firmware has no snapshots."),
        Why::NotNow => tr("The box cannot give its project now: stop its song and try again."),
        Why::Changing => tr("The project changed while it was read: try again."),
        Why::Refused => tr("The box refused the snapshot: it has no room for it."),
        Why::Unconfirmed => tr("The box did not confirm the load: look at it to see what is open."),
        Why::Broken => tr("The snapshot did not work."),
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The snapshots' folder of the one at `path`.
fn store_of(path: &Path) -> Option<Store> {
    path.parent().and_then(Path::parent).map(Store::at)
}

/// Keeps the open project as a snapshot beside the one at `path`.
fn keep(path: &Path, loading: &Meta, data: &[u8]) -> Result<PathBuf, String> {
    let meta = Meta {
        name: format!("{} {}", tr("Before"), loading.name),
        saved_at: now(),
        ..loading.clone()
    };
    store_of(path)
        .ok_or("no snapshots folder")?
        .save(&meta, data)
}

impl Fm1Snapshot {
    /// Starts `ask` on `line`; else what to tell the deck.
    pub fn start(ask: Ask, line: &mut Fm1Line) -> Result<Self, Told> {
        let (meta, transfer) = match &ask {
            Ask::Save { meta, .. } => ((**meta).clone(), Transfer::snapshot()),
            Ask::Load { path, .. } => {
                let (meta, data) = Store::read(path).map_err(|e| {
                    log::warn!("snapshot {}: {e}", path.display());
                    trouble(tr("The snapshot cannot be read."))
                })?;
                (meta, Transfer::recall(data))
            }
        };
        line.start(transfer);
        Ok(Self {
            ask,
            meta,
            before: None,
            shown: None,
            done: false,
        })
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    /// What there is to tell; `line`: the box's port, none once it left.
    pub fn step(&mut self, line: Option<&mut Fm1Line>) -> Vec<Told> {
        let Some((line, fraction)) =
            line.and_then(|l| l.transfer().map(Transfer::fraction).map(|f| (l, f)))
        else {
            self.done = true;
            return self.left();
        };
        if let Some(open) = line.take_open()
            && let Err(told) = self.keep_open(&open)
        {
            line.cancel();
            self.done = true;
            return vec![told];
        }
        match line.take_end() {
            Some(end) => {
                self.done = true;
                self.ended(end)
            }
            None => self.progress(fraction).into_iter().collect(),
        }
    }

    /// The project a load is about to replace goes into the library; the
    /// load waits for it.
    fn keep_open(&mut self, open: &[u8]) -> Result<(), Told> {
        let Ask::Load { path, .. } = &self.ask else {
            return Ok(());
        };
        let kept = keep(path, &self.meta, open).map_err(|e| {
            log::warn!("FM-1: its open project cannot be kept: {e}");
            trouble(tr(
                "The project on the box could not be kept first: nothing was loaded.",
            ))
        })?;
        self.before = Some(kept);
        Ok(())
    }

    /// The box left in the middle: a project that was open stays in the
    /// library.
    fn left(&mut self) -> Vec<Told> {
        match self.before.take() {
            None => vec![gone()],
            Some(_) => vec![
                Told::Saved,
                trouble(&format!(
                    "{} {}",
                    tr("The box is gone: the snapshot work stopped."),
                    tr("The project that was open is in the library as a snapshot.")
                )),
            ],
        }
    }

    /// The box still has its project, or took the new one: the copy goes.
    fn drop_before(&mut self) {
        let Some(copy) = self.before.take() else {
            return;
        };
        if let Err(e) = store_of(&copy).map_or(Ok(()), |s| s.delete(&copy)) {
            log::warn!("FM-1: {}: {e}", copy.display());
        }
    }

    fn progress(&mut self, fraction: Option<f32>) -> Option<Told> {
        let percent = fraction.map(|f| (f * 100.0) as u32);
        if percent.is_none() || percent == self.shown {
            return None;
        }
        self.shown = percent;
        let text = match &self.ask {
            Ask::Save { .. } => copying_text(0, 0).0,
            Ask::Load { .. } => tr("Loading the snapshot…").to_owned(),
        };
        Some(Told::Work(Work::Busy { text, fraction }))
    }

    fn ended(&mut self, end: End) -> Vec<Told> {
        let lost = matches!(end, End::Failed { lost: true, .. });
        if !lost {
            self.drop_before();
        }
        match (&self.ask, end) {
            (Ask::Save { store, .. }, End::Read(data)) => {
                let meta = Meta {
                    saved_at: now(),
                    ..self.meta.clone()
                };
                match store.save(&meta, &data) {
                    Ok(path) => {
                        log::info!("FM-1 snapshot saved: {}", path.display());
                        vec![Told::Saved, Told::Work(Work::Idle)]
                    }
                    Err(e) => {
                        log::warn!("FM-1 snapshot: {e}");
                        vec![trouble(tr("The snapshot cannot be saved."))]
                    }
                }
            }
            (Ask::Load { .. }, End::Written) => {
                vec![Told::Loaded(self.meta.name.clone()), Told::Work(Work::Idle)]
            }
            (_, End::Failed { why, .. }) if lost && self.before.is_some() => vec![
                Told::Saved,
                trouble(&format!(
                    "{} {}",
                    why_text(why),
                    tr("The project that was open is in the library as a snapshot.")
                )),
            ],
            (_, End::Failed { why, .. }) => vec![trouble(why_text(why))],
            (_, End::Read(_) | End::Written) => vec![trouble(why_text(Why::Broken))],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshots::LoadPlan;

    fn work(ask: Ask) -> Fm1Snapshot {
        Fm1Snapshot {
            ask,
            meta: Meta {
                name: "Set".into(),
                device_type: "FM-1".into(),
                ..Meta::default()
            },
            before: None,
            shown: None,
            done: false,
        }
    }

    fn load(path: PathBuf) -> Fm1Snapshot {
        work(Ask::Load {
            path,
            plan: LoadPlan {
                trailers: fades_dn2::recall::Trailers::Cut,
                drops_firmware_data: false,
            },
        })
    }

    #[test]
    fn a_saved_project_is_in_the_library_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        let mut save = work(Ask::Save {
            meta: Box::default(),
            store: store.clone(),
        });
        let told = save.ended(End::Read(b"open project".to_vec()));
        assert_eq!(told, [Told::Saved, Told::Work(Work::Idle)]);
        let entries = store.list();
        assert_eq!(entries.len(), 1);
        assert_eq!(Store::read(&entries[0].path).unwrap().1, b"open project");
    }

    #[test]
    fn a_loaded_snapshot_names_the_deck_and_says_how_far_it_is() {
        let mut l = load(PathBuf::from("x/FM-1/Set.fsnap"));
        assert_eq!(l.progress(None), None);
        assert!(matches!(
            l.progress(Some(0.5)),
            Some(Told::Work(Work::Busy {
                fraction: Some(_),
                ..
            }))
        ));
        assert_eq!(l.progress(Some(0.501)), None, "said once a percent");
        assert_eq!(l.ended(End::Written)[0], Told::Loaded("Set".into()));
    }

    #[test]
    fn the_project_a_load_replaces_stays_in_the_library_only_when_lost() {
        let dir = tempfile::tempdir().unwrap();
        let library = Store::at(dir.path());
        let failed = |lost| End::Failed {
            why: Why::Refused,
            lost,
        };
        for (end, stays) in [
            (End::Written, false),
            (failed(false), false),
            (failed(true), true),
        ] {
            let mut l = load(dir.path().join("FM-1").join("Set.fsnap"));
            l.keep_open(b"mine").unwrap();
            let entries = library.list();
            assert_eq!(entries[0].name, "Before Set", "while the load runs");
            assert_eq!(Store::read(&entries[0].path).unwrap().1, b"mine");
            let told = l.ended(end);
            assert_eq!(library.list().len(), usize::from(stays));
            assert_eq!(told[0] == Told::Saved, stays);
        }
    }

    #[test]
    fn a_box_that_leaves_during_a_load_leaves_its_project_in_the_library() {
        let dir = tempfile::tempdir().unwrap();
        let mut l = load(dir.path().join("FM-1").join("Set.fsnap"));
        l.keep_open(b"mine").unwrap();
        assert_eq!(l.step(None)[0], Told::Saved);
        assert_eq!(Store::at(dir.path()).list().len(), 1);
    }

    #[test]
    fn nothing_is_loaded_when_the_open_project_cannot_be_kept() {
        let mut l = load(PathBuf::from("Set.fsnap"));
        assert!(l.keep_open(b"mine").is_err());
        assert_eq!(l.before, None);
    }

    #[test]
    fn work_whose_box_left_says_so() {
        let mut l = load(PathBuf::from("x"));
        assert_eq!(l.step(None), [gone()]);
        assert!(l.is_done());
    }
}
