//! The Backup section of the Library page: what is drawn. The work is
//! `super`'s (`tick_backup`); this only shows state and files requests.

use crate::toolkit::Space;
use crate::toolkit::text;
use eframe::egui::{self, RichText, Ui};
use fades_library::backup::Listed;

use super::restore::Prepared;
use super::{Dialog, Request, State};
use crate::i18n::tr;
use crate::prefs::search;

fn problem(ui: &mut Ui, text: &str) {
    let danger = crate::theme::get(ui.ctx()).danger;
    ui.label(RichText::new(text).color(danger));
}

/// "183 MB", "1.4 GB".
pub(super) fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else if mb >= 1.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.0} KB", bytes as f64 / 1000.0)
    }
}

pub(in crate::prefs) fn section(ui: &mut Ui, st: &mut State) {
    search::heading(ui, "Backup");
    text::note(
        ui,
        tr(
            "A copy of the whole collection in one zip file: the library and all your settings, \
         mappings and kits. Not the music files, and nothing secret. It is made once a day \
         when Fades starts, in the folder below. A backup keeps its day; the last 15 days \
         are kept, then one a month.",
        ),
    );
    ui.add_space(Space::M);
    switches(ui, st);
    folder_row(ui, st);
    ui.add_space(Space::S);
    now_row(ui, st);
    if let Some(notice) = st.notice.clone() {
        problem(ui, &notice);
    }
    ui.add_space(Space::M);
    list(ui, st);
    ui.add_space(Space::M);
    text::note(
        ui,
        tr(
            "To keep a copy on another computer or a NAS, let a compatible sync tool carry this \
         folder, or use the built-in connection when it exists.",
        ),
    );
    dialog(ui.ctx(), st);
}

fn switches(ui: &mut Ui, st: &mut State) {
    let (mut daily, mut waveforms) = {
        let s = st.stored();
        (s.daily, s.waveforms)
    };
    let a = search::check_with(
        ui,
        &mut daily,
        "Back up every day when Fades starts",
        "backup daily automatic zip",
    )
    .changed();
    let b = search::check_with(
        ui,
        &mut waveforms,
        "Include waveform data (bigger, saves re-analysing)",
        "backup waveform overview transients size",
    )
    .changed();
    if a || b {
        let s = st.stored();
        s.daily = daily;
        s.waveforms = waveforms;
        st.save();
    }
}

fn folder_row(ui: &mut Ui, st: &mut State) {
    let folder = st.folder();
    ui.horizontal(|ui| {
        search::title_with(ui, "Backup folder:", "backup folder documents");
        ui.label(RichText::new(folder.display().to_string()).monospace());
        let button = ui.button(tr("Choose…"));
        let start = folder.clone();
        if let Some(picked) = crate::dialog::ask(button.id, button.clicked(), move || {
            crate::native_dialog::FileDialog::new()
                .set_directory(start)
                .pick_folder()
        }) {
            st.stored().folder = Some(picked.to_string_lossy().into_owned());
            st.save();
            st.request = Some(Request::Refresh);
        }
    });
}

fn now_row(ui: &mut Ui, st: &mut State) {
    let busy = st.busy();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!busy, egui::Button::new(tr("Back up now")))
            .clicked()
        {
            st.request = Some(Request::BackUpNow);
        }
        if busy {
            ui.spinner();
            ui.label(tr("Backing up…"));
        }
    });
    let Some(last) = st.stored().last.clone() else {
        text::note(ui, tr("No backup made yet."));
        return;
    };
    let when = fades_library::clock::LocalTime::from_unix(last.at_unix);
    let text = if last.ok {
        format!(
            "Last backup: {} {:02}:{:02}, {} ({})",
            when.date_text(),
            when.seconds / 3600,
            when.seconds % 3600 / 60,
            last.text,
            size_text(last.bytes)
        )
    } else {
        format!("Last try: {} did not work: {}", when.date_text(), last.text)
    };
    text::note(ui, text);
}

fn row_text(b: &Listed) -> String {
    let tracks = b.counts.get("tracks").copied().unwrap_or(0);
    let waves = if b.waveforms {
        ""
    } else {
        ", no waveform data"
    };
    format!(
        "{} · {} · {tracks} tracks · {}{waves}",
        b.day.text(),
        b.device,
        size_text(b.bytes)
    )
}

