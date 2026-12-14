use crate::toolkit::Space;
use std::path::PathBuf;

use eframe::egui::{self, RichText};
use fades_library::{Library, TrackRow};

use crate::i18n::tr;
use crate::modal::{self, Ask};
use crate::toolkit::popup::{self, Answer, Popup, Size};
use crate::track_edit::{self, TrackEdit};
use crate::undo::{Change, Note, Step};

use super::analysis_scope::{self, Scope, State};
use super::{Browser, BrowserAction, Source};

#[derive(Debug, Clone)]
pub(super) enum BrowserAsk {
    PurgeRecordings,
    DeleteFromDisk(Vec<i64>),
    RemoveMissing(Vec<i64>),
    ClearCollection,
    /// Deletes a collection: the grouping, never a track.
    DeleteCollection(usize),
    /// Removes the tracks only that collection holds from the library.
    ClearCollectionOf(usize),
    DeleteNode(i64),
    DeleteSets(Vec<i64>),
    NmlReplace(PathBuf, bool),
    ImportNml {
        path: PathBuf,
        replace: bool,
        file_tags: bool,
    },
    Analyse(Vec<i64>, Scope),
    Rescan(Vec<i64>, bool),
    /// Takes a music folder off the list; `true` removes its tracks too.
    RemoveFolder(PathBuf, bool),
    SyncSongInfo,
    /// Discards a received playlist: device, playlist key.
    Discard(String, String),
    /// Adds the tracks to the playlist (asked: it held some of them).
    AddTracks(i64, Vec<i64>),
}

impl Browser {
    pub(super) fn ask_dialog(&mut self, ctx: &egui::Context) {
        if let Some(answer) = modal::show(ctx, &mut self.ask) {
            self.answer(answer);
        }
    }

    pub(super) fn answer(&mut self, answer: BrowserAsk) {
        match answer {
            BrowserAsk::PurgeRecordings => self.delete_recordings(),
            BrowserAsk::DeleteFromDisk(tracks) => self.delete_tracks(&tracks, true),
            BrowserAsk::RemoveMissing(missing) => {
                self.delete_tracks(&missing, false);
                if let Some(deletion) = &mut self.deletion {
                    deletion.check_after = true;
                }
            }
            BrowserAsk::ClearCollection => {
                let result = self.with_lib(Library::clear_collection);
                if result.is_ok() {
                    self.undo_notes.push(Note::Cleared);
                }
                Self::report(result);
                self.refresh();
            }
            BrowserAsk::DeleteCollection(index) => self.tree_actions.push(
                BrowserAction::Collection(crate::collections::CollectionAction::Delete(index)),
            ),
            BrowserAsk::ClearCollectionOf(index) => self.clear_collection_of(index),
            BrowserAsk::DeleteNode(id) => {
                let result = self.with_lib_value(|lib| lib.delete_node(id));
                Self::report(result);
                self.refresh();
            }
            BrowserAsk::DeleteSets(sets) => {
                let result =
                    self.with_lib(|lib| sets.iter().try_for_each(|&id| lib.delete_sample_set(id)));
                Self::report(result);
                self.refresh();
            }
            BrowserAsk::NmlReplace(path, replace) => self.ask_nml_tags(&path, replace),
            BrowserAsk::SyncSongInfo => self.sync_song_info(),
            BrowserAsk::ImportNml {
                path,
                replace,
                file_tags,
            } => self.import_nml_file(&path, replace, file_tags),
            BrowserAsk::Analyse(tracks, scope) => {
                let chosen = analysis_scope::select(
                    &self.analysis_states(&tracks),
                    scope,
                    fades_library::ANALYSIS_VERSION,
                );
                let parts = self.default_parts();
                self.analyse(&chosen, parts);
            }
            BrowserAsk::Rescan(tracks, quick) => self.rescan(&tracks, quick),
            BrowserAsk::RemoveFolder(folder, tracks) => self.remove_music_folder(&folder, tracks),
            BrowserAsk::Discard(device, key) => self.discard_received(&device, &key),
            BrowserAsk::AddTracks(node, tracks) => self.add_now(node, &tracks),
        }
    }

