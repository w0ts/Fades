//! The whole export: the audio first, then each
//! track's analysis files and the covers, then the database, so a database only points at
//! what exists;
//! then the `OneLibrary` twin, our record and the player-settings files.
//!
//! Merging ("Add to what's there") rebuilds the database from the blank too, carrying over
//! what this export does not mention; a track nothing changed about is not written again.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::anlz;
use crate::anlz_path::anlz_dir;
use crate::artwork::{Artwork, Listed, place_covers};
use crate::covers::CopiedFiles;
use crate::existing::{Existing, read_existing};
use crate::m3u::{PlaylistKey, Playlists};
use crate::manifest::{Change, DB_DIR, Manifest, decide_changes, read_manifest, recorded_hashes};
use crate::names::conforms;
use crate::pdb::edit::{Editor, TrackFields};
use crate::pdb::pages::fix_row_counts;
use crate::plan::{Source, device_path, plan_for, run_export, strip_macos_metadata};
use crate::track::DeviceTrack;
use crate::{Result, format_error, onelibrary, settings_files};

#[path = "export_record.rs"]
mod record;
use record::{Hashes, Written, hashes_to_read, read_hashes, record_what_is_on_the_key};

pub const PIONEER_DIR: &str = "PIONEER";
/// What a database that could not be read is kept as, beside the new one.
pub const UNREADABLE_SUFFIX: &str = ".unreadable";

/// The file-type code a track row carries, by extension, as rekordbox writes it.
pub fn file_type_code(device_path: &str) -> Option<u16> {
    let ext = Path::new(device_path)
        .extension()?
        .to_string_lossy()
        .to_lowercase();
    Some(match ext.as_str() {
        "mp3" => 0x01,
        "m4a" | "mp4" => 0x04,
        "flac" => 0x05,
        "wav" => 0x0B,
        "aif" | "aiff" => 0x0C,
        _ => return None,
    })
}

/// What the export did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceReport {
    pub tracks: usize,
    pub copied: usize,
    pub missing: Vec<String>,
    pub errors: Vec<String>,
    pub db_path: Option<PathBuf>,
    pub onelibrary_path: Option<PathBuf>,
    pub sidecars_removed: usize,
    pub settings_written: Vec<String>,
    /// Rows in the database once written.
    pub on_key: usize,
    pub added: usize,
    pub replaced: usize,
    pub kept: usize,
    pub unchanged: usize,
    /// Tracks whose cues changed but whose waveform was reused.
    pub reused: usize,
    /// Stopped before a new library could replace the key's: the key keeps the one it had,
    /// and every file it lists.
    pub kept_library: bool,
}

impl DeviceReport {
    pub fn ok(&self) -> bool {
        self.db_path.is_some() && self.errors.is_empty()
    }
}

/// How the export tells where it is, and asks whether to stop.
pub trait Progress {
    /// Copying file `done` of `total`.
    fn copying(&mut self, done: usize, total: usize, name: &str) {
        let _ = (done, total, name);
    }
    /// Writing the analysis of track `done` of `total`.
    fn analysing(&mut self, done: usize, total: usize, name: &str) {
        let _ = (done, total, name);
    }
    /// Reading the content of track `done` of `total`, for our record.
    fn recording(&mut self, done: usize, total: usize, name: &str) {
        let _ = (done, total, name);
    }
    /// A step with no per-track count.
    fn phase(&mut self, what: &str) {
        let _ = what;
    }
    fn should_stop(&self) -> bool {
        false
    }
}

/// No progress, never stops.
#[derive(Debug, Default)]
pub struct Quiet;
impl Progress for Quiet {}

/// The export's choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Add to what the key holds, instead of replacing it.
    pub merge: bool,
    pub refresh_existing: bool,
    pub reanalyse: bool,
    /// The date rows are added on, `YYYY-MM-DD`.
    pub today: String,
}

/// What each track is filed under on the key.
pub fn sources_of(tracks: &[DeviceTrack]) -> Vec<Source> {
    tracks
        .iter()
        .map(|t| Source {
            path: t.source.to_string_lossy().into_owned(),
            artist: t.artist.clone(),
            album: t.album.clone(),
        })
        .collect()
}

