//! A Digitone II deck's snapshots through the Wishes daemon Fades runs
//! (`dn2d_link`): while it plays the box, dn2d holds the box's parameter
//! channel, so a copy or a load goes through dn2d's own recall, asked on a
//! connection of the job's own (dn2d lets every connection of Fades'
//! process in).
//!
//! The files stay Fades': a copy dn2d hands over (the project's inner
//! layer) is checked and saved as a `.fsnap`; a snapshot to load is read
//! from its `.fsnap`, checked, and its inner layer handed to dn2d in a file
//! of Fades' own in dn2d's folder. The box's bytes are the same on both
//! sides: nothing is converted.
//!
//! dn2d adds a word to every copy it hands out: the firmware the copy was
//! made on (`obclient::recall::Made`), which it reads before a load (a
//! stock box loads only a copy that says stock). Fades keeps the firmware
//! in the snapshot's description (`Meta::firmware`), its one record of it:
//! the word is taken off a copy before it is saved, so a `.fsnap` holds the
//! box's bytes only, as it always did, and is written anew from the
//! description into the file handed to dn2d (`hand_over`).
//!
//! What dn2d says (`News`) is turned into what the deck shows by pure
//! functions (`on_save`, `on_load`); `save` and `load` run them on the
//! job's thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use dn2d::recall::{Allow, News};
use dn2d::{Client, ClientEvent, ClientOptions};
use fades_dn2::recall::job::Stage;
use fades_dn2::recall::{Layout, Project, Trailers};
use fades_dn2::usb::BoxId;
use obclient::recall::{MADE_MAGIC, Made};

use super::snapshot_job::{Told, Work, copying_text, loaded_note, loading_text};
use crate::i18n::tr;
use crate::snapshots::fsnap::Meta;
use crate::snapshots::rules::saved_on_wishes;
use crate::snapshots::{LoadPlan, Store};

/// How long connecting to Fades' dn2d may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// How often the job looks whether it was asked to stop.
const STEP: Duration = Duration::from_millis(50);
/// The most a job waits for dn2d's last word (its own limits end a copy or
/// a load well before: a load's read-back is the longest, 30 s after it).
const LIMIT: Duration = Duration::from_secs(300);
/// The folder in dn2d's own where Fades hands it a snapshot to load.
const HAND_OVER: &str = "fades";
const LOAD_FILE: &str = "load.dn2r";

/// What Fades' dn2d may do with a box's project: what the User set for
/// Wishes when they set something ("off", "copy", "load"), else copies and
/// loads on every firmware, as the deck's snapshots always did (Wishes'
/// own default leaves a Wishes that cannot tell how a load ended alone;
/// Fades asks before every load).
pub fn recall_allow(set: Allow) -> Allow {
    match set {
        Allow::ByFirmware => Allow::CopyAndLoad,
        other => other,
    }
}

/// What one word of dn2d means for the job.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard<T> {
    /// Under way: what the deck shows.
    Busy(Work),
    Done(T),
    Failed(String),
}

/// Why nothing was done, for the words every job may hear.
fn refused(news: &News) -> String {
    match news {
        News::Failed(why) => why.clone(),
        News::Busy => tr("another copy or load of the box runs: try again in a moment").to_string(),
        News::Off => tr("copies and loads of the box are switched off in Wishes").to_string(),
        other => format!("{} ({other:?})", tr("unexpected answer")),
    }
}

/// A copy: the file dn2d wrote it to, once there.
pub fn on_save(news: News) -> Heard<PathBuf> {
    match news {
        News::Copying => {
            let (text, fraction) = copying_text(0, 0);
            Heard::Busy(Work::Busy { text, fraction })
        }
        News::Copied { file } => Heard::Done(file),
        other => Heard::Failed(refused(&other)),
    }
}

/// How a load ended.
#[derive(Debug, Clone, PartialEq)]
pub enum LoadEnd {
    /// The box holds the snapshot now; the note to show (`Idle`: none).
    Loaded(Work),
    /// The box kept its project; why.
    Kept(Work),
}

/// What the deck says after a load: nothing when it reads back as sent,
/// else what differs (dn2d says what did not arrive; other differences
/// are in its log).
fn loaded(same: bool, missing: Option<&str>) -> Work {
    match (same, missing) {
        (true, None) => loaded_note(None),
        (_, Some(missing)) => loaded_note(Some(missing)),
        (false, None) => loaded_note(Some(tr("the details are in the log"))),
    }
}

/// A load.
pub fn on_load(news: News) -> Heard<LoadEnd> {
    match news {
        News::Copying => Heard::Busy(Work::Busy {
            text: tr("Checking the box's own project first…").to_string(),
            fraction: None,
        }),
        News::Loading | News::Asking => Heard::Busy(Work::Busy {
            text: loading_text(Stage::Loading),
            fraction: None,
        }),
        News::Loaded { same, missing, .. } => {
            Heard::Done(LoadEnd::Loaded(loaded(same, missing.as_deref())))
        }
        News::Cancelled { .. } => Heard::Done(LoadEnd::Kept(Work::Note(
            tr("The box kept its own project (NO on the box).").to_string(),
        ))),
        News::AnotherProject => Heard::Done(LoadEnd::Kept(Work::Note(
            tr("The box went back to another project: nothing was loaded.").to_string(),
        ))),
        News::WouldCut => Heard::Failed(
            tr("the box does not say it takes back the Wishes data saved with the snapshot: nothing was loaded")
                .to_string(),
        ),
        other => Heard::Failed(refused(&other)),
    }
}

