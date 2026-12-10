use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use fades_library::{FileFacts, Node, NodeKind, TrackRow};

use super::dialogs::BrowserAsk;
use super::{Browser, Source};
use crate::modal::Ask;

pub(super) fn audio_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map_or_default(|entries| {
        entries
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_type()
                    .is_ok_and(|t| t.is_file() || (t.is_symlink() && e.path().is_file()))
            })
            .map(|e| e.path())
            .filter(|p| !is_hidden(p) && crate::is_audio(p))
            .collect()
    });
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    files
}

pub(super) fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir).map_or_default(|entries| {
        entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .filter(|p| !is_hidden(p))
            .collect()
    });
    dirs.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    dirs
}

pub(super) fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

pub(crate) fn reveal(path: &str) {
    let file = fades_library::drives::file_part(path);
    // iOS has no file manager to select a file in: the share sheet offers it.
    #[cfg(target_os = "ios")]
    {
        crate::native_dialog::share_file(Path::new(file));
        return;
    }
    #[cfg(not(target_os = "ios"))]
    reveal_on_desktop(file);
}

#[cfg(not(target_os = "ios"))]
fn reveal_on_desktop(file: &str) {
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open")
        .args(["-R", file])
        .spawn();
    #[cfg(windows)]
    let result = std::process::Command::new("explorer")
        .args(["/select,", file])
        .spawn();
    #[cfg(not(any(target_os = "macos", windows)))]
    let result = std::process::Command::new("xdg-open")
        .arg(Path::new(file).parent().unwrap_or(Path::new("/")))
        .spawn();
    if let Err(e) = result {
        log::warn!("cannot show {file}: {e}");
    }
}

pub(crate) fn open_file(path: &Path) {
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(path).spawn();
    #[cfg(windows)]
    let result = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(not(any(target_os = "macos", windows)))]
    let result = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Err(e) = result {
        log::warn!("cannot open {}: {e}", path.display());
    }
}

pub(super) fn is_inside_other_app_data(path: &Path) -> bool {
    path.components()
        .any(|c| c.as_os_str() == fades_formats::interop::DATA_FOLDER)
}

const DELETE_CHUNK: usize = 50;
const DELETE_BUDGET: Duration = Duration::from_millis(15);

#[derive(Default)]
pub(super) struct Deletion {
    queue: Vec<(i64, Option<PathBuf>)>,
    problems: Vec<String>,
    pub(super) done: usize,
    pub(super) total: usize,
    pub(super) check_after: bool,
}

pub(super) fn remove_files(files: &[PathBuf]) -> Vec<String> {
    let mut problems = Vec::new();
    for file in files {
        let shown = file.display();
        if is_inside_other_app_data(file) {
            problems.push(format!(
                "The track {shown} was not deleted: it is inside the other DJ application's data folder."
            ));
        } else if !file.is_file() {
            problems.push(format!("The track {shown} could not be located!"));
        } else if let Err(e) = std::fs::remove_file(file) {
            log::warn!("cannot delete {shown}: {e}");
            problems.push(format!(
                "The track {shown} could not be deleted! Make sure that the track is not \
                 loaded in a deck or opened in another application."
            ));
        }
    }
    problems
}

use fades_library::library_file::{
    EXTENSION as LIBRARY_FILE, EXTENSIONS as LIBRARY_FILES, is_library_file,
};

pub(super) const FOLDER_IMPORT_BATCH: usize = 200;

const IMPORT_REFRESH: Duration = Duration::from_secs(1);

mod reading;

pub(super) struct FolderImport {
    files: Receiver<(PathBuf, FileFacts)>,
    /// The folders the scan reads: those that are there.
    scanned: Receiver<Vec<PathBuf>>,
    refreshed: Instant,
}

pub fn library_path() -> PathBuf {
    if let Some(path) = fades_formats::env::var_os("FADES_LIBRARY") {
        return PathBuf::from(path);
    }
    crate::dirs::data().join("library.sqlite")
}

impl Browser {
    pub(crate) fn import_nml(&mut self) {
        let documents = crate::dirs::home().join(fades_formats::interop::DATA_DIR);
        self.dialog.open(
            move || {
                crate::native_dialog::FileDialog::new()
                    .add_filter("NML collection", &["nml"])
                    .set_directory(&documents)
                    .pick_file()
            },
            |b: &mut Self, path| b.import_nml_from(path),
        );
    }