/// The players' database on the key at `dest`.
pub fn pdb_path(dest: &Path) -> PathBuf {
    dest.join(DB_DIR).join("export.pdb")
}

/// What a merge onto `dest` will do to each track, before any audio is decoded.
pub fn plan_changes(
    dest: &Path,
    tracks: &[DeviceTrack],
    refresh_existing: bool,
    reanalyse: bool,
) -> BTreeMap<usize, Change> {
    let existing = read_existing(&pdb_path(dest));
    let mapping = plan_for(&sources_of(tracks), dest).mapping();
    let placed: Vec<(usize, String, &DeviceTrack)> = tracks
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let target = mapping.get(&*t.source.to_string_lossy())?;
            Some((i, device_path(dest, target), t))
        })
        .collect();
    let decided = decide_changes(
        &placed,
        &|p| existing.contains(p),
        &read_manifest(dest),
        true,
        refresh_existing,
        reanalyse,
    );
    (0..tracks.len())
        .map(|i| (i, decided.get(&i).copied().unwrap_or(Change::New)))
        .collect()
}

/// What each track needs before any audio is decoded, as the page sees it.
pub fn analysis_plan(
    dest: &Path,
    tracks: &[DeviceTrack],
    merge: bool,
    refresh_existing: bool,
    reanalyse: bool,
) -> BTreeMap<usize, Change> {
    if !merge {
        return (0..tracks.len()).map(|i| (i, Change::New)).collect();
    }
    plan_changes(dest, tracks, refresh_existing, reanalyse)
}

/// The indices whose audio has to be decoded.
pub fn needs_analysis(plan: &BTreeMap<usize, Change>) -> Vec<usize> {
    plan.iter()
        .filter(|(_, c)| matches!(c, Change::New | Change::Full))
        .map(|(i, _)| *i)
        .collect()
}

/// Writes the whole key. `playlists` are indices into `tracks`; `seed` a blank
/// `export.pdb`; `offset_ms` the timing nudge the tracks' cues and grids were shifted by, kept
/// in our record beside each track whose analysis files this export writes. Also returns
/// what it read of the copied files, for the libraries written after this one.
pub fn export(
    tracks: &mut [DeviceTrack],
    dest: &Path,
    seed: &[u8],
    playlists: &Playlists,
    options: &Options,
    offset_ms: f64,
    progress: &mut dyn Progress,
) -> (DeviceReport, CopiedFiles) {
    let mut files = CopiedFiles::default();
    let mut report = DeviceReport {
        tracks: tracks.len(),
        ..DeviceReport::default()
    };
    // Read before anything is written: replacing keeps the content hashes it recorded too.
    let earlier = read_manifest(dest);
    let (on_device, copied_hashes) = copy_audio(tracks, dest, &mut report, progress);
    let (existing, manifest) = read_key(dest, options.merge, &mut report);
    let replaced = (!options.merge).then(|| read_existing(&pdb_path(dest)));
    let before = replaced.as_ref().unwrap_or(&existing);
    let was_there: BTreeSet<usize> = on_device
        .iter()
        .filter(|&&i| existing.contains(&tracks[i].device_path))
        .copied()
        .collect();
    let placed: Vec<(usize, String, &DeviceTrack)> = on_device
        .iter()
        .map(|&i| (i, tracks[i].device_path.clone(), &tracks[i]))
        .collect();
    let decisions = decide_changes(
        &placed,
        &|p| existing.contains(p),
        &manifest,
        options.merge,
        options.refresh_existing,
        options.reanalyse,
    );
    report.unchanged = on_device
        .iter()
        .filter(|i| decisions[i] == Change::Unchanged)
        .count();
    let wanted: Vec<usize> = on_device
        .iter()
        .copied()
        .filter(|i| decisions[i] != Change::Unchanged)
        .collect();
    reuse_waveforms(tracks, &wanted, &decisions, &existing, dest);
    let analysed = write_analysis(tracks, &wanted, dest, &mut report, progress);
    // A part of the selection must not take the place of a whole library.
    if !options.merge && progress.should_stop() {
        report.kept_library = true;
        return (report, files);
    }
    let unfinished: BTreeSet<usize> = wanted
        .iter()
        .copied()
        .filter(|i| !analysed.contains(i))
        .collect();
    let todo: Vec<usize> = wanted
        .iter()
        .copied()
        .filter(|i| analysed.contains(i) || !was_there.contains(i))
        .collect();
    count_changes(&mut report, &todo, &was_there, &decisions, options);
    let listed: Vec<Listed> = on_device
        .iter()
        .map(|&i| Listed {
            device_path: &tracks[i].device_path,
            unchanged: decisions[&i] == Change::Unchanged,
        })
        .collect();
    let mut artwork = place_covers(dest, before, &listed, !options.merge, &mut files, progress);
    report.errors.extend(artwork.error.take());
    state_sample_rates(tracks, &todo, dest, &mut files);
    progress.phase("Writing the database…");
    let rows = Rows {
        tracks,
        todo: &todo,
        on_device: &on_device,
        existing: &existing,
        artwork: &artwork,
    };
    write_database(&rows, playlists, seed, dest, options, &mut report);
    if let Some(pdb) = report.db_path.clone() {
        progress.phase("Writing the OneLibrary database…");
        write_one_library(dest, &pdb, &options.today, &artwork, &mut report);
        let mut hashes = recorded_hashes(&earlier);
        hashes.extend(copied_hashes);
        let to_read = hashes_to_read(tracks, &on_device, &unfinished, &hashes);
        read_hashes(tracks, &to_read, &mut hashes, progress);
        let written = Written {
            on_device: &on_device,
            unfinished: &unfinished,
            analysed: &analysed,
            offset_ms,
            hashes,
        };
        record_what_is_on_the_key(dest, &manifest, &existing, tracks, &written);
        match settings_files::write_missing(&dest.join(PIONEER_DIR)) {
            Ok(written) => report.settings_written = written,
            Err(e) => report.errors.push(format!("player settings: {e}")),
        }
    }
    progress.phase("Removing macOS sidecars…");
    report.sidecars_removed = strip_macos_metadata(dest);
    (report, files)
}

