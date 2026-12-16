//! The drive's analysis file for the app's Next (`fades_library::drive_analysis`): what
//! the library knows of each exported track, keyed by where the export put it, so the
//! app suggests the key's tracks when it is plugged in as a guest drive.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fades_library::drive_analysis::{self, Entry, TrackAnalysis};

use crate::track::DeviceTrack;

/// The library's analysis of the tracks to export, by their file in the library.
pub type Analyses = HashMap<PathBuf, TrackAnalysis>;

/// Where `track` went on the key at `dest`; `None` before the export placed it.
fn on_key(dest: &Path, track: &DeviceTrack) -> Option<PathBuf> {
    let rest = track.device_path.trim_start_matches('/');
    (!rest.is_empty()).then(|| dest.join(rest))
}

/// Writes the analysis of the `tracks` now on the key at `dest`, merged into what the
/// file there still truly describes; how many tracks it wrote. Nothing is written without
/// any analysis.
pub fn write(dest: &Path, tracks: &[DeviceTrack], analyses: &Analyses) -> Result<usize, String> {
    if analyses.is_empty() {
        return Ok(0);
    }
    let entries: Vec<Entry> = tracks
        .iter()
        .filter_map(|t| {
            let analysis = analyses.get(&t.source)?.clone();
            drive_analysis::entry_for(dest, &on_key(dest, t)?, analysis)
        })
        .collect();
    let written = entries.len();
    drive_analysis::write_merged(dest, entries)?;
    Ok(written)
}

#[cfg(test)]
#[path = "drive_file_tests.rs"]
mod tests;