fn tell(to: &Sender<Told>, told: Told) {
    if to.send(told).is_err() {
        log::debug!("snapshot: the deck left before its job ended");
    }
}

/// The job's connection to Fades' dn2d in `dir`, and its news.
fn connect(dir: &Path) -> Result<(Client, Receiver<ClientEvent>), String> {
    let client = Client::connect(ClientOptions {
        dir: dir.to_path_buf(),
        name: super::dn2d_link::CLIENT_NAME.into(),
        spawn: None,
        connect_timeout: CONNECT_TIMEOUT,
        reconnect: false,
    })?;
    let events = client.take_events().ok_or("no news from dn2d")?;
    Ok((client, events))
}

/// Follows dn2d's news of this job through `step` until it ends; a stop
/// asks dn2d to stop it.
fn follow<T>(
    client: &Client,
    events: &Receiver<ClientEvent>,
    stop: &AtomicBool,
    to: &Sender<Told>,
    step: impl Fn(News) -> Heard<T>,
) -> Result<T, String> {
    let end = Instant::now() + LIMIT;
    loop {
        if stop.load(Ordering::Relaxed) {
            if let Err(e) = client.recall_cancel() {
                log::warn!("snapshot: dn2d was not asked to stop: {e}");
            }
            return Err("stopped".into());
        }
        if Instant::now() >= end {
            return Err("dn2d did not say how it ended".into());
        }
        let event = match events.recv_timeout(STEP) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err("the connection to dn2d ended".into());
            }
        };
        match event {
            ClientEvent::Recall { mine: true, news } => match step(news) {
                Heard::Busy(work) => tell(to, Told::Work(work)),
                Heard::Done(t) => return Ok(t),
                Heard::Failed(why) => return Err(why),
            },
            ClientEvent::Lost(why) => return Err(why),
            _ => {}
        }
    }
}

/// The firmware a snapshot was saved on, as dn2d's word says it.
pub fn made(meta: &Meta) -> Made {
    if saved_on_wishes(meta) {
        let version = (!meta.wishes_version.is_empty()).then(|| meta.wishes_version.clone());
        Made::Wishes { version }
    } else {
        Made::Stock
    }
}

/// What Fades hands dn2d to load: a snapshot's bytes (`data`), checked, with
/// the firmware word of its description (`meta`), in place of any word the
/// bytes carry (a snapshot saved before the word was taken off).
pub fn hand_over(meta: &Meta, data: Vec<u8>, layout: Layout) -> Result<Vec<u8>, String> {
    let project = Project::from_inner(data, layout)?.without(MADE_MAGIC);
    let theirs = obclient::recall::Project::from_inner(project.inner().to_vec())
        .map_err(|e| e.to_string())?;
    Ok(theirs.with_made(&made(meta)).inner().to_vec())
}

/// Copies the box's project through dn2d and saves it as `meta`'s
/// snapshot in `store`.
pub fn save(
    dir: &Path,
    meta: Meta,
    store: &Store,
    stop: &AtomicBool,
    to: &Sender<Told>,
) -> Result<(), String> {
    let (client, events) = connect(dir)?;
    client.recall_copy_for(None, false)?;
    let file = follow(&client, &events, stop, to, on_save)?;
    let data = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    // checked as every copy is; dn2d checked completeness and the way back.
    // Its firmware word goes: the description says the firmware.
    let project = Project::from_inner(data, Layout::DigitoneII)?.without(MADE_MAGIC);
    let meta = Meta {
        has_trailers: project.has_trailers(),
        project_name: project.name(),
        ..meta
    };
    let path = store.save(&meta, project.inner())?;
    log::info!("snapshot saved through dn2d: {}", path.display());
    tell(to, Told::Saved);
    tell(to, Told::Work(Work::Idle));
    Ok(())
}

/// Loads the snapshot at `path` onto the box through dn2d. dn2d may cut
/// the snapshot's Wishes data off only when Fades' question said so
/// (`plan`).
pub fn load(
    dir: &Path,
    id: &BoxId,
    path: &Path,
    plan: LoadPlan,
    stop: &AtomicBool,
    to: &Sender<Told>,
) -> Result<(), String> {
    let (meta, data) = Store::read(path)?;
    // checked whole before anything goes to dn2d
    let given = hand_over(&meta, data, Layout::of(id.usb_pid))?;
    let folder = dir.join(HAND_OVER);
    let file = dn2d::recall::write_file(&folder, LOAD_FILE, &given)?;
    let ended = (|| {
        let (client, events) = connect(dir)?;
        client.recall_load(&file, plan.trailers == Trailers::Cut)?;
        follow(&client, &events, stop, to, on_load)
    })();
    if let Err(e) = std::fs::remove_file(&file) {
        log::debug!("snapshot: {}: {e}", file.display());
    }
    let work = match ended? {
        LoadEnd::Loaded(note) => {
            tell(to, Told::Loaded(meta.name));
            note
        }
        LoadEnd::Kept(note) => note,
    };
    tell(to, Told::Work(work));
    Ok(())
}

#[cfg(test)]
#[path = "recall_dn2d_tests.rs"]
pub(crate) mod tests;