/// Writes the players' newer database from `pdb`. Once neither names them, the files of
/// the covers this export dropped go.
fn write_one_library(
    dest: &Path,
    pdb: &Path,
    today: &str,
    artwork: &Artwork,
    report: &mut DeviceReport,
) {
    let out = dest.join(DB_DIR).join(onelibrary::DB_NAME);
    match onelibrary::write_from_pdb(dest, pdb, &out, today) {
        Ok(()) => {
            report.onelibrary_path = Some(out);
            report.errors.extend(artwork.remove_files(dest));
        }
        Err(e) => report.errors.push(format!("{}: {e}", onelibrary::DB_NAME)),
    }
}

/// Copies the audio; returns the indices of the tracks now on the key, each with its device
/// path and file size filled in, and the content hash of each file copied.
fn copy_audio(
    tracks: &mut [DeviceTrack],
    dest: &Path,
    report: &mut DeviceReport,
    progress: &mut dyn Progress,
) -> (Vec<usize>, Hashes) {
    let plan = plan_for(&sources_of(tracks), dest);
    report.missing = plan
        .missing()
        .iter()
        .map(|c| c.source.to_string_lossy().into_owned())
        .collect();
    let copied = {
        let stop = std::cell::Cell::new(false);
        let mut each = |i: usize, n: usize, name: &str| {
            progress.copying(i, n, name);
            stop.set(progress.should_stop());
        };
        let stopped = || stop.get();
        run_export(&plan, &mut each, &stopped)
    };
    report.copied = copied.count;
    report.errors.extend(copied.errors);
    let mapping = plan.mapping();
    let mut on_device = Vec::new();
    for (i, t) in tracks.iter_mut().enumerate() {
        let Some(target) = mapping.get(&*t.source.to_string_lossy()) else {
            continue;
        };
        let Some(meta) = std::fs::metadata(target)
            .ok()
            .filter(std::fs::Metadata::is_file)
        else {
            continue;
        };
        t.device_path = device_path(dest, target);
        if t.file_size == 0 {
            t.file_size = i64::try_from(meta.len()).unwrap_or(i64::MAX);
        }
        on_device.push(i);
    }
    (on_device, copied.hashes)
}