    fn import_nml_from(&mut self, path: PathBuf) {
        if self.rows.is_empty() {
            self.ask_nml_tags(&path, true);
        } else {
            self.ask = Some(
                Ask::new(
                    "Import NML",
                    "Do you want to clear the current collection before importing the new one?\n\n\
                     Yes: the library becomes this collection. No: its tracks and playlists are \
                     added to the library. The NML file itself is only read.",
                )
                .button("Yes", BrowserAsk::NmlReplace(path.clone(), true))
                .button("No", BrowserAsk::NmlReplace(path, false))
                .cancel("Cancel"),
            );
        }
    }

    pub(super) fn ask_nml_tags(&mut self, path: &Path, replace: bool) {
        let path = path.to_path_buf();
        let import = |file_tags| BrowserAsk::ImportNml {
            path: path.clone(),
            replace,
            file_tags,
        };
        self.ask = Some(
            Ask::new(
                "Import NML",
                "The files' tags may not match the collection. Which ones should the import keep?",
            )
            .button("Collection", import(false))
            .button("File", import(true))
            .cancel("Cancel"),
        );
    }

    pub(super) fn import_nml_file(&mut self, path: &Path, replace: bool, file_tags: bool) {
        let before: HashSet<i64> = if replace {
            HashSet::new()
        } else {
            self.rows.iter().map(|r| r.id).collect()
        };
        let Ok(lib) = &mut self.lib else { return };
        let result = if replace {
            lib.import_nml(path)
        } else {
            lib.import_playlists_nml(path, None)
        };
        match result {
            Ok(r) => {
                self.message = Some(format!(
                    "Imported {} tracks, {} playlists, {} smartlists",
                    r.tracks, r.playlists, r.smartlists
                ));
            }
            Err(e) => crate::toast::error(format!("Import failed: {e}")),
        }
        if file_tags {
            self.prefer_file_tags(&before);
        }
        self.source = Source::Collection;
        self.refresh();
    }

    fn prefer_file_tags(&mut self, before: &HashSet<i64>) {
        match self.with_lib_value(|lib| lib.prefer_file_tags(before)) {
            Ok(0) => {}
            Ok(unread) => log::info!("import: {unread} files' tags could not be read"),
            Err(e) => crate::toast::error(e.to_string()),
        }
    }

    pub(crate) fn export_collection(&mut self) {
        self.save_path(
            format!("collection.{LIBRARY_FILE}"),
            &[("Fades library", &[LIBRARY_FILE])],
            |b, path| {
                let text = b.with_lib_value(|lib| lib.export_collection());
                b.exported(&path, text.map(|t| std::fs::write(&path, t)));
            },
        );
    }

    pub(crate) fn import_collection(&mut self) {
        self.dialog.open(
            || {
                crate::native_dialog::FileDialog::new()
                    .add_filter("Fades library", &LIBRARY_FILES)
                    .pick_file()
            },
            |b: &mut Self, path| b.import_library_file(&path, None),
        );
    }

    fn import_library_file(&mut self, path: &Path, parent: Option<i64>) {
        match self.with_lib_value(|lib| lib.import_file(path, parent)) {
            Ok(r) => {
                self.message = Some(format!(
                    "Imported {} new tracks, {} playlists, {} smartlists",
                    r.tracks, r.playlists, r.smartlists
                ));
            }
            Err(e) => crate::toast::error(format!("Import failed: {e}")),
        }
        self.refresh();
    }

