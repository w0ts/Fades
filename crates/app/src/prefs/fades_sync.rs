//! The Fades Sync page of Preferences: this person's own devices, by device
//! ID, laid out one job per area, top to bottom: the banner (where things
//! stands, with the Sync checkbox and Discoverable), this device's name and ID,
//! Devices (requests to connect, a card per device with what is shared with
//! it, Add device) and Diagnostics (folded: one log and the few facts). The logic is `crate::sync_host`; this only draws it.

use crate::toolkit::text;
use crate::toolkit::{Space, Width};
use std::time::Duration;

use eframe::egui::{self, Ui};
use fades_wifisync::QrMatrix;

use super::Settings;
use super::fades_sync_devices::icon_button;
use super::fades_sync_reach as reach;
use super::search;
use super::wifi::problem;
use crate::i18n::tr;
use crate::sync_host::settings::Music;
use crate::sync_host::{Handle, View, texts};
use crate::toolkit::button::Icon;
use crate::wifi_sync::qr;

/// How often the page redraws while a round runs or devices are connected.
const REFRESH: Duration = Duration::from_millis(500);

/// Whether the QR of the ID is on show, kept in egui's memory.
pub(super) fn qr_id() -> egui::Id {
    egui::Id::unique("fades-sync-qr")
}

pub(super) fn section(ui: &mut Ui, s: &mut Settings, handle: Option<&Handle>) {
    let Some(handle) = handle else {
        for title in ["Devices", "Diagnostics"] {
            search::title(ui, title);
        }
        return;
    };
    let view = handle.borrow().view(&s.fades_sync);
    banner(ui, s, handle, &view);
    if view.ios {
        mobile(ui, s);
    }
    super::fades_sync_scope::remove_row(ui, handle);
    ui.add_space(Space::XL);
    super::fades_sync_devices::area(ui, s, handle, &view);
    ui.add_space(Space::XL);
    reach::diagnostics(ui, s, handle, &view);
    // Not while search draws the page unseen, onto a copy of the settings.
    if !search::collecting(ui) {
        handle.borrow_mut().scope.page_seen = Some(std::time::Instant::now());
        super::fades_sync_devices::add_dialog(ui.ctx(), s, handle);
        super::fades_sync_scope::dialogs(ui.ctx(), s, handle);
    }
    if view.round || view.running {
        ui.ctx().request_repaint_after(REFRESH);
    }
}

/// What the banner sums up, from the view and the settings.
fn facts(s: &Settings, view: &View) -> texts::Facts {
    texts::Facts {
        devices: view.devices.len(),
        connected: view.connected,
        paused: view.devices.iter().filter(|d| d.paused).count(),
        choice: match (s.fades_sync.chosen(), s.fades_sync.off) {
            (false, _) => texts::Choice::Unchosen,
            (true, true) => texts::Choice::Off,
            (true, false) => texts::Choice::On,
        },
        round: view.working(),
        files: view.files(),
        asking: view.confirm.is_some(),
        error: view.error.clone(),
    }
}

/// The one row at the top: the Sync checkbox, Discoverable, this device's
/// name with its pencil, and the Device ID's Copy and QR buttons. Where
/// things stand is the bar button's tooltip (`banner_text`); only a problem,
/// a question and the progress of a round are written under the row. Ticking
/// Sync the first time starts syncing; after that it switches it on and off,
/// and the rounds run by themselves.
fn banner(ui: &mut Ui, s: &mut Settings, handle: &Handle, view: &View) {
    let mut on = s.fades_sync.flowing();
    let was = on;
    ui.scope(|ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::Checkbox::new(&mut on, tr("Syncing and")));
            reach::switch(ui, s);
            ui.label(tr("as"));
            name(ui, s, handle);
            device_id(ui, s, view);
        });
        if let Some(error) = &view.error {
            problem(ui, &format!("{} {error}", tr("Not syncing:")));
        }
        if let Some(why) = view.waiting {
            problem(ui, tr(why));
        }
        if view.confirm.is_some() {
            problem(ui, tr("Waiting for your answer to a question."));
        }
        // The cards of the devices that sync say it better, and this line
        // would come and go with every round above them.
        let alone = view.moving.is_empty();
        if let (true, Some(step)) = (view.working() && alone, &view.progress) {
            text::hint(ui, texts::progress(step));
        }
        if view.transfers.active() {
            crate::transfer_view::show(ui, "fades-sync", &view.transfers, tr("tracks"));
        }
        if let Err(why) = &view.id {
            problem(ui, why);
        }
        qr_below(ui, view);
    });
    if on != was {
        switch_sync(s, handle, on);
    }
}