/// Tells `report` how many of the tracks `todo` are new, and how many replace one that
/// `was_there`.
fn count_changes(
    report: &mut DeviceReport,
    todo: &[usize],
    was_there: &BTreeSet<usize>,
    decisions: &BTreeMap<usize, Change>,
    options: &Options,
) {
    report.added = todo.iter().filter(|i| !was_there.contains(i)).count();
    report.reused = todo.iter().filter(|i| decisions[i] == Change::Cues).count();
    if options.merge && !options.refresh_existing {
        report.kept = was_there.len();
    } else {
        report.replaced = todo.iter().filter(|i| was_there.contains(i)).count();
    }
}

/// Gives the tracks `todo` the sample rate their file on the key says, when it says one.
fn state_sample_rates(
    tracks: &mut [DeviceTrack],
    todo: &[usize],
    dest: &Path,
    files: &mut CopiedFiles,
) {
    for &i in todo {
        let t = &mut tracks[i];
        if let Some(rate) = files.facts(dest, &t.device_path).rate {
            t.sample_rate = i64::from(rate);
        }
    }
}

fn set_aside_unreadable(pdb: &Path) -> String {
    let name = pdb.file_name().unwrap_or_default().to_string_lossy();
    let said = format!(
        "{name} on the key could not be read, so the library was rebuilt from this export \
         alone. Tracks and playlists only the old one listed are no longer in it"
    );
    let kept = pdb.with_file_name(format!("{name}{UNREADABLE_SUFFIX}"));
    match std::fs::copy(pdb, &kept) {
        Ok(_) => format!(
            "{said}; the old file is kept beside it as {}.",
            kept.file_name().unwrap_or_default().to_string_lossy()
        ),
        Err(e) => {
            log::warn!("could not keep a copy of {}: {e}", pdb.display());
            format!("{said}.")
        }
    }
}

fn read_key(dest: &Path, merge: bool, report: &mut DeviceReport) -> (Existing, Manifest) {
    if !merge {
        return (Existing::default(), Manifest::new());
    }
    let pdb = pdb_path(dest);
    let existing = read_existing(&pdb);
    if existing.unreadable {
        report.errors.push(set_aside_unreadable(&pdb));
    }
    (existing, read_manifest(dest))
}

/// A cue change does not alter a sample: the waveform on the key is read back.
fn reuse_waveforms(
    tracks: &mut [DeviceTrack],
    wanted: &[usize],
    decisions: &BTreeMap<usize, Change>,
    existing: &Existing,
    dest: &Path,
) {
    for &i in wanted {
        let t = &mut tracks[i];
        if decisions[&i] != Change::Cues || t.analysis.is_some() {
            continue;
        }
        let Some(was) = existing.get(&t.device_path) else {
            continue;
        };
        if let Some(reused) =
            anlz::waveform_from_files(&dest.join(was.analyze_path.trim_start_matches('/')))
        {
            t.waveform.clone_from(&reused.preview);
            t.analysis = Some(reused);
        }
    }
}

fn analysis_files(t: &DeviceTrack, folder: &Path) -> Result<()> {
    let duration_ms = t.duration_s as f64 * 1000.0;
    let overview: &[i32] = if t.waveform.is_empty() {
        t.analysis.as_ref().map_or(&[], |a| a.preview.as_slice())
    } else {
        &t.waveform
    };
    let beats = anlz::beats_from_grid(t.bpm, t.first_beat_ms, duration_ms);
    std::fs::create_dir_all(folder).map_err(crate::io_error(folder))?;
    let dat = folder.join("ANLZ0000.DAT");
    let bytes = anlz::make_dat(&t.device_path, &beats, &t.cues, overview)?;
    std::fs::write(&dat, bytes).map_err(crate::io_error(&dat))?;
    let ext = folder.join("ANLZ0000.EXT");
    let bytes = anlz::make_ext(&t.device_path, &t.cues, t.analysis.as_ref())?;
    std::fs::write(&ext, bytes).map_err(crate::io_error(&ext))?;
    if let Some(two) = anlz::make_2ex(&t.device_path, t.analysis.as_ref()) {
        let p = folder.join("ANLZ0000.2EX");
        std::fs::write(&p, two).map_err(crate::io_error(&p))?;
    }
    Ok(())
}

