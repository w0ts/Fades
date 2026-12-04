//! Preferences ▸ File Management: the music folders the app scans.

use std::path::PathBuf;

use eframe::egui::{self, RichText, Ui};

use super::search;
use super::settings::Settings;
use crate::i18n::tr;
use crate::music_folders::{FolderAction, FolderRow, FolderState, scanned_text};

/// The list's data from the app, and what the list asks of it.
#[derive(Debug, Default)]
pub struct FolderList {
    /// The rows, as the app sees the folders now.
    pub rows: Vec<FolderRow>,
    /// Seconds since 1970, for "last scanned".
    pub now: u64,
    /// What the list asked for since the app last took it.
    pub actions: Vec<FolderAction>,
    /// The folder whose removal is being asked, and whether its tracks go
    /// too.
    removing: Option<(PathBuf, bool)>,
}

/// The "Folders to scan" section.
pub(super) fn folders(ui: &mut Ui, s: &mut Settings, list: &mut FolderList) {
    search::heading(ui, "Folders to scan");
    search::check(
        ui,
        &mut s.import_folders_at_startup,
        "Import music folders at startup",
    )
    .on_hover_text(tr(
        "New tracks in the music folders join the collection when the app starts, \
         and when the drive of a folder is connected again",
    ));
    if list.rows.is_empty() {
        ui.label(RichText::new(tr("None yet: add a folder to scan its music.")).weak());
    }
    egui::Grid::new("music-folders")
        .num_columns(5)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            for row in &list.rows {
                folder_row(ui, row, list.now, &mut list.actions, &mut list.removing);
                ui.end_row();
            }
        });
    if let Some(remove) = removal(ui, &list.rows, &mut list.removing) {
        list.actions.push(remove);
    }
    ui.horizontal(|ui| {
        let add = ui.button(tr("Add folder…"));
        if let Some(folder) = crate::dialog::ask(add.id, add.clicked(), || {
            rfd::FileDialog::new().pick_folder()
        }) {
            list.actions.push(FolderAction::Add(folder));
        }
        let any = list.rows.iter().any(|r| r.state == FolderState::Present);
        if ui
            .add_enabled(any, egui::Button::new(tr("Rescan all")))
            .on_hover_text(tr("Adds the new tracks of every folder that is there"))
            .clicked()
        {
            list.actions.push(FolderAction::RescanAll);
        }
    });
}

fn folder_row(
    ui: &mut Ui,
    row: &FolderRow,
    now: u64,
    actions: &mut Vec<FolderAction>,
    removing: &mut Option<(PathBuf, bool)>,
) {
    let t = crate::theme::get(ui.ctx());
    let present = row.state == FolderState::Present;
    let path = RichText::new(row.path.display().to_string()).monospace();
    ui.label(if present { path } else { path.weak() });
    let state = match &row.state {
        FolderState::Present => RichText::new(tr("Connected")).weak(),
        FolderState::DriveAway(name) => {
            RichText::new(crate::browser::Browser::away_text(name)).color(t.text_dim)
        }
        FolderState::Missing => RichText::new(tr("Folder not found")).color(t.danger),
    };
    ui.label(state);
    ui.label(RichText::new(format!("{} {}", row.tracks, tr("tracks"))).monospace());
    ui.label(
        RichText::new(format!(
            "{} {}",
            tr("Scanned"),
            scanned_text(now, row.scanned)
        ))
        .weak(),
    );
    ui.horizontal(|ui| {
        let why = match &row.state {
            FolderState::Present => tr("Adds the folder's new tracks now"),
            FolderState::DriveAway(_) => tr("The folder's drive is not connected"),
            FolderState::Missing => tr("The folder is not there"),
        };
        if ui
            .add_enabled(present, egui::Button::new(tr("Rescan")))
            .on_hover_text(why)
            .on_disabled_hover_text(why)
            .clicked()
        {
            actions.push(FolderAction::Rescan(row.path.clone()));
        }
        if ui
            .add_enabled(present, egui::Button::new(tr(reveal_label())))
            .clicked()
        {
            actions.push(FolderAction::Show(row.path.clone()));
        }
        if ui.button(tr("Remove")).clicked() {
            *removing = Some((row.path.clone(), false));
        }
    });
}

/// "Show in Finder" on macOS, the file manager's name elsewhere.
fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show in Files"
    }
}

/// The question a removal asks: keep the folder's tracks in the
/// collection (the default) or remove them too.
fn removal(
    ui: &mut Ui,
    rows: &[FolderRow],
    removing: &mut Option<(PathBuf, bool)>,
) -> Option<FolderAction> {
    let (folder, tracks) = removing.as_mut()?;
    let Some(row) = rows.iter().find(|r| r.path == *folder) else {
        *removing = None;
        return None;
    };
    let mut answer = None;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.label(format!(
            "{} {}",
            tr("Remove from the folders to scan:"),
            folder.display()
        ));
        search::radio(ui, tracks, false, "Keep its tracks in the collection");
        let also = format!(
            "{} ({})",
            tr("Remove its tracks from the collection too"),
            row.tracks
        );
        crate::widgets::radio(ui, tracks, true, &also);
        ui.horizontal(|ui| {
            if ui.button(tr("Remove")).clicked() {
                answer = Some(Some(FolderAction::Remove {
                    folder: folder.clone(),
                    tracks: *tracks,
                }));
            }
            if ui.button(tr("Cancel")).clicked() {
                answer = Some(None);
            }
        });
    });
    let action = answer?;
    *removing = None;
    action
}
