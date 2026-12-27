//! A deck's snapshot work: saving the box's project as a snapshot, or
//! loading one onto it. The work runs on a thread of its own (it waits on
//! USB for seconds), never on the UI or audio thread; the deck shows how
//! far it is and how it ended, in plain words. A Digitone II's work goes
//! through the Wishes daemon that holds the box (`Via::Dn2d`,
//! `recall_dn2d`), every other box's over Fades' own USB job (`Via::Usb`).

use std::path::PathBuf;

#[cfg(any(target_os = "macos", windows, test))]
use fades_dn2::recall::job::Stage;
use fades_dn2::usb::BoxId;

#[cfg(any(target_os = "macos", windows, test))]
use crate::i18n::tr;
use crate::snapshots::fsnap::Meta;
use crate::snapshots::{Facts, LoadPlan, Store, rules};

/// What a deck's snapshot work shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Work {
    #[default]
    Idle,
    /// Under way: what, and how far (0..1) when known.
    Busy {
        text: String,
        fraction: Option<f32>,
    },
    /// It ended; something to say (a click on it clears it).
    #[cfg(any(target_os = "macos", windows, test))]
    Note(String),
    Trouble(String),
}

impl Work {
    pub fn busy(&self) -> bool {
        matches!(self, Self::Busy { .. })
    }
}

/// The work asked of a deck's box.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// Copy the project and save it as `meta.name` (the job adds what only
    /// the copy tells).
    Save { meta: Box<Meta>, store: Store },
    /// Load the snapshot at `path`.
    Load { path: PathBuf, plan: LoadPlan },
}

/// A new snapshot's description, before the copy: the box, what it runs,
/// when.
pub fn new_meta(name: &str, id: &BoxId, facts: &Facts, saved_at: u64) -> Meta {
    let build = facts.build.clone().unwrap_or_default();
    Meta {
        name: name.to_string(),
        device_type: rules::device_type(id),
        usb_pid: id.usb_pid,
        model: id.name.clone(),
        firmware: match (id.is_fm1(), facts.wishes) {
            (true, _) => "optimist",
            (_, true) => "wishes",
            _ => "stock",
        }
        .to_string(),
        os_version: build.os,
        wishes_version: build.version,
        build_label: build.label,
        takes_trailers: facts.takes_trailers(),
        saved_at,
        ..Meta::default()
    }
}

/// What the deck says while the project comes in.
#[cfg(any(target_os = "macos", windows, test))]
pub fn copying_text(bytes: usize, total: usize) -> (String, Option<f32>) {
    let fraction = (total > 0).then(|| (bytes as f32 / total as f32).clamp(0.0, 1.0));
    (tr("Reading the box's project…").to_string(), fraction)
}

/// What the deck says at each stage of a load.
#[cfg(any(target_os = "macos", windows, test))]
pub fn loading_text(stage: Stage) -> String {
    match stage {
        Stage::Opening => tr("Asking the box to take the project…"),
        Stage::Loading => tr("Loading the project (answer on the box if it asks)…"),
        Stage::ReadingBack => tr("Reading the project back…"),
    }
    .to_string()
}

/// How a load ended, for the deck. `differs`: what reads back otherwise
/// than sent. A load that went well says nothing (the deck's title shows
/// the snapshot); only differences are told.
#[cfg(any(target_os = "macos", windows, test))]
pub fn loaded_note(differs: Option<&str>) -> Work {
    match differs {
        None => Work::Idle,
        Some(d) => Work::Note(format!(
            "{} ({d}). {}",
            tr("Snapshot loaded, but the box reads it back with differences"),
            tr("The project is not saved on the box: save it there into a slot of your choice.")
        )),
    }
}

/// What a snapshot job tells the deck.
#[cfg(any(target_os = "macos", windows, test))]
#[derive(Debug, Clone, PartialEq)]
pub enum Told {
    Work(Work),
    /// A snapshot was saved: the library lists it.
    #[cfg(any(target_os = "macos", windows))]
    Saved,
    /// The snapshot of this name is now the box's project.
    Loaded(String),
}

/// Which way a job reaches the box.
#[cfg(any(target_os = "macos", windows))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Via {
    /// Fades' own job on the box's parameter channel (macOS only).
    #[cfg(target_os = "macos")]
    Usb,
    /// The recall of Fades' dn2d, in this folder, which holds the box.
    Dn2d(PathBuf),
}

#[cfg(any(target_os = "macos", windows))]
pub use run::Job;

