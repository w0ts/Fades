//! Making one backup, off the screen's thread: a consistent copy of the
//! library, the settings files, the zip written, read back and checked,
//! renamed into place, and then the retention.

use std::collections::BTreeMap;
use std::path::PathBuf;

use fades_library::Library;
use fades_library::backup::{
    BackupBuilder, Day, LIBRARY_ENTRY, Listed, Meta, Pruned, apply_retention, before_restore_label,
    device_label,
};

use super::files;

/// Everything a backup needs, gathered on the screen's thread.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    /// The live library file (this job opens a connection of its own).
    pub library: PathBuf,
    /// The app's data folder, for the settings files.
    pub data_dir: PathBuf,
    /// A folder of our own for the library copy while it is made.
    pub work_dir: PathBuf,
    /// Where the zip files go.
    pub folder: PathBuf,
    pub device_id: String,
    pub device_name: String,
    pub waveforms: bool,
    /// Now, in seconds since the epoch, and today's local calendar day.
    pub now_unix: u64,
    pub today: Day,
    /// The copy made before a restore: a name of its own, and nothing older
    /// is removed.
    pub before_restore: bool,
}

/// What a finished backup did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Made {
    pub listed: Listed,
    pub pruned: Pruned,
    /// Settings things left out, and why.
    pub skipped: Vec<String>,
}

fn plain(e: &impl std::fmt::Display) -> String {
    e.to_string()
}

/// Makes the backup. Errors are in plain words.
pub(crate) fn run(job: &Job) -> Result<Made, String> {
    let lib = Library::open(&job.library)
        .map_err(|e| format!("The library cannot be opened: {}", plain(&e)))?;
    std::fs::create_dir_all(&job.work_dir).map_err(|e| {
        format!(
            "There is no room to work in {}: {e}",
            job.work_dir.display()
        )
    })?;
    let copy = job
        .work_dir
        .join(format!("library-{}.sqlite", std::process::id()));
    let result = make(job, &lib, &copy);
    fades_library::backup::remove_library_files(&copy);
    result
}

fn make(job: &Job, lib: &Library, copy: &std::path::Path) -> Result<Made, String> {
    let counts = lib
        .backup_copy(copy, job.waveforms)
        .map_err(|e| format!("The library could not be copied: {e}"))?;
    let mut label = device_label(&job.device_name, &job.device_id);
    if job.before_restore {
        label = before_restore_label(&label, job.now_unix);
    }
    let mut builder = BackupBuilder::create(&job.folder, &label, job.today).map_err(|e| {
        format!(
            "The backup cannot be written in {}: {e}",
            job.folder.display()
        )
    })?;
    builder
        .add_file(LIBRARY_ENTRY, copy)
        .map_err(|e| format!("The library could not be added: {e}"))?;
    let gathered = files::gather(&job.data_dir);
    let mut skipped = gathered.skipped;
    let mut added = 0u64;
    for (name, path) in &gathered.entries {
        match builder.add_file(name, path) {
            Ok(()) => added += 1,
            Err(e) => skipped.push(format!("{name}: {e}")),
        }
    }
    let meta = Meta {
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        device_id: job.device_id.clone(),
        device_name: job.device_name.clone(),
        created_unix: job.now_unix,
        waveforms: job.waveforms,
        counts: BTreeMap::from([
            ("tracks".to_owned(), counts.tracks),
            ("cues".to_owned(), counts.cues),
            ("playlists".to_owned(), counts.playlists),
            ("history_sessions".to_owned(), counts.history_sessions),
            ("sample_sets".to_owned(), counts.sample_sets),
            ("settings_files".to_owned(), added),
        ]),
    };
    let listed = builder
        .finish(meta)
        .map_err(|e| format!("The backup could not be written or did not verify: {e}"))?;
    // Only now, with the new file verified, do older ones go.
    let pruned = if job.before_restore {
        Pruned::default()
    } else {
        apply_retention(&job.folder, job.today, Some(&listed.path))
    };
    Ok(Made {
        listed,
        pruned,
        skipped,
    })
}