/// Writes each track's analysis files in the folder a player derives from its path;
/// returns the indices that have them. A failure is reported and costs only that track.
fn write_analysis(
    tracks: &mut [DeviceTrack],
    wanted: &[usize],
    dest: &Path,
    report: &mut DeviceReport,
    progress: &mut dyn Progress,
) -> BTreeSet<usize> {
    let mut written = BTreeSet::new();
    for (count, &i) in wanted.iter().enumerate() {
        if progress.should_stop() {
            break;
        }
        let t = &mut tracks[i];
        let name = t
            .source
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        progress.analysing(count + 1, wanted.len(), &name);
        let rel = anlz_dir(&t.device_path);
        if let Err(e) = analysis_files(t, &dest.join(&rel)) {
            report.errors.push(format!("{name}: analysis: {e}"));
            continue;
        }
        t.analyze_path = format!("/{rel}/ANLZ0000.DAT");
        written.insert(i);
    }
    written
}

fn fits<T: TryFrom<i64>>(name: &str, value: i64, bytes: u32) -> Result<T> {
    T::try_from(value)
        .map_err(|_| format_error(format!("{name}={value} does not fit in {bytes} byte(s)")))
}

fn row_of(t: &DeviceTrack, today: &str) -> Result<TrackFields> {
    let stem = t
        .source
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    Ok(TrackFields {
        title: if t.title.is_empty() {
            stem
        } else {
            t.title.clone()
        },
        file_path: t.device_path.clone(),
        filename: t
            .device_path
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned(),
        artist: some(&t.artist),
        album: some(&t.album),
        genre: some(&t.genre),
        key: some(&t.key),
        analyze_path: t.analyze_path.clone(),
        date_added: today.to_owned(),
        tempo: fits("tempo", (t.bpm * 100.0).round_ties_even() as i64, 4)?,
        duration: fits("duration", t.duration_s, 2)?,
        bitrate: fits("bitrate", t.bitrate_kbps, 4)?,
        sample_rate: fits("sample_rate", t.sample_rate, 4)?,
        file_size: fits("file_size", t.file_size, 4)?,
        rating: fits("rating", t.rating, 1)?,
        year: fits("year", t.year, 2)?,
        ..TrackFields::default()
    })
}

/// A row for each track written now and each one carried over; the row id by device path.
fn add_rows(
    editor: &mut Editor,
    rows: &Rows,
    today: &str,
    report: &mut DeviceReport,
) -> Result<Vec<(String, u32)>> {
    let cover = |path: &str| rows.artwork.of_track.get(path).copied();
    for (id, path) in &rows.artwork.rows {
        editor.add_artwork(*id, path)?;
    }
    let mut ids: Vec<(String, u32)> = Vec::new();
    let put = |ids: &mut Vec<(String, u32)>, path: &str, id: u32| match ids
        .iter_mut()
        .find(|(p, _)| p == path)
    {
        Some(slot) => slot.1 = id,
        None => ids.push((path.to_owned(), id)),
    };
    for &i in rows.todo {
        let t = &rows.tracks[i];
        let fields = TrackFields {
            artwork_id: cover(&t.device_path).unwrap_or(0),
            ..row_of(t, today)?
        };
        let id = editor.add_track(&fields)?;
        put(&mut ids, &t.device_path, id);
    }
    let listed: BTreeSet<String> = ids.iter().map(|(p, _)| p.clone()).collect();
    for (path, carried) in &rows.existing.tracks {
        if listed.contains(path) {
            continue;
        }
        if !conforms(path) {
            report.errors.push(format!(
                "{path}: not carried over — its name breaks the stick's naming rules. Export \
                 that track again."
            ));
            continue;
        }
        let fields = TrackFields {
            file_path: path.clone(),
            date_added: today.to_owned(),
            artwork_id: cover(path).unwrap_or(carried.fields.artwork_id),
            ..carried.fields.clone()
        };
        let id = editor.add_track(&fields)?;
        put(&mut ids, path, id);
    }
    let bad: Vec<&str> = ids
        .iter()
        .filter(|(p, _)| !conforms(p))
        .map(|(p, _)| p.as_str())
        .take(5)
        .collect();
    if !bad.is_empty() {
        return Err(format_error(format!(
            "refusing to list paths that break the naming rules: {}",
            bad.join(", ")
        )));
    }
    Ok(ids)
}

