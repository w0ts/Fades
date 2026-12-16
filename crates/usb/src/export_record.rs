//! Our record of what an export put on the key: which tracks, from where, with what content
//! hash and timing nudge, so the next export can tell what changed.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::Progress;
use crate::existing::Existing;
use crate::manifest::{
    AUDIO_FIELD, HASH_FIELD, Manifest, OFFSET_FIELD, SOURCE_FIELD, audio_fingerprint, content_hash,
    offset_text, track_fingerprint, write_manifest,
};
use crate::pool::{reader_count, run_each};
use crate::track::DeviceTrack;

/// The content hashes taken, by source path and audio fingerprint.
pub(super) type Hashes = HashMap<(String, String), String>;

/// What this export put on the key, by track index.
pub(super) struct Written<'a> {
    pub on_device: &'a [usize],
    /// Their analysis files could not be written.
    pub unfinished: &'a BTreeSet<usize>,
    /// Their analysis files were written now, with `offset_ms`.
    pub analysed: &'a BTreeSet<usize>,
    pub offset_ms: f64,
    /// The content hashes known: the ones the key's record held before, those taken while
    /// copying and those read since, by source and audio fingerprint.
    pub hashes: Hashes,
}

/// The tracks going into the record whose content hash is not known yet, with their audio
/// fingerprint; each source once.
pub(super) fn hashes_to_read(
    tracks: &[DeviceTrack],
    on_device: &[usize],
    unfinished: &BTreeSet<usize>,
    known: &Hashes,
) -> Vec<(usize, String)> {
    let mut asked = BTreeSet::new();
    on_device
        .iter()
        .filter(|i| !unfinished.contains(i))
        .filter_map(|&i| {
            let source = tracks[i].source.to_string_lossy().into_owned();
            let audio = audio_fingerprint(&tracks[i].source);
            let key = (source, audio);
            (!known.contains_key(&key) && asked.insert(key.clone())).then_some((i, key.1))
        })
        .collect()
}

/// Reads the content hashes of `to_read` on a few threads, telling `progress`; once it says
/// stop, no more are read (the next export adds them).
pub(super) fn read_hashes(
    tracks: &[DeviceTrack],
    to_read: &[(usize, String)],
    hashes: &mut Hashes,
    progress: &mut dyn Progress,
) {
    if to_read.is_empty() {
        return;
    }
    let halt = AtomicBool::new(progress.should_stop());
    let none = Hashes::new();
    let work = |k: usize| {
        let (i, audio) = &to_read[k];
        content_hash(&none, &tracks[*i].source, audio)
    };
    let mut done = 0;
    run_each(
        to_read.len(),
        reader_count(to_read.len()),
        &halt,
        &work,
        &mut |k, hash| {
            let (i, audio) = &to_read[k];
            let source = &tracks[*i].source;
            done += 1;
            let name = source.file_name().unwrap_or_default().to_string_lossy();
            progress.recording(done, to_read.len(), &name);
            if progress.should_stop() {
                halt.store(true, Ordering::Relaxed);
            }
            if let Some(hash) = hash {
                hashes.insert((source.to_string_lossy().into_owned(), audio.clone()), hash);
            }
        },
    );
}

/// What the key now holds, so the next export can tell what changed. A track's offset is the
/// one its analysis files were written with: this export's for those it wrote, else what the
/// record already said. An offset of 0 is left out (an entry without one says 0). Each entry
/// also holds the file's content hash when it is known, a field the earlier app does not
/// write.
pub(super) fn record_what_is_on_the_key(
    dest: &Path,
    manifest: &Manifest,
    existing: &Existing,
    tracks: &[DeviceTrack],
    written: &Written,
) {
    let mut record: Manifest = manifest
        .iter()
        .filter(|(p, _)| existing.contains(p))
        .map(|(p, e)| (p.clone(), e.clone()))
        .collect();
    for &i in written.on_device {
        if written.unfinished.contains(&i) {
            continue;
        }
        let t = &tracks[i];
        let offset = if written.analysed.contains(&i) {
            (written.offset_ms.abs() > 0.0).then(|| offset_text(written.offset_ms))
        } else {
            manifest
                .get(&t.device_path)
                .and_then(|e| e.get(OFFSET_FIELD))
                .cloned()
        };
        let audio = audio_fingerprint(&t.source);
        let hash = written
            .hashes
            .get(&(t.source.to_string_lossy().into_owned(), audio.clone()))
            .cloned();
        let entry = [
            ("all", Some(track_fingerprint(t))),
            (AUDIO_FIELD, Some(audio)),
            (HASH_FIELD, hash),
            (OFFSET_FIELD, offset),
            (SOURCE_FIELD, Some(t.source.to_string_lossy().into_owned())),
        ]
        .into_iter()
        .filter_map(|(k, v)| Some((k.to_owned(), v?)))
        .collect();
        record.insert(t.device_path.clone(), entry);
    }
    write_manifest(dest, &record);
}