#[cfg(any(target_os = "macos", windows))]
mod run {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};

    #[cfg(target_os = "macos")]
    use std::time::{SystemTime, UNIX_EPOCH};

    #[cfg(target_os = "macos")]
    use fades_dn2::recall::usb::{self, Loaded, Progress};
    #[cfg(target_os = "macos")]
    use fades_dn2::recall::{Layout, Project};
    use fades_dn2::usb::BoxId;

    use super::{Ask, Told, Via, Work};
    #[cfg(target_os = "macos")]
    use super::{copying_text, loaded_note, loading_text};
    use crate::dn2::recall_dn2d;
    use crate::i18n::tr;
    #[cfg(target_os = "macos")]
    use crate::snapshots::Store;
    #[cfg(target_os = "macos")]
    use crate::snapshots::fsnap::Meta;

    /// A running job; dropping it asks it to stop (a load already sent may
    /// still complete on the box).
    #[derive(Debug)]
    pub struct Job {
        stop: Arc<AtomicBool>,
        told: Receiver<Told>,
    }

    impl Drop for Job {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn tell(to: &Sender<Told>, told: Told) {
        if to.send(told).is_err() {
            log::debug!("snapshot: the deck left before its job ended");
        }
    }

    #[cfg(target_os = "macos")]
    fn progress(to: &Sender<Told>, p: Progress) {
        let work = match p {
            Progress::Copying { bytes, total } => {
                let (text, fraction) = copying_text(bytes, total);
                Work::Busy { text, fraction }
            }
            Progress::Checking => Work::Busy {
                text: tr("Checking the box's own project first…").to_string(),
                fraction: None,
            },
            Progress::Loading(stage) => Work::Busy {
                text: loading_text(stage),
                fraction: None,
            },
        };
        tell(to, Told::Work(work));
    }

    #[cfg(target_os = "macos")]
    fn save(
        id: &BoxId,
        meta: Meta,
        store: &Store,
        stop: &AtomicBool,
        to: &Sender<Told>,
    ) -> Result<(), String> {
        let project = usb::copy(id, stop, &mut |p| progress(to, p))?;
        if project.incomplete() {
            return Err("the box's firmware could not add its own data to the copy".into());
        }
        if let Some(why) = project.no_way_back() {
            return Err(why);
        }
        let meta = Meta {
            has_trailers: project.has_trailers(),
            project_name: project.name(),
            saved_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(meta.saved_at, |d| d.as_secs()),
            ..meta
        };
        let path = store.save(&meta, project.inner())?;
        log::info!("snapshot saved: {}", path.display());
        tell(to, Told::Saved);
        tell(to, Told::Work(Work::Idle));
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn load(
        id: &BoxId,
        path: &std::path::Path,
        plan: crate::snapshots::LoadPlan,
        stop: &AtomicBool,
        to: &Sender<Told>,
    ) -> Result<(), String> {
        let (meta, data) = Store::read(path)?;
        // checked whole before anything goes to the box
        let project = Project::from_inner(data, Layout::of(id.usb_pid))?;
        let end = usb::restore(id, project, plan.trailers, stop, &mut |p| progress(to, p))?;
        let work = match end {
            Loaded::Done { differs } => {
                tell(to, Told::Loaded(meta.name));
                loaded_note(differs.as_deref())
            }
            Loaded::Refused => {
                Work::Note(tr("The box kept its own project (NO on the box).").to_string())
            }
        };
        tell(to, Told::Work(work));
        Ok(())
    }

    impl Job {
        /// Starts `ask` on the box `id`, reached `via`.
        pub fn start(id: BoxId, ask: Ask, via: Via) -> Self {
            let stop = Arc::new(AtomicBool::new(false));
            let (to, told) = channel();
            let stopping = Arc::clone(&stop);
            let spawned = std::thread::Builder::new()
                .name("ob-snapshot".into())
                .spawn(move || {
                    let r = match (ask, via) {
                        #[cfg(target_os = "macos")]
                        (Ask::Save { meta, store }, Via::Usb) => {
                            save(&id, *meta, &store, &stopping, &to)
                        }
                        #[cfg(target_os = "macos")]
                        (Ask::Load { path, plan }, Via::Usb) => {
                            load(&id, &path, plan, &stopping, &to)
                        }
                        (Ask::Save { meta, store }, Via::Dn2d(dir)) => {
                            recall_dn2d::save(&dir, *meta, &store, &stopping, &to)
                        }
                        (Ask::Load { path, plan }, Via::Dn2d(dir)) => {
                            recall_dn2d::load(&dir, &id, &path, plan, &stopping, &to)
                        }
                    };
                    if let Err(e) = r {
                        log::warn!("snapshot on {}: {e}", id.name);
                        tell(&to, Told::Work(Work::Trouble(trouble_text(&e))));
                    }
                });
            if let Err(e) = spawned {
                log::warn!("snapshot: {e}");
            }
            Self { stop, told }
        }

        /// What the job told since the last look, and whether its thread
        /// is gone.
        pub fn told(&self) -> (Vec<Told>, bool) {
            let mut out = Vec::new();
            loop {
                match self.told.try_recv() {
                    Ok(t) => out.push(t),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return (out, false),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return (out, true),
                }
            }
        }
    }

    /// A job's failure in plain words, the reason after them.
    fn trouble_text(e: &str) -> String {
        format!("{} ({e})", tr("The snapshot did not work"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_snapshot_says_what_box_and_firmware_made_it() {
        let id = BoxId::digitone_ii();
        let facts = Facts {
            wishes: true,
            build: Some(fades_dn2::wishes::buildinfo::BuildInfo {
                os: "1.12".into(),
                capabilities: 0x8000,
                label: "rc".into(),
                version: "2.0".into(),
            }),
        };
        let m = new_meta("Set", &id, &facts, 7);
        assert_eq!(
            (
                m.device_type.as_str(),
                m.firmware.as_str(),
                m.os_version.as_str(),
                m.wishes_version.as_str()
            ),
            ("Digitone II", "wishes", "1.12", "2.0")
        );
        assert!(m.takes_trailers);
        let stock = new_meta("Set", &id, &Facts::default(), 7);
        assert_eq!(
            (stock.device_type.as_str(), stock.firmware.as_str()),
            ("Digitone II", "stock")
        );
        assert!(!stock.takes_trailers);
    }

    #[test]
    fn the_deck_says_how_far_and_how_it_ended() {
        assert_eq!(copying_text(50, 200).1, Some(0.25));
        assert_eq!(copying_text(0, 0).1, None, "the total is not known yet");
        assert!(loading_text(Stage::Loading).contains("answer on the box"));
        assert_eq!(loaded_note(None), Work::Idle, "a clean load says nothing");
        let Work::Note(odd) = loaded_note(Some("3 image bytes differ")) else {
            panic!()
        };
        assert!(odd.contains("3 image bytes differ") && odd.contains("not saved"));
        assert!(
            Work::Busy {
                text: String::new(),
                fraction: None
            }
            .busy()
        );
    }
}