    /// Per track: whether it was analysed and by which version.
    pub(super) fn analysis_states(&self, tracks: &[i64]) -> Vec<(i64, State)> {
        tracks
            .iter()
            .map(|&id| {
                let state = self.row_or_library(id).map_or(
                    State {
                        analyzed: false,
                        version: None,
                    },
                    |t| State {
                        analyzed: t.analyzed,
                        version: t.analysis_version,
                    },
                );
                (id, state)
            })
            .collect()
    }

    /// Asks which of the tracks to analyse: all again, the ones never
    /// analysed, or those never analysed or analysed by an older version.
    pub(super) fn ask_analyse(&mut self, tracks: &[i64]) {
        if tracks.is_empty() {
            return;
        }
        let states: Vec<State> = self
            .analysis_states(tracks)
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        self.ask = Some(analyse_question(tracks, analysis_scope::counts(&states)));
    }

    pub(super) fn ask_rescan(&mut self, tracks: Vec<i64>, quick: bool) {
        let tracks: Vec<i64> = tracks.into_iter().filter(|&id| id > 0).collect();
        if tracks.is_empty() {
            return;
        }
        let (title, text) = rescan_question(quick);
        let text = tr(text).replace("{n}", &super::analysis::count(tracks.len()));
        self.ask = Some(Ask::yes_no(title, text, BrowserAsk::Rescan(tracks, quick)));
    }

    pub(super) fn found_in_dialog(&mut self, ctx: &egui::Context) {
        let Some((track, lists)) = self.found_in.clone() else {
            return;
        };
        let mut chosen = None;
        let answer = Popup::new("found-in", "Search in Playlists")
            .cancel("Close")
            .show(ctx, |ui| {
                if lists.is_empty() {
                    popup::hint(ui, "The track is in no playlist.");
                } else {
                    popup::hint(ui, "Click a playlist to show the track in it.");
                }
                for id in &lists {
                    let path = crate::favorites::shown_path(&self.nodes, *id).unwrap_or_default();
                    if ui.selectable_label(false, path).clicked() {
                        chosen = Some(*id);
                    }
                }
            })
            .answer;
        if let Some(id) = chosen {
            self.found_in = None;
            self.show(Source::Node(id));
            self.select_track(track);
        } else if answer.is_some() {
            self.found_in = None;
        }
    }