/// Folder nodes, made the first time a playlist needs one.
struct Folders {
    ids: HashMap<Vec<String>, u32>,
}

impl Folders {
    fn id_for(&mut self, editor: &mut Editor, folders: &[String]) -> Result<u32> {
        if folders.is_empty() {
            return Ok(0);
        }
        if let Some(&id) = self.ids.get(folders) {
            return Ok(id);
        }
        let (last, parent_path) = folders.split_last().unwrap_or((&folders[0], &[]));
        let parent = self.id_for(editor, parent_path)?;
        let id = editor.create_playlist(last, parent, true)?;
        self.ids.insert(folders.to_vec(), id);
        Ok(id)
    }
}

/// The playlists this export names, then the ones the key already had.
fn add_playlists(
    editor: &mut Editor,
    playlists: &Playlists,
    existing: &Existing,
    id_by_path: &HashMap<&str, u32>,
    id_by_index: &HashMap<usize, u32>,
) -> Result<()> {
    let mut folders = Folders {
        ids: HashMap::new(),
    };
    let mut named: BTreeSet<&PlaylistKey> = BTreeSet::new();
    for (key, members) in playlists {
        named.insert(key);
        let chosen: Vec<u32> = members
            .iter()
            .filter_map(|m| id_by_index.get(m).copied())
            .collect();
        if chosen.is_empty() {
            continue;
        }
        let parent = folders.id_for(editor, &key.folders)?;
        let pid = editor.create_playlist(&key.name, parent, false)?;
        for tid in chosen {
            editor.add_to_playlist(pid, tid)?;
        }
    }
    for (key, paths) in &existing.playlists {
        if named.contains(key) {
            continue;
        }
        let chosen: Vec<u32> = paths
            .iter()
            .filter_map(|p| id_by_path.get(p.as_str()).copied())
            .collect();
        if chosen.is_empty() {
            continue;
        }
        let parent = folders.id_for(editor, &key.folders)?;
        let pid = editor.create_playlist(&key.name, parent, false)?;
        for tid in chosen {
            editor.add_to_playlist(pid, tid)?;
        }
    }
    Ok(())
}

/// The rows a database is written from: the tracks written now (`todo`), every track on
/// the key (`on_device`), what the key held before and the covers.
struct Rows<'a> {
    tracks: &'a [DeviceTrack],
    todo: &'a [usize],
    on_device: &'a [usize],
    existing: &'a Existing,
    artwork: &'a Artwork,
}

fn write_database(
    rows: &Rows,
    playlists: &Playlists,
    seed: &[u8],
    dest: &Path,
    options: &Options,
    report: &mut DeviceReport,
) {
    let db_dir = dest.join(DB_DIR);
    let attempt = (|| -> Result<(PathBuf, usize)> {
        std::fs::create_dir_all(&db_dir).map_err(crate::io_error(&db_dir))?;
        let mut editor = Editor::new(seed.to_vec())?;
        let ids = add_rows(&mut editor, rows, &options.today, report)?;
        let id_by_path: HashMap<&str, u32> = ids.iter().map(|(p, id)| (p.as_str(), *id)).collect();
        let id_by_index: HashMap<usize, u32> = rows
            .on_device
            .iter()
            .filter_map(|&i| Some((i, *id_by_path.get(rows.tracks[i].device_path.as_str())?)))
            .collect();
        add_playlists(
            &mut editor,
            playlists,
            rows.existing,
            &id_by_path,
            &id_by_index,
        )?;
        for (path, id) in &ids {
            if let Some(code) = file_type_code(path) {
                editor.set_file_type(*id, code)?;
            }
        }
        let out = db_dir.join("export.pdb");
        crate::write_atomic(&out, &fix_row_counts(&editor.into_bytes()))?;
        Ok((out, ids.len()))
    })();
    match attempt {
        Ok((out, rows)) => {
            report.db_path = Some(out);
            report.on_key = rows;
        }
        Err(e) => report.errors.push(format!("export.pdb: {e}")),
    }
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