/// How a phone or tablet syncs: over cellular data or not, and the screen
/// kept on while files come.
fn mobile(ui: &mut Ui, s: &mut Settings) {
    ui.horizontal_wrapped(|ui| {
        search::check_with(
            ui,
            &mut s.fades_sync.mobile.cellular,
            "Use cellular data",
            "cellular mobile data 4g 5g wifi wi-fi network",
        );
        search::check_with(
            ui,
            &mut s.fades_sync.mobile.keep_awake,
            "Keep the screen on while syncing",
            "screen awake lock sleep transfer",
        );
    });
}

/// The banner's sentence for the bar's tooltip.
pub(crate) fn banner_text(s: &Settings, view: &View) -> String {
    texts::banner(&facts(s, view))
}

/// Syncing switched on or off, as the checkbox does it (the bar's Sync
/// button too). Nothing flows before the first time.
pub(crate) fn switch_sync(s: &mut Settings, handle: &Handle, on: bool) {
    let mut host = handle.borrow_mut();
    if s.fades_sync.chosen() {
        s.fades_sync = s.fades_sync.with_off(!on);
        host.note(if on { "Syncing on" } else { "Syncing off" });
    } else {
        // Each device says what it shares; an earlier version's choice of
        // what comes here starts with nothing.
        s.fades_sync = s.fades_sync.with_music(Music::NoAudio);
        host.note("Syncing starts");
    }
    if on {
        host.sync_now();
    }
}

/// The name being typed for this device, kept in egui's memory while the
/// pencil's text edit is open.
fn name_edit_id() -> egui::Id {
    egui::Id::unique("fades-sync-own-name")
}

/// This device's name as plain text with a pencil; the pencil turns it into a
/// text edit (Enter or leaving it saves, Escape cancels).
fn name(ui: &mut Ui, s: &mut Settings, handle: &Handle) {
    let system = handle.borrow().name_for("");
    let key = name_edit_id();
    let Some(mut typed) = ui.ctx().data(|d| d.get_temp::<String>(key)) else {
        let shown = if s.wifi_sync.name.is_empty() {
            system
        } else {
            s.wifi_sync.name.clone()
        };
        ui.label(shown);
        if icon_button(ui, Icon::Pencil, "Rename this device", false).clicked() {
            let start = s.wifi_sync.name.clone();
            ui.ctx().data_mut(|d| d.insert_temp(key, start));
        }
        return;
    };
    let field = ui.add(
        egui::TextEdit::singleline(&mut typed)
            .hint_text(system)
            .desired_width(Width::FIELD.min(ui.available_width())),
    );
    if field.lost_focus() {
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            s.wifi_sync.name = typed;
        }
        ui.ctx().data_mut(|d| d.remove::<String>(key));
    } else {
        if !field.has_focus() {
            field.request_focus();
        }
        ui.ctx().data_mut(|d| d.insert_temp(key, typed));
    }
}

/// "Device ID:" with the Copy and QR buttons; the ID itself is not shown.
/// Either makes this device discoverable: the one that gets the ID asks it
/// to connect.
fn device_id(ui: &mut Ui, s: &mut Settings, view: &View) {
    let Ok(id) = &view.id else {
        return;
    };
    let shown = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(qr_id()).unwrap_or(false));
    search::title_whole(ui, "Device ID:", "id identity code copy qr");
    if icon_button(ui, Icon::Copy, "Copy ID", false).clicked() {
        crate::clipboard::copy(ui.ctx(), id);
        s.fades_sync = s.fades_sync.with_id_given();
    }
    if icon_button(ui, Icon::Qr, "QR code", shown).clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(qr_id(), !shown));
        if !shown {
            s.fades_sync = s.fades_sync.with_id_given();
        }
    }
}

/// The QR of the ID, under the row, when toggled on.
fn qr_below(ui: &mut Ui, view: &View) {
    let Ok(id) = &view.id else {
        return;
    };
    if !ui
        .ctx()
        .data(|d| d.get_temp::<bool>(qr_id()).unwrap_or(false))
    {
        return;
    }
    // The ID alone, as `sync_host::code` reads it back from a scan.
    match QrMatrix::of_text(id) {
        Some(matrix) => {
            qr::show(ui, &matrix);
        }
        None => problem(ui, tr("The ID cannot be drawn as a QR code.")),
    }
}