fn list(ui: &mut Ui, st: &mut State) {
    if !st.listed && st.request.is_none() {
        st.request = Some(Request::Refresh);
        st.listed = true;
    }
    search::title(ui, "Backups in this folder");
    if st.backups.is_empty() {
        text::note(ui, tr("None yet."));
    }
    let mut pick = None;
    egui::ScrollArea::vertical()
        .max_height(220.0)
        .id_salt("backup-list")
        .show(ui, |ui| {
            for b in &st.backups {
                ui.horizontal(|ui| {
                    ui.label(row_text(b));
                    if ui.button(tr("Restore…")).clicked() {
                        pick = Some(b.path.clone());
                    }
                });
            }
        });
    if st.ignored > 0 {
        text::note(
            ui,
            tr(
                "Some files in the folder look like backups but are not finished or are damaged; \
             they are never offered and never deleted.",
            ),
        );
    }
    let file = ui.button(tr("Restore from a file…"));
    if let Some(path) = crate::dialog::ask(file.id, file.clicked(), || {
        crate::native_dialog::FileDialog::new()
            .add_filter("Fades backup", &["zip"])
            .pick_file()
    }) {
        pick = Some(path);
    }
    if let Some(path) = pick {
        st.request = Some(Request::Prepare(path));
    }
}

fn dialog(ctx: &egui::Context, st: &mut State) {
    let Some(shown) = st.dialog.clone() else {
        return;
    };
    let mut close = false;
    let mut apply = None;
    let mut with_device = matches!(
        &shown,
        Dialog::Ready {
            with_device: true,
            ..
        }
    );
    egui::Window::new(tr("Restore a backup"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| match &shown {
            Dialog::Preparing(path) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("Checking the backup and preparing the restore…"));
                });
                text::note(
                    ui,
                    tr("Every file in the backup is checked; nothing is changed yet."),
                );
                text::note(ui, path.display().to_string());
                close = ui.button(tr("Cancel")).clicked();
            }
            Dialog::Ready { prepared, .. } => {
                summary(ui, prepared);
                ui.add_space(Space::M);
                ui.checkbox(
                    &mut with_device,
                    tr("also restore this device's audio and folder settings"),
                );
                ui.add_space(Space::M);
                ui.horizontal(|ui| {
                    if ui.button(tr("Restore")).clicked() {
                        apply = Some(with_device);
                    }
                    close = ui.button(tr("Cancel")).clicked();
                });
            }
            Dialog::Failed(text) => {
                problem(ui, text);
                close = ui.button(tr("Close")).clicked();
            }
            Dialog::Done(text) => {
                ui.label(text);
                close = ui.button(tr("Close")).clicked();
            }
        });
    if let Dialog::Ready { prepared, .. } = &shown
        && !close
        && apply.is_none()
    {
        st.dialog = Some(Dialog::Ready {
            prepared: prepared.clone(),
            with_device,
        });
    }
    if let Some(with_device) = apply {
        if let Some(Dialog::Ready { with_device: w, .. }) = &mut st.dialog {
            *w = with_device;
        }
        st.request = Some(Request::Apply { with_device });
    } else if close {
        match shown {
            Dialog::Ready { .. } => st.request = Some(Request::Cancel),
            _ => st.dialog = None,
        }
    }
}

fn summary(ui: &mut Ui, p: &Prepared) {
    ui.label(format!("{} · {}", p.device_name, p.created));
    let (b, h) = (&p.plan.backup, &p.plan.here);
    ui.label(format!(
        "{} {} tracks, {} cues, {} playlists, {} history sessions; {} {} tracks.",
        tr("The backup holds"),
        b.tracks,
        b.cues,
        b.playlists,
        b.history_sessions,
        tr("this library holds"),
        h.tracks
    ));
    ui.label(format!(
        "{} {} {} {} {} {}",
        p.plan.by_uid + p.plan.by_path,
        tr("tracks are found on this device;"),
        p.plan.added,
        tr("would be added;"),
        p.plan.only_here,
        tr("tracks of this library are not in the backup (they stay in the copy kept in the Backup folder).")
    ));
    if p.plan.missing_audio > 0 {
        ui.label(format!(
            "{} {} ({})",
            tr("Audio files missing on this device:"),
            p.plan.missing_audio,
            p.plan.missing_examples.join(", ")
        ));
    }
    if !p.waveforms {
        text::note(
            ui,
            tr("This backup has no waveform data: tracks are analysed again when needed."),
        );
    }
    let mut settings = Vec::new();
    if p.has_settings {
        settings.push(tr("the settings").to_owned());
    }
    if p.has_mappings {
        settings.push(tr("the mappings").to_owned());
    }
    if !p.kits_new.is_empty() || !p.kits_replaced.is_empty() {
        settings.push(format!(
            "{} {} {} {}",
            p.kits_new.len() + p.kits_replaced.len(),
            tr("kits"),
            p.kits_new.len(),
            tr("new")
        ));
    }
    if !settings.is_empty() {
        ui.label(format!("{} {}.", tr("Also replaced:"), settings.join(", ")));
    }
    text::note(
        ui,
        tr(
            "Before anything changes, the current library is copied into the Backup folder and the \
         current settings are kept. Restart Fades after a restore.",
        ),
    );
}