    /// Asks where to save, then runs `then` with a path outside the other
    /// DJ application's data folder.
    pub(super) fn save_path(
        &mut self,
        file_name: String,
        filters: &'static [(&'static str, &'static [&'static str])],
        then: impl FnOnce(&mut Self, PathBuf) + 'static,
    ) {
        self.dialog.open(
            move || {
                let mut dialog = crate::native_dialog::FileDialog::new().set_file_name(file_name);
                for (name, extensions) in filters {
                    dialog = dialog.add_filter(*name, extensions);
                }
                dialog.save_file()
            },
            move |b: &mut Self, path| {
                if is_inside_other_app_data(&path) {
                    crate::toast::warning(
                        "Refusing to write inside the other DJ application's data folder: export elsewhere and copy it in yourself.",
                    );
                    return;
                }
                then(b, path);
            },
        );
    }

    /// Exports a list's tracks: the active collections' for Collection
    /// and a smartlist, a playlist's own.
    pub(super) fn export_list(&mut self, node: Option<&Node>) {
        let name = node.map_or_else(|| self.collection_title(), |n| n.name.clone());
        let tracks = self.list_tracks(node);
        let playlist = node.filter(|n| n.kind == NodeKind::Playlist).map(|n| n.id);
        self.save_path(
            format!("{name}.{LIBRARY_FILE}"),
            &[
                ("Fades playlist", &[LIBRARY_FILE]),
                ("M3U playlist", &["m3u", "m3u8"]),
            ],
            move |b, path| b.export_list_to(&tracks, playlist, &name, &path),
        );
    }

    /// Writes the list; a regular playlist (`playlist`) in our own file keeps its
    /// note and the comments of its entries.
    fn export_list_to(&mut self, tracks: &[i64], playlist: Option<i64>, name: &str, path: &Path) {
        let m3u = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("m3u") || e.eq_ignore_ascii_case("m3u8"));
        let text = self.with_lib_value(|lib| {
            if m3u {
                Ok(lib.export_tracks_m3u(tracks))
            } else if let Some(node) = playlist {
                lib.export_playlist(node, name)
            } else {
                lib.export_tracks(tracks, name)
            }
        });
        self.exported(path, text.map(|t| std::fs::write(path, t)));
    }

    fn exported(&mut self, path: &Path, result: fades_library::Result<std::io::Result<()>>) {
        match result {
            Ok(Ok(())) => self.message = Some(format!("Exported to {}", path.display())),
            Ok(Err(e)) => crate::toast::error(format!("Export failed: {e}")),
            Err(e) => crate::toast::error(format!("Export failed: {e}")),
        }
    }

    pub(super) fn print_list(&mut self) {
        let title = match &self.source {
            Source::Node(id) => self
                .nodes
                .iter()
                .find(|n| n.id == *id)
                .map_or_else(String::new, |n| n.name.clone()),
            _ => self.collection_title(),
        };
        self.save_path(
            format!("{title}.html"),
            &[("Web page", &["html"])],
            move |b, path| b.print_list_to(&title, &path),
        );
    }

    fn print_list_to(&mut self, title: &str, path: &Path) {
        let rows: Vec<&TrackRow> = self.view.iter().filter_map(|&id| self.row(id)).collect();
        let (note, comments) = self.printed_notes();
        let columns = super::playlist_notes::print_columns(
            self.columns.visible(),
            self.comment_column_available(),
            comments.iter().any(|c| !c.is_empty()),
        );
        let extras = crate::columns::PlaylistExtras {
            note: &note,
            comments: &comments,
        };
        let html = crate::columns::html_list(title, &columns, &rows, self.keys, extras);
        match std::fs::write(path, html) {
            Ok(()) => {
                self.message = Some(format!("Printed to {}", path.display()));
                open_file(path);
            }
            Err(e) => crate::toast::error(format!("Print failed: {e}")),
        }
    }

    pub(super) fn import_list(&mut self, parent: Option<i64>) {
        self.dialog.open(
            || {
                crate::native_dialog::FileDialog::new()
                    .add_filter(
                        "Playlist",
                        &[LIBRARY_FILES[0], LIBRARY_FILES[1], "nml", "m3u", "m3u8"],
                    )
                    .pick_file()
            },
            move |b: &mut Self, path| b.import_list_from(&path, parent),
        );
    }

    fn import_list_from(&mut self, path: &Path, parent: Option<i64>) {
        if is_library_file(path) {
            self.import_library_file(path, parent);
            return;
        }
        let nml = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("nml"));
        let result = self.with_lib_value(|lib| {
            if nml {
                lib.import_playlists_nml(path, parent).map(|r| {
                    format!(
                        "Imported {} new tracks, {} playlists",
                        r.tracks, r.playlists
                    )
                })
            } else {
                lib.import_m3u(path, parent)
                    .map(|_| "Imported the playlist".to_owned())
            }
        });
        match result {
            Ok(text) => {
                self.message = Some(text);
            }
            Err(e) => crate::toast::error(format!("Import failed: {e}")),
        }
        self.refresh();
    }

    pub(super) fn export_history(&mut self, session: i64, name: &str) {
        self.save_path(
            format!("{name}.{LIBRARY_FILE}"),
            &[("History", &[LIBRARY_FILE])],
            move |b, path| {
                let text = b.with_lib_value(|lib| lib.export_history(session));
                b.exported(&path, text.map(|t| std::fs::write(&path, t)));
            },
        );
    }

    pub(super) fn import_histories(&mut self) {
        self.dialog.open(
            || {
                crate::native_dialog::FileDialog::new()
                    .add_filter("History", &[LIBRARY_FILES[0], LIBRARY_FILES[1], "nml"])
                    .pick_files()
            },
            |b: &mut Self, files| b.import_history_files(files),
        );
    }

    fn import_history_files(&mut self, files: Vec<PathBuf>) {
        let (mut sessions, mut entries) = (0, 0);
        for file in files {
            let imported = if is_library_file(&file) {
                self.with_lib_value(|lib| lib.import_history_file(&file))
            } else {
                self.with_lib_value(|lib| lib.import_history(&file).map(|(_, n)| n))
            };
            match imported {
                Ok(n) => {
                    sessions += 1;
                    entries += n;
                }
                Err(e) => crate::toast::error(format!("{}: {e}", file.display())),
            }
        }
        if sessions > 0 {
            self.message = Some(format!(
                "Imported {sessions} histories ({entries} tracks played)"
            ));
        }
        self.refresh();
    }

    pub(super) fn delete_selection(&mut self) {
        let tracks: Vec<i64> = self
            .selected_rows()
            .into_iter()
            .map(|(_, id)| id)
            .filter(|&id| id >= 0)
            .collect();
        if tracks.iter().any(|t| self.loaded.contains(t)) {
            crate::toast::warning(
                "The track(s) you attempt to delete are currently loaded into the deck(s). \
                 Please unload them first.",
            );
            return;
        }
        if !tracks.is_empty() {
            self.deleting = Some((tracks, false));
        }
    }

    pub(super) fn delete_tracks(&mut self, tracks: &[i64], from_disk: bool) {
        let jobs: Vec<(i64, Option<PathBuf>)> = tracks
            .iter()
            .map(|&id| {
                let file = self
                    .row(id)
                    .filter(|_| from_disk)
                    .map(|t| PathBuf::from(fades_library::drives::file_part(&t.path)));
                (id, file)
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        self.selection.clear();
        let deletion = self.deletion.get_or_insert_with(Deletion::default);
        deletion.total += jobs.len();
        deletion.queue.extend(jobs);
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    pub(super) fn collect_deletion(&mut self) {
        let Some(mut deletion) = self.deletion.take() else {
            return;
        };
        let start = Instant::now();
        while !deletion.queue.is_empty() && start.elapsed() < DELETE_BUDGET {
            let n = deletion.queue.len().min(DELETE_CHUNK);
            let (ids, files): (Vec<i64>, Vec<Option<PathBuf>>) = deletion.queue.drain(..n).unzip();
            let result = self.with_lib(|lib| lib.delete_tracks(&ids));
            if result.is_ok() {
                self.undo_notes.push(crate::undo::Note::Removed(ids));
            }
            Self::report(result);
            let files: Vec<PathBuf> = files.into_iter().flatten().collect();
            deletion.problems.extend(remove_files(&files));
            deletion.done += n;
        }
        if !deletion.queue.is_empty() {
            self.deletion = Some(deletion);
            if let Some(ctx) = &self.ctx {
                ctx.request_repaint();
            }
            return;
        }
        if !deletion.problems.is_empty() {
            crate::toast::error(deletion.problems.join("\n"));
        }
        self.activity.push(
            crate::activity::Level::Done,
            format!(
                "{} {}",
                crate::i18n::tr("Deleted:"),
                super::analysis::count(deletion.done)
            ),
        );
        self.refresh();
        if deletion.check_after {
            self.check_consistency();
        }
    }

    pub fn running_tasks(&self) -> Vec<&'static str> {
        [
            (self.scan.import.is_some(), "Importing music folders"),
            (!self.analysis.is_idle(), "Analyzing tracks"),
            (!self.rescan.is_idle(), "Rescanning tracks"),
            (!self.stem_jobs.is_idle(), "Generating stems"),
            (self.tag_writer.busy(), "Writing tags to files"),
            (self.deletion.is_some(), "Deleting tracks"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }

    /// Backs the library up when the newest backup is old (a day), in a
    /// thread of its own with its own connection, a while after start. It
    /// never runs on quit: a process that ends midway leaves only a
    /// `.partial` file, which the next backup removes.
    pub fn start_backup_when_due(&self) {
        if self.lib.is_err() {
            return;
        }
        let path = library_path();
        let dir = path.with_file_name("Backup");
        let now = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        };
        if !fades_library::maintenance::backup_due(
            fades_library::maintenance::newest_backup_unix(&dir),
            now(),
        ) {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("library-backup".into())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(45));
                let started = Instant::now();
                let result = fades_library::Library::open(&path)
                    .and_then(|lib| lib.backup_to(&dir, fades_library::clock::LocalTime::now()));
                let ms = started.elapsed().as_millis();
                match result {
                    Ok(Some(done)) => {
                        log::info!("library backed up to {} ({ms} ms)", done.display());
                    }
                    Ok(None) => {}
                    Err(e) => log::warn!("cannot back the library up: {e}"),
                }
            });
        if let Err(e) = spawned {
            log::warn!("cannot start the library backup: {e}");
        }
    }

    pub fn import_music_folders(&mut self) {
        self.import_folders(self.folders.clone());
    }

    /// Adds the new audio files of `folders` to the collection, in the
    /// background. A folder whose drive is not connected (or that is not
    /// found) is left as it is. A scan running already finishes first.
    pub fn import_folders(&mut self, folders: Vec<PathBuf>) {
        if self.scan.import.is_some() {
            for folder in folders {
                if !self.scan.queue.contains(&folder) {
                    self.scan.queue.push(folder);
                }
            }
            return;
        }
        let known: HashSet<String> = self.by_path.keys().cloned().collect();
        let mounts = self.scan.drives.mounts().clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let (scanned_tx, scanned) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let present: Vec<PathBuf> = folders
                .into_iter()
                .filter(|f| {
                    let state = crate::music_folders::state_now(f, &mounts);
                    if state != crate::music_folders::FolderState::Present {
                        log::info!("music folders: {} not scanned: {state:?}", f.display());
                    }
                    state == crate::music_folders::FolderState::Present
                })
                .collect();
            drop(scanned_tx.send(present.clone()));
            let mut found = Vec::new();
            let mut stack = present;
            while let Some(dir) = stack.pop() {
                stack.extend(subfolders(&dir));
                found.extend(
                    audio_files(&dir)
                        .into_iter()
                        .filter(|p| !known.contains(p.to_string_lossy().as_ref())),
                );
            }
            reading::read_in_order(
                &found,
                reading::readers(),
                &FileFacts::read,
                |file, facts| tx.send((file.to_path_buf(), facts)).is_ok(),
            );
        });
        self.scan.import = Some(FolderImport {
            files: rx,
            scanned,
            refreshed: Instant::now(),
        });
    }

    pub(super) fn continue_folder_import(&mut self) {
        let Some(import) = &mut self.scan.import else {
            return;
        };
        let mut batch = Vec::new();
        let finished = loop {
            match import.files.try_recv() {
                Ok(file) => {
                    batch.push(file);
                    if batch.len() >= FOLDER_IMPORT_BATCH {
                        break false;
                    }
                }
                Err(TryRecvError::Empty) => break false,
                Err(TryRecvError::Disconnected) => break true,
            }
        };
        let added: Vec<i64> = match &mut self.lib {
            Ok(lib) if !batch.is_empty() => lib
                .add_read_files(batch)
                .map_or_default(|ids| ids.into_iter().flatten().collect()),
            _ => Vec::new(),
        };
        let refresh =
            finished || (!added.is_empty() && import.refreshed.elapsed() >= IMPORT_REFRESH);
        if refresh {
            import.refreshed = Instant::now();
        }
        let scanned = finished.then(|| import.scanned.try_recv().ok()).flatten();
        if finished {
            // Quietly: the new tracks showing in the list say it.
            self.scan.import = None;
        }
        if refresh {
            self.refresh();
        }
        self.analyse_imported(&added);
        if let Some(folders) = scanned.filter(|f| !f.is_empty()) {
            self.tree_actions
                .push(super::BrowserAction::FoldersScanned(folders));
        }
        if finished && !self.scan.queue.is_empty() {
            let next = std::mem::take(&mut self.scan.queue);
            self.import_folders(next);
        }
    }

    pub(super) fn list_folder(&mut self, dir: &Path) -> Vec<i64> {
        self.external.clear();
        self.external_origin.clear();
        let mut ids = Vec::new();
        for path in audio_files(dir) {
            let text = path.to_string_lossy().into_owned();
            if let Some(&id) = self.by_path.get(&text) {
                ids.push(id);
                continue;
            }
            let (artist, title) = fades_library::paths::names_from_file_name(&path);
            let id = -(self.external.len() as i64) - 1;
            self.external.push(TrackRow {
                id,
                path: text,
                title,
                artist,
                ..TrackRow::default()
            });
            ids.push(id);
        }
        ids
    }

    pub fn add_files(&mut self, files: &[PathBuf]) -> Vec<i64> {
        let Ok(lib) = &mut self.lib else {
            return Vec::new();
        };
        let ids: Vec<i64> = files
            .iter()
            .filter(|f| crate::is_audio(f))
            .filter_map(|f| lib.add_file(f).ok())
            .collect();
        self.message = Some(format!("Added {} file(s)", ids.len()));
        self.refresh();
        ids
    }

    pub(crate) fn add_files_keyed(&mut self, files: &[PathBuf]) -> Vec<Option<i64>> {
        let Ok(lib) = &mut self.lib else {
            return vec![None; files.len()];
        };
        let ids = files
            .iter()
            .map(|f| crate::is_audio(f).then(|| lib.add_file(f).ok()).flatten())
            .collect();
        self.refresh();
        ids
    }

    pub fn add_sample(
        &mut self,
        path: &PathBuf,
        bpm: f64,
        duration_s: f64,
        grid_anchor_s: Option<f64>,
    ) -> Option<i64> {
        let id = self
            .add_files(std::slice::from_ref(path))
            .first()
            .copied()?;
        let result = self.with_lib(|lib| {
            lib.set_sample_type(id, Some(0))?;
            lib.save_analysis(
                id,
                &fades_library::AnalysisUpdate {
                    bpm: Some(bpm),
                    grid_anchor_s,
                    duration_s: Some(duration_s),
                    ..Default::default()
                },
            )?;
            if grid_anchor_s.is_some() {
                lib.set_locked(&[id], true)?;
            }
            let loops = lib.loops_list()?;
            lib.add_to_playlist(loops, &[id])
        });
        Self::report(result);
        self.refresh();
        if self.source == Source::Loops {
            self.recompute();
        }
        Some(id)
    }

    pub fn add_recordings(&mut self, files: &[PathBuf]) {
        let ids = self.add_files(files);
        if let Some(list) = self.recordings {
            let result = self.with_lib(|lib| lib.add_to_playlist(list, &ids));
            Self::report(result);
        }
        if self.source == Source::Recordings {
            self.recompute();
        }
    }

    pub(super) fn purge_recordings(&mut self) {
        if self.selection.len() > 0 {
            self.ask = Some(Ask::destructive(
                "Delete",
                "Attention: The selected file will be PURGED! Do you really want to delete the \
                 selected tracks?",
                "Delete",
                BrowserAsk::PurgeRecordings,
            ));
        }
    }

    pub(super) fn delete_recordings(&mut self) {
        let Some(list) = self.recordings else { return };
        let files: Vec<PathBuf> = self
            .selected_rows()
            .iter()
            .filter_map(|&(_, id)| self.row(id))
            .map(|t| PathBuf::from(&t.path))
            .collect();
        let entries = self.selected_entries();
        self.selection.clear();
        let result = self.with_lib(|lib| lib.remove_entries(list, &entries));
        Self::report(result);
        let problems = remove_files(&files);
        if !problems.is_empty() {
            crate::toast::error(problems.join("\n"));
        }
        self.recompute();
    }

    pub(super) fn change_cover(&mut self, import: bool) {
        let tracks = self.resolve_selection();
        if tracks.is_empty() {
            return;
        }
        if !import {
            self.set_cover(&tracks, "");
            return;
        }
        self.dialog.open(
            || {
                crate::native_dialog::FileDialog::new()
                    .add_filter("Picture", &["jpg", "jpeg", "png"])
                    .pick_file()
            },
            move |b: &mut Self, file| match crate::covers::store(&crate::covers::store_dir(), &file)
            {
                Ok(name) => b.set_cover(&tracks, &name),
                Err(e) => crate::toast::error(e),
            },
        );
    }

    pub(super) fn set_cover(&mut self, tracks: &[i64], cover: &str) {
        let result = self.with_lib(|lib| lib.set_cover(tracks, Some(cover)));
        Self::report(result);
        for &id in tracks {
            self.refresh_track(id);
        }
        if let Some(covers) = self.covers.get_mut() {
            covers.forget(tracks);
        }
    }
}