    pub(super) fn edit_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut edit) = self.editing.take() else {
            return;
        };
        let heading = match (
            edit.all,
            edit.targets().first().and_then(|&id| self.row(id)),
        ) {
            (false, Some(t)) => format!("{} - {}", t.artist, t.title),
            _ => format!("{} tracks", edit.tracks.len()),
        };
        match edit.ui(ctx, &heading) {
            Some(track_edit::Action::Cancel) => return,
            Some(track_edit::Action::Ok) => {
                self.write_edit(&edit);
                self.recompute();
                return;
            }
            Some(track_edit::Action::Apply) => {
                self.write_edit(&edit);
                self.load_edit(&mut edit);
                self.recompute();
            }
            Some(track_edit::Action::Restore) => self.load_edit(&mut edit),
            Some(track_edit::Action::Step(delta)) => {
                self.write_edit(&edit);
                let last = edit.tracks.len() as i64 - 1;
                edit.current = (edit.current as i64 + i64::from(delta)).clamp(0, last) as usize;
                self.load_edit(&mut edit);
            }
            Some(track_edit::Action::ImportTags) => {
                for id in edit.targets() {
                    let result = self.with_lib(|lib| lib.import_tags(id));
                    Self::report(result);
                    self.refresh_track(id);
                }
                self.load_edit(&mut edit);
            }
            Some(track_edit::Action::ExportTags) => self.export_tags(&edit.targets()),
            None => {}
        }
        self.editing = Some(edit);
    }

    pub(super) fn load_edit(&self, edit: &mut TrackEdit) {
        let rows: Vec<&TrackRow> = edit
            .targets()
            .iter()
            .filter_map(|&id| self.row(id))
            .collect();
        edit.load(&rows);
    }

    pub(super) fn write_edit(&mut self, edit: &TrackEdit) {
        self.write_changes(&edit.targets(), &edit.edits());
    }

    pub(crate) fn write_changes(&mut self, targets: &[i64], changes: &[track_edit::Edit]) {
        let edits: Vec<(i64, Vec<track_edit::Edit>)> =
            targets.iter().map(|&id| (id, changes.to_vec())).collect();
        self.edit_tracks(&edits, None);
    }

    /// Writes each track's edits and keeps them as one undo step, named
    /// `label` or after the edits. Returns the tracks written.
    pub(super) fn edit_tracks(
        &mut self,
        edits: &[(i64, Vec<track_edit::Edit>)],
        label: Option<&'static str>,
    ) -> Vec<i64> {
        let changes: Vec<_> = edits
            .iter()
            .filter(|(id, list)| *id >= 0 && !list.is_empty())
            .filter_map(|(id, after)| {
                let row = self.library_track(*id)?;
                Some(Change {
                    track: *id,
                    before: after.iter().map(|e| e.current(&row)).collect(),
                    after: after.clone(),
                })
            })
            .collect();
        let written = self.apply_edits(edits);
        let changes = changes
            .into_iter()
            .filter(|c| written.contains(&c.track))
            .collect();
        if let Some(step) = Step::fields(label, changes) {
            self.undo_notes.push(Note::Edit(step));
        }
        written
    }

    /// Writes each track's edits to the collection (and the file tags when
    /// they are written after changes); undo and redo write through here.
    pub(crate) fn apply_edits(&mut self, edits: &[(i64, Vec<track_edit::Edit>)]) -> Vec<i64> {
        let mut written = Vec::new();
        let mut tagged = Vec::new();
        for (id, list) in edits {
            let result = self.with_lib(|lib| list.iter().try_for_each(|e| e.write(lib, *id)));
            if result.is_ok() {
                written.push(*id);
                if list.iter().any(track_edit::Edit::in_file_tags) {
                    tagged.push(*id);
                }
            }
            Self::report(result);
            self.refresh_track(*id);
        }
        if !tagged.is_empty() {
            self.tags_changed(&tagged);
        }
        written
    }

    pub(super) fn check_consistency(&mut self) {
        let mounts = self.scan.drives.mounts().clone();
        let report = self
            .lib
            .as_ref()
            .map(|lib| lib.consistency_report_with(&mut |p| mounts.availability_now(p)));
        match report {
            Ok(Ok(report)) => self.consistency = Some(report),
            Ok(Err(e)) => crate::toast::error(e.to_string()),
            Err(_) => {}
        }
    }

    /// Asks how old the imported tracks to clean up are.
    pub(super) fn clean_up_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut months) = self.touch.cleaning else {
            return;
        };
        let answer = Popup::new("clean-up", "Clean Up")
            .cancel("Cancel")
            .primary(if months == 0 {
                "Delete everything"
            } else {
                "Review"
            })
            .show(ctx, |ui| {
                popup::lead(ui, "Delete the imported tracks older than:");
                for (n, label) in [
                    (0, "Everything imported, now"),
                    (1, "1 month"),
                    (3, "3 months"),
                    (6, "6 months"),
                    (12, "12 months"),
                ] {
                    crate::widgets::radio(ui, &mut months, n, label.to_owned());
                }
            })
            .answer;
        match answer {
            Some(Answer::Primary) => {
                self.touch.cleaning = None;
                if months == 0 {
                    self.delete_all_imports();
                } else {
                    self.offer_old_imports(months);
                }
            }
            Some(Answer::Cancel) => self.touch.cleaning = None,
            Some(Answer::Extra(_)) | None => self.touch.cleaning = Some(months),
        }
    }

    /// The imported tracks a cleanup may delete: everything in the imports
    /// folder but the music received from other devices (see
    /// `storage::is_received_folder`).
    fn imported_tracks(&self, root: &std::path::Path) -> Vec<i64> {
        self.tracks_under(root)
            .into_iter()
            .filter(|id| {
                self.row(*id)
                    .is_some_and(|r| !crate::storage::is_received_import(root, &r.path))
            })
            .collect()
    }

    /// Deletes everything in the imports folder, and its tracks from the
    /// library (also the files a half finished copy left, which no track
    /// knows), but never received music. Not while a deck plays one of them.
    fn delete_all_imports(&mut self) {
        let root = crate::storage::imports_dir();
        let ids = self.imported_tracks(&root);
        if ids.iter().any(|id| self.loaded.contains(id)) {
            crate::toast::warning("Eject the imported tracks from the decks first.");
            return;
        }
        self.remove_unloaded(ids);
        match crate::storage::empty_imports(&root) {
            Ok(freed) => crate::toast::info(format!("Deleted the imported files ({freed} items).")),
            Err(e) => crate::toast::error(format!("Cannot delete the imported files: {e}")),
        }
    }

    /// Offers to delete, files included, the imported tracks last written
    /// more than `months` months ago (the delete dialog asks again).
    fn offer_old_imports(&mut self, months: u32) {
        let root = crate::storage::imports_dir();
        let mut found = Vec::new();
        for id in self.imported_tracks(&root) {
            let Some(row) = self.row(id) else { continue };
            let path = std::path::PathBuf::from(fades_library::drives::file_part(&row.path));
            if let Ok(written) = std::fs::metadata(&path).and_then(|m| m.modified()) {
                found.push((id, path, written));
            }
        }
        let old = crate::storage::older_than(
            found
                .iter()
                .map(|(_, path, written)| (path.clone(), *written)),
            std::time::SystemTime::now(),
            months,
        );
        let ids: Vec<i64> = found
            .iter()
            .filter(|(_, path, _)| old.contains(path))
            .map(|(id, ..)| *id)
            .filter(|id| !self.loaded.contains(id))
            .collect();
        if ids.is_empty() {
            crate::toast::info(format!(
                "No imported track is older than {months} month(s)."
            ));
            return;
        }
        self.deleting = Some((ids, true));
    }

    pub(super) fn delete_dialog(&mut self, ctx: &egui::Context) {
        let Some((tracks, mut from_disk)) = self.deleting.clone() else {
            return;
        };
        let answer = Popup::new("delete", "Delete")
            .cancel("Cancel")
            .danger("Delete")
            .show(ctx, |ui| {
                popup::lead(ui, "Delete the selected tracks from the collection?");
                ui.add_space(Space::S);
                crate::widgets::check(ui, &mut from_disk, "Also delete their files from the disk")
                    .on_hover_text(tr("The files are deleted for good, not moved to the Trash"));
            })
            .answer;
        match answer {
            Some(Answer::Primary) => {
                self.deleting = None;
                if from_disk {
                    let count = tracks.len();
                    self.ask = Some(
                        Ask::new(
                            "Delete from hard drive",
                            format!(
                                "Really delete {count} track file(s) from the hard drive? \
                                 This cannot be undone."
                            ),
                        )
                        .cancel("Cancel")
                        .danger("Delete Files", BrowserAsk::DeleteFromDisk(tracks)),
                    );
                    return;
                }
                self.delete_tracks(&tracks, false);
            }
            Some(Answer::Cancel) => self.deleting = None,
            Some(Answer::Extra(_)) | None => self.deleting = Some((tracks, from_disk)),
        }
    }

    fn relocate_missing(&mut self, missing: &[i64], root: &std::path::Path) {
        let result = self.with_lib_value(|lib| lib.relocate(missing, root));
        match result {
            Ok(r) => {
                self.message = Some(format!(
                    "Relocated {} track(s); {} still missing, {} without a unique path, {} already in the collection",
                    r.found,
                    r.missing.len(),
                    r.ambiguous.len(),
                    r.duplicates.len()
                ));
            }
            Err(e) => crate::toast::error(e.to_string()),
        }
        self.refresh();
        self.check_consistency();
    }

    pub(super) fn consistency_dialog(&mut self, ctx: &egui::Context) {
        let Some(report) = self.consistency.clone() else {
            return;
        };
        let missing = !report.missing.is_empty();
        let answer = Popup::new("consistency", "Consistency Check Report")
            .size(Size::Large {
                default: egui::vec2(640.0, 420.0),
                min: egui::vec2(420.0, 220.0),
            })
            .extra("Relocate…")
            .enabled(missing)
            .hint("Look for the missing files in a folder")
            .extra_danger("Remove Missing")
            .enabled(missing)
            .cancel("Close")
            .show(ctx, |ui| {
                egui::Grid::new("consistency")
                    .num_columns(2)
                    .show(ui, |ui| {
                        for (label, n) in [
                            ("Total Tracks", report.total),
                            ("Tracks Missing", report.missing.len()),
                            ("Tracks on Drives Not Connected", report.away.len()),
                            ("Tracks Not Analyzed", report.not_analyzed.len()),
                        ] {
                            ui.label(tr(label));
                            ui.label(RichText::new(n.to_string()).monospace());
                            ui.end_row();
                        }
                    });
                if missing {
                    ui.add_space(Space::L);
                    crate::toolkit::text::heading(ui, tr("Missing Tracks"));
                    self.missing_table(ui, &report.missing);
                }
            })
            .answer;
        match answer {
            Some(Answer::Extra(0)) => {
                let missing = report.missing.clone();
                self.dialog.open(
                    || crate::native_dialog::FileDialog::new().pick_folder(),
                    move |b: &mut Self, root| b.relocate_missing(&missing, &root),
                );
            }
            Some(Answer::Extra(_)) => {
                self.ask = Some(
                    Ask::new(
                        "Remove Missing",
                        "Really remove missing track(s) from collection?",
                    )
                    .cancel("Cancel")
                    .danger(
                        "Remove Missing",
                        BrowserAsk::RemoveMissing(report.missing.clone()),
                    ),
                );
            }
            Some(Answer::Cancel | Answer::Primary) => self.consistency = None,
            None => {}
        }
    }

    /// The missing tracks of the consistency report, as a table.
    fn missing_table(&self, ui: &mut egui::Ui, missing: &[i64]) {
        let rows: Vec<&TrackRow> = missing.iter().filter_map(|id| self.row(*id)).collect();
        let t = crate::theme::get(ui.ctx());
        egui_extras::TableBuilder::new(ui)
            .id_salt("consistency-missing")
            .striped(true)
            .resizable(true)
            .auto_shrink([false, false])
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(
                egui_extras::Column::initial(140.0)
                    .at_least(60.0)
                    .clip(true),
            )
            .column(
                egui_extras::Column::initial(160.0)
                    .at_least(60.0)
                    .clip(true),
            )
            .column(egui_extras::Column::remainder().at_least(120.0).clip(true))
            .header(20.0, |mut header| {
                for h in ["Artist", "Track", "File"] {
                    header.col(|ui| {
                        crate::widgets::column_head(ui, tr(h), crate::widgets::Sorted::No);
                    });
                }
            })
            .body(|body| {
                body.rows(20.0, rows.len(), |mut row| {
                    let track = rows[row.index()];
                    row.col(|ui| {
                        ui.label(&track.artist);
                    });
                    row.col(|ui| {
                        ui.label(&track.title);
                    });
                    row.col(|ui| {
                        ui.label(RichText::new(&track.path).small().color(t.text_dim))
                            .on_hover_text(&track.path);
                    });
                });
            });
    }
}

