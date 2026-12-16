//! Gets a move ready, off the interface: looks at the files again, copies
//! the library and the settings, and writes the log. No file of the person
//! moves here.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fades_library::Library;

use super::move_check::{Ask, Checked, look};
use super::move_folders::{Planned, both, kept_apart, own_marks, steps};
use super::move_log::{self, Head, Step};
use crate::collections::Collections;
use crate::i18n::tr;
use crate::prefs::Settings;

/// What a move is made from.
#[derive(Debug, Clone)]
pub(crate) struct Order {
    pub ask: Ask,
    /// Where the log and the copies are kept.
    pub logs: PathBuf,
}

/// A move written down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ready {
    pub log: PathBuf,
    /// The collections while it runs: with the old and the new folders.
    pub collections: Collections,
    pub steps: usize,
    /// The tracks that stay, for moving would change which collections they
    /// are in.
    pub stay: Vec<PathBuf>,
}

/// Gets the move of `order` ready. `None`: there is nothing to move.
pub(crate) fn begin(order: &Order) -> Result<Option<Ready>, String> {
    let ask = &order.ask;
    let (checked, sources, files) = look(ask);
    let Checked { plan, free } = checked;
    if plan.short_of(free).is_some() {
        return Err(tr("There is not enough room for the files.").to_owned());
    }
    let (first, odd) = steps(&plan.moves);
    let (later, more) = steps(&plan.later);
    let all: Vec<Planned> = first.into_iter().chain(later).collect();
    let collections = &ask.settings.collections;
    let (steps, shifts, mut stay) = kept_apart(collections, all, &files);
    stay.extend(odd.into_iter().chain(more));
    if steps.is_empty() {
        return Ok(None);
    }
    super::folders::prepare(&ask.root).map_err(|e| format!("{}: {e}", ask.root.display()))?;
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let library_copy = copy_library(ask.library.as_deref(), &order.logs)?;
    let settings_copy = order.logs.join(format!("settings-{at}.json"));
    write_settings(&ask.settings, &settings_copy)
        .map_err(|e| format!("{} {e}", tr("The settings could not be copied:")))?;
    let marks = own_marks(collections, &sources);
    let next = both(collections, &shifts)
        .with_marks(|c| c.receive.clone().filter(|_| !marks.contains_key(&c.id)));
    let head = Head {
        at,
        root: ask.root.clone(),
        folders: shifts,
        marks,
        library_copy,
        settings_copy,
        ..Head::default()
    };
    let steps: Vec<Step> = steps.into_iter().map(|p| p.step).collect();
    let log = move_log::file_in(&order.logs, at);
    move_log::write(&log, head, &steps)
        .map_err(|e| format!("{} {e}", tr("The move could not be written down:")))?;
    Ok(Some(Ready {
        log,
        collections: next,
        steps: steps.len(),
        stay,
    }))
}

fn copy_library(library: Option<&Path>, copies: &Path) -> Result<PathBuf, String> {
    let failed = |e: &dyn std::fmt::Display| format!("{} {e}", tr("The backup could not be made:"));
    let Some(library) = library.filter(|f| f.is_file()) else {
        return Ok(PathBuf::new());
    };
    let mut lib = Library::open(library).map_err(|e| failed(&e))?;
    fades_syncdata::importer::write_backup(lib.sync_connection(), copies, "move", "Fades")
        .map_err(|e| failed(&e))
}

fn write_settings(settings: &Settings, to: &Path) -> std::io::Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = settings.to_json().map_err(std::io::Error::other)?;
    let mut file = std::fs::File::create(to)?;
    std::io::Write::write_all(&mut file, text.as_bytes())?;
    file.sync_all()
}

/// The collections once the files of `log` are moved, or put `back`: the
/// folders left empty are listed no more.
pub(crate) fn emptied(log: &move_log::MoveLog, back: bool, lib: &Library) -> Vec<PathBuf> {
    let steps = &log.steps;
    let (shifts, own): (Vec<_>, BTreeSet<&Path>) = if back {
        let added = log.head.folders.iter().filter(|s| s.added);
        (
            added
                .map(|s| move_log::Shift {
                    old: s.new.clone(),
                    new: s.old.clone(),
                    added: false,
                })
                .collect(),
            steps.iter().map(|s| s.base.as_path()).collect(),
        )
    } else {
        (
            log.head.folders.clone(),
            steps.iter().map(|s| s.source.as_path()).collect(),
        )
    };
    super::move_folders::over(&shifts, &own, |folder| {
        let rows = lib.tracks_under_folder(&folder.to_string_lossy());
        rows.is_ok_and(|r| r.is_empty()) && super::move_check::holds_nothing(folder)
    })
}