fn rescan_question(quick: bool) -> (&'static str, &'static str) {
    if quick {
        (
            "Quick Scan",
            "Read again the tags of the files modified among {n}? The collection takes what \
             the files say.",
        )
    } else {
        (
            "Full Rescan",
            "Read again the tags of {n}? The collection takes what the files say.",
        )
    }
}

/// The analysis question: a button for every choice that has tracks to do.
fn analyse_question(tracks: &[i64], counts: analysis_scope::Counts) -> Ask<BrowserAsk> {
    let line = |label: &str, n: usize| format!("\n{} ({})", tr(label), super::analysis::count(n));
    let mut text = tr("Analyze {n}? Tempo, beatgrid, key and gain are calculated.")
        .replace("{n}", &super::analysis::count(tracks.len()));
    text.push_str(&line("Not analyzed or outdated", counts.outdated));
    text.push_str(&line("Not analyzed only", counts.missing));
    text.push_str(&line("All (redo)", counts.all));
    if counts.outdated == 0 {
        text.push('\n');
        text.push_str(tr("Everything is analysed and up to date."));
    }
    let mut ask = Ask::new("Analyze", text).cancel("Cancel");
    for (scope, label) in [
        (Scope::Outdated, "Not analyzed or outdated"),
        (Scope::Missing, "Not analyzed only"),
        (Scope::All, "All (redo)"),
    ] {
        if counts.of(scope) > 0 {
            ask = ask.button(label, BrowserAsk::Analyse(tracks.to_owned(), scope));
        }
    }
    ask
}
