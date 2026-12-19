//! The Devices area of the Fades Sync page: the requests to connect (a
//! card each, Accept / Reject), a card per listed device (a header row of
//! state dot, name and status; a click anywhere in a closed card opens it, one
//! on the top line closes it; one card open at a time, with its details and
//! the footer Rename, Pause / Resume, Remove), and the one Add device dialog (the device ID alone: typed,
//! pasted, scanned, or picked from the devices found nearby), which then asks
//! whose device it is. Someone else's device is listed, accepted or made so only
//! once the sharing terms are agreed to (`fades_sync_terms`).

use crate::toolkit::text;
use crate::toolkit::{Space, Width};
use std::time::SystemTime;

use eframe::egui::{self, Align, Layout, RichText, Sense, Ui, vec2};

use super::Settings;
use crate::i18n::tr;
use crate::sync_host::guests::Role;
use crate::sync_host::nearby::Device;
use crate::sync_host::nearby_follow::NearbyView;
use crate::sync_host::pair_line::PairState;
use crate::sync_host::peers::Link;
use crate::sync_host::pending::{Answer, Request};
use crate::sync_host::roles;
use crate::sync_host::settings::{SyncSettings, parse_device};
use crate::sync_host::terms::{self, Added, Pairing};
use crate::sync_host::{DeviceView, Handle, SyncHost, View, overall, pair_line, texts};
use crate::toolkit::Button;
use crate::toolkit::button::Icon;
use crate::toolkit::ink::Ink;
use crate::toolkit::popup::{self, Popup, Size};

/// The layer the dialog draws on: above Preferences when they fill the
/// screen (iPhone, iPad, the compact hub), a foreground layer a window
/// would open behind, out of reach.
pub(super) const OVER: egui::Order = egui::Order::Tooltip;

pub(super) fn area(ui: &mut Ui, s: &mut Settings, handle: &Handle, view: &View) {
    ui.horizontal_wrapped(|ui| {
        super::search::heading(ui, "Devices");
        if !view.devices.is_empty() {
            text::note(ui, format!("({})", view.devices.len()));
        }
        if crate::toolkit::add_button(ui, "Add a device by its device ID.").clicked() {
            let mut host = handle.borrow_mut();
            host.scope.adding = true;
            host.scope.whose = None;
            host.notice = None;
        }
    });
    for request in &view.requests {
        request_card(ui, s, handle, request);
    }
    if view.devices.is_empty() && view.requests.is_empty() {
        text::note(ui, tr("No devices yet."));
        return;
    }
    let now = SystemTime::now();
    let old = handle.borrow_mut().update_wanted(&s.fades_sync);
    for name in old {
        super::wifi::problem(
            ui,
            &format!(
                "{} {name}. {}",
                tr("Update Fades on"),
                tr("Its music waits here, playable, until then.")
            ),
        );
    }
    for d in &view.devices {
        let live = Live {
            audio: view.audio_of(&d.id),
            transfer: view.transfer_of(&d.id),
        };
        device_card(ui, s, handle, d, &live, now);
    }
}

/// What a card shows of the device's activity, beside its settings.
struct Live<'a> {
    /// What its audio coming is doing, in a line ("Receiving audio 12 of 340").
    audio: Option<&'a str>,
    /// How far the sync with it is, both ways.
    transfer: overall::Transfer,
}

/// The one device whose card is open, kept in egui's memory.
fn open_id() -> egui::Id {
    egui::Id::unique("fades-sync-device-open")
}

/// The status of the pair with an own device, the same on both devices'
/// cards (see `pair_line`), and its ink.
fn pair_status(
    s: &Settings,
    handle: &Handle,
    d: &DeviceView,
    (live, name): (&Live, &str),
    at: SystemTime,
) -> (String, Ink) {
    let facts = handle.borrow_mut().pair_facts(&s.fades_sync, &d.id);
    let now = pair_line::Now {
        connected: d.state.link != Link::Offline,
        last_seen: d.state.last_seen,
        busy: !d.state.up_to_date || live.transfer.on() || live.audio.is_some(),
        synced: d.state.synced_at,
    };
    let state = pair_line::pair_state(&facts, &now);
    let line = pair_line::pair_line(state, name, live.audio, (&now, at));
    // Paused and away say how it is connected themselves.
    let line = match state {
        PairState::Paused | PairState::Away => line,
        _ => format!("{} · {line}", texts::connection(d)),
    };
    (line, pair_line::pair_ink(state))
}

/// A guest's status ink: good while connected, faint while paused or away.
fn guest_ink(d: &DeviceView) -> Ink {
    if d.paused || d.state.link == Link::Offline {
        Ink::Faint
    } else {
        Ink::Good
    }
}

/// A small round light: blue while connected, faint otherwise.
fn state_dot(ui: &mut Ui, on: bool) {
    let p = crate::toolkit::palette();
    let t = crate::theme::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    let colour = if on { p.lit } else { t.text_faint };
    ui.painter().circle_filled(rect.center(), 4.0, colour);
}

fn request_card(ui: &mut Ui, s: &mut Settings, handle: &Handle, request: &Request) {
    let t = crate::theme::get(ui.ctx());
    let mut answer = None;
    crate::theme::card(&t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            state_dot(ui, true);
            ui.label(RichText::new(texts::request_title(request)).strong());
        });
        if request.said == Some(Role::Someone) {
            text::note(ui, tr("It lists this device as someone else's."));
        }
        ui.horizontal_wrapped(|ui| {
            for role in roles::accept_choices(request.said) {
                if text_button(ui, texts::accept_label(*role))
                    .on_hover_text(tr(role.explains()))
                    .clicked()
                {
                    answer = Some(Answer::Accept(*role));
                }
            }
            if text_button(ui, "Reject")
                .on_hover_text(tr(
                    "It is not asked about again until you unreject it under Diagnostics.",
                ))
                .clicked()
            {
                answer = Some(Answer::Reject);
            }
        });
    });
    ui.add_space(Space::S);
    let Some(answer) = answer else {
        return;
    };
    let mut host = handle.borrow_mut();
    // Someone else's device: the sharing terms first.
    if let Some(pairing) = terms::for_answer(request.id, answer) {
        host.scope.agreeing = Some(pairing);
        return;
    }
    if let Some(next) = host.answer_request(request.id, answer, &s.fades_sync) {
        s.fades_sync = next;
    }
}

/// When the roles differ: what the other side says, and on one of own
/// devices the one button that makes it someone else's here too.
fn roles_row(ui: &mut Ui, handle: &Handle, d: &DeviceView, name: &str) {
    let Some(here) = d.roles_differ else {
        return;
    };
    ui.add(
        egui::Label::new(crate::toolkit::ink::rich(
            texts::roles_differ(here, name),
            Ink::Danger,
        ))
        .wrap(),
    );
    if here == Role::Me
        && text_button(ui, "Make someone else's")
            .on_hover_text(tr(Role::Someone.explains()))
            .clicked()
    {
        // Done once the sharing terms are agreed to.
        handle.borrow_mut().scope.agreeing = Some(Pairing::Matched {
            id: d.id.clone(),
            name: name.to_owned(),
        });
    }
}

fn device_card(
    ui: &mut Ui,
    s: &mut Settings,
    handle: &Handle,
    d: &DeviceView,
    live: &Live,
    now: SystemTime,
) {
    let t = crate::theme::get(ui.ctx());
    let name = texts::shown_name(&d.name, &d.id);
    let open = ui
        .ctx()
        .data(|m| m.get_temp::<String>(open_id()))
        .as_deref()
        == Some(d.id.as_str());
    let (line, ink) = if d.guest.is_some() {
        let line = format!(
            "{} · {} · {}",
            tr("Someone else"),
            texts::connection(d),
            texts::guest_line(d)
        );
        (line, guest_ink(d))
    } else if d.roles_differ.is_some() {
        let line = format!("{} · {}", tr("Roles differ"), texts::connection(d));
        (line, Ink::Danger)
    } else {
        pair_status(s, handle, d, (live, &name), now)
    };
    let frame = crate::theme::card(&t);
    let frame = if open {
        frame.stroke(egui::Stroke::new(crate::theme::BORDER, t.accent))
    } else {
        frame
    };
    // The card itself takes the clicks its widgets leave; the name and the
    // status stay what the keyboard reaches.
    let clickable = egui::UiBuilder::new()
        .id_salt(("fades-sync-card", &d.id))
        .sense(Sense::CLICK);
    let body = |ui: &mut Ui| {
        ui.set_width(ui.available_width());
        if !open {
            // Text that can be selected would keep the click.
            ui.style_mut().interaction.selectable_labels = false;
        }
        let clicked = header(ui, &mut Top { s, handle, d, open }, &name, &line, ink);
        let head_bottom = ui.min_rect().bottom();
        roles_row(ui, handle, d, &name);
        if !d.paused {
            transfer_rows(ui, &live.transfer);
        }
        if open {
            ui.add_space(Space::S);
            super::fades_sync_share::section(ui, s, handle, d, &name);
            super::fades_sync_guest::section(ui, s, handle, d, &name);
            ui.add_space(Space::S);
            details(ui, d);
        }
        (clicked, head_bottom)
    };
    let card = ui.scope_builder(clickable, |ui| frame.show(ui, body).inner);
    let (on_text, head_bottom) = card.inner;
    let toggles = |at: Option<egui::Pos2>| at.is_some_and(|at| card_toggles(open, head_bottom, at));
    if card.response.hovered() && toggles(card.response.hover_pos()) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let on_card = card.response.clicked() && toggles(card.response.interact_pointer_pos());
    if on_text || on_card {
        let next = if open { String::new() } else { d.id.clone() };
        ui.ctx().data_mut(|m| m.insert_temp(open_id(), next));
    }
    ui.add_space(Space::S);
}

/// Whether a click at `at` in a card opens or closes it: anywhere in a closed
/// card, only on the top line (down to `head_bottom`) of an open one.
fn card_toggles(open: bool, head_bottom: f32, at: egui::Pos2) -> bool {
    !open || at.y <= head_bottom
}

/// The header row: the state dot and the name, with the open card's buttons
/// beside it, the status right-aligned in its ink (under the name when they
/// do not fit one row). True when the name or the status was clicked, to
/// open or close the card.
fn header(ui: &mut Ui, top: &mut Top<'_>, name: &str, line: &str, ink: Ink) -> bool {
    let d = top.d;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let wide = |ui: &Ui, text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font.clone(), Ink::Text.color())
            .size()
            .x
    };
    let spacing = ui.spacing().item_spacing.x;
    let buttons = if top.open { 3.0 * 32.0 } else { 0.0 };
    let need =
        wide(ui, name) + wide(ui, line) + buttons + ui.spacing().interact_size.y + 4.0 * spacing;
    let side_by_side = need <= ui.available_width();
    let clickable = |text: RichText| {
        egui::Label::new(text)
            .selectable(false)
            .sense(Sense::click())
    };
    let mut clicked = false;
    let mut add = |r: egui::Response| {
        clicked |= r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    };
    ui.horizontal(|ui| {
        state_dot(ui, !d.paused && d.state.link != Link::Offline);
        if !(top.open && name_field(ui, top.s, d)) {
            add(ui.add(clickable(RichText::new(name).strong())));
        }
        if top.open {
            card_buttons(ui, top, name);
        }
        if side_by_side {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                add(ui.add(clickable(crate::toolkit::ink::rich(line, ink))));
            });
        }
    });
    if !side_by_side {
        add(ui.add(clickable(crate::toolkit::ink::rich(line, ink)).wrap()));
    }
    clicked
}

/// What the head of a card needs besides its texts.
struct Top<'a> {
    s: &'a mut Settings,
    handle: &'a Handle,
    d: &'a DeviceView,
    open: bool,
}

/// How far the sync with the device is: for each direction what is there of
/// how much, a bar, and the speed under it. Nothing while nothing syncs.
fn transfer_rows(ui: &mut Ui, transfer: &overall::Transfer) {
    for row in overall::rows(transfer) {
        text::note(ui, row.line);
        crate::toolkit::page::progress(ui, row.part);
        text::hint(ui, row.detail);
    }
}

/// The open card's buttons beside its name: Rename, Pause or Resume, Remove
/// (which asks first).
fn card_buttons(ui: &mut Ui, top: &mut Top<'_>, name: &str) {
    let d = top.d;
    if icon_button(ui, Icon::Pencil, "Rename", false)
        .on_hover_text(tr("Empty: the name the device gives itself."))
        .clicked()
    {
        ui.ctx()
            .data_mut(|m| m.insert_temp(rename_id(&d.id), d.name.clone()));
    }
    let (icon, pause) = if d.paused {
        (Icon::Play, "Resume")
    } else {
        (Icon::Pause, "Pause")
    };
    if icon_button(ui, icon, pause, false).clicked() {
        top.s.fades_sync = top.s.fades_sync.with_paused(&d.id, !d.paused);
        top.handle
            .borrow_mut()
            .note(format!("{} {name}", tr(pause)));
    }
    if icon_button(ui, Icon::Trash, "Remove", false).clicked() {
        top.handle.borrow_mut().scope.forget = Some((
            d.id.clone(),
            name.to_owned(),
            crate::modal::Ask::destructive(
                "Remove device",
                format!(
                    "{} {name}? {}",
                    tr("Remove"),
                    if d.guest.is_some() {
                        tr(
                            "It stops sharing with this device. What it already received stays with it.",
                        )
                    } else {
                        tr(
                            "It stops syncing with this device. Its tracks and lists already here stay.",
                        )
                    }
                ),
                "Remove",
                (),
            ),
        ));
    }
}

/// A text button of the cards; its words are its accessible label.
pub(super) fn text_button(ui: &mut Ui, label: &str) -> egui::Response {
    let response = ui.add(Button::new(tr(label)));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr(label)));
    response
}

/// An icon button of the device card; its words are its tooltip and its
/// accessible label.
pub(super) fn icon_button(ui: &mut Ui, icon: Icon, label: &str, lit: bool) -> egui::Response {
    let response = ui.add(Button::icon(icon).lit(lit).size(vec2(28.0, 22.0)));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr(label)));
    response.on_hover_text(tr(label))
}

/// The open card's body: the full ID and the last error. The connection and when it was last up to date or
/// seen are on the card's head already.
fn details(ui: &mut Ui, d: &DeviceView) {
    ui.add(egui::Label::new(RichText::new(&d.id).monospace().small().weak()).wrap());
    if let Some(why) = d.state.problem.as_ref().filter(|_| !d.paused) {
        ui.label(crate::toolkit::ink::rich(
            format!("{} {why}", tr("Last error:")),
            Ink::Danger,
        ));
    }
}

/// The name being typed for device `id` (Rename), kept in egui's memory.
pub(super) fn rename_id(id: &str) -> egui::Id {
    egui::Id::unique(("fades-sync-rename", id))
}

/// The field to rename the device while Rename is on, in place of its name:
/// Enter or leaving the field keeps the name, Escape keeps the old one,
/// empty brings back the name the device gives itself. True while it shows.
fn name_field(ui: &mut Ui, s: &mut Settings, d: &DeviceView) -> bool {
    let key = rename_id(&d.id);
    let Some(mut typed) = ui.ctx().data(|m| m.get_temp::<String>(key)) else {
        return false;
    };
    let field = ui.add(
        egui::TextEdit::singleline(&mut typed)
            .hint_text(tr("The name it gives itself"))
            .desired_width(Width::FIELD.min(ui.available_width())),
    );
    if field.lost_focus() {
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            s.fades_sync = s.fades_sync.with_name(&d.id, &typed);
        }
        ui.ctx().data_mut(|m| m.remove::<String>(key));
    } else {
        if !field.has_focus() {
            field.request_focus();
        }
        ui.ctx().data_mut(|m| m.insert_temp(key, typed));
    }
    true
}

/// When Paste ID asked for the clipboard (the pass), kept in egui's memory
/// until the text arrives.
pub(super) fn paste_id() -> egui::Id {
    egui::Id::unique("fades-sync-paste")
}

/// The passes a requested paste may take to arrive; after them a paste is
/// the person's own, into whatever field they chose.
const PASTE_PASSES: u64 = 4;

/// The device ID a scan or a requested paste brought, into the field.
fn take_id(ctx: &egui::Context, host: &mut SyncHost) {
    #[cfg(any(target_os = "ios", test))]
    {
        host.take_scan();
        if host.scanning.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }
    let Some(asked) = ctx.data(|d| d.get_temp::<u64>(paste_id())) else {
        return;
    };
    if let Some(text) = crate::clipboard::take_paste(ctx) {
        host.paste_id(&text);
    } else if ctx.cumulative_pass_nr() <= asked + PASTE_PASSES {
        ctx.request_repaint();
        return;
    } else {
        host.notice = Some(tr("There is no text to paste.").to_owned());
    }
    ctx.data_mut(|d| d.remove::<u64>(paste_id()));
}

/// Scan QR code (on iOS, with the camera) and Paste ID, for the ID field.
fn id_buttons(ui: &mut Ui, host: &mut SyncHost) {
    #[cfg(target_os = "ios")]
    if ui
        .add_enabled(
            host.scanning.is_none(),
            egui::Button::new(tr("Scan QR code")),
        )
        .on_hover_text(tr("Read the QR code shown on the other device."))
        .clicked()
    {
        host.notice = None;
        host.scanning = Some(crate::camera_scan::start());
    }
    if ui
        .button(tr("Paste ID"))
        .on_hover_text(tr("Fill in the ID copied on the other device."))
        .clicked()
    {
        let ctx = ui.ctx().clone();
        if let Some(text) = crate::clipboard::request_paste(&ctx) {
            host.paste_id(&text);
        } else {
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|d| d.insert_temp(paste_id(), pass));
        }
    }
}

/// The question whose device was just added, while it is open, in the place
/// of the Add device dialog: the answer lists the device (someone else's once
/// the sharing terms are agreed to), Cancel goes back to the dialog. Whether
/// it is on show.
fn whose_dialog(ctx: &egui::Context, s: &mut Settings, host: &mut SyncHost) -> bool {
    let Some(added) = host.scope.whose.clone() else {
        return false;
    };
    let mut role = None;
    let shown = Popup::new("fades-sync-whose", "Whose device is this?")
        .size(Size::Medium)
        .order(OVER)
        .cancel("Cancel")
        .show(ctx, |ui| {
            popup::lead(ui, &added_name(&added, host));
            for (of, label) in [
                (Role::Me, "My own device"),
                (Role::Someone, "Someone else's"),
            ] {
                ui.add_space(Space::M);
                let size = vec2(ui.available_width(), WHOSE_HEIGHT);
                let button = ui.add(Button::new(tr(label)).size(size));
                button
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr(label)));
                if button.clicked() {
                    role = Some(of);
                }
                popup::hint(ui, of.explains());
            }
        });
    if let Some(role) = role {
        host.scope.whose = None;
        if terms::asked_for(role) {
            host.scope.agreeing = Some(Pairing::Add(added));
        } else {
            list(s, host, &added, role);
        }
    } else if shown.answer.is_some() {
        host.scope.whose = None;
    }
    true
}

/// The height of the two answers: as tall as a nearby device's row.
const WHOSE_HEIGHT: f32 = 28.0;

/// The device the question is about: its name when it was found nearby, and
/// the start of its ID.
fn added_name(added: &Added, host: &SyncHost) -> String {
    match added {
        Added::Nearby(device) => nearby_label(device),
        Added::Typed => host.typed_id.trim().chars().take(7).collect(),
    }
}

/// The Add device dialog, while open: the device's ID (typed, pasted, scanned
/// on iOS, or picked nearby); Add device (Enter) or a tap on a nearby one
/// asks whose it is, Cancel (Esc) closes.
pub(super) fn add_dialog(ctx: &egui::Context, s: &mut Settings, handle: &Handle) {
    let mut host = handle.borrow_mut();
    // The sharing terms show in its place while they are asked.
    if !host.scope.adding || host.scope.agreeing.is_some() {
        return;
    }
    if whose_dialog(ctx, s, &mut host) {
        return;
    }
    take_id(ctx, &mut host);
    let ready = !host.typed_id.trim().is_empty();
    let ios = cfg!(target_os = "ios");
    let error = host.notice.clone().unwrap_or_default();
    let nearby = host.nearby_view(&s.fades_sync);
    let mut picked = None;
    // Heard devices come and go while the dialog is open.
    ctx.request_repaint_after(std::time::Duration::from_millis(500));
    let shown = Popup::new("fades-sync-add", "Add a device")
        .size(Size::Medium)
        .order(OVER)
        .cancel("Cancel")
        .primary("Add device")
        .enabled(ready)
        .error(error)
        .show(ctx, |ui| {
            if ios {
                popup::hint(
                    ui,
                    "The system asks once whether Fades may find devices on the local network: allow it.",
                );
            }
            picked = nearby_list(ui, &nearby);
            ui.add_space(Space::M);
            popup::hint(
                ui,
                "The device ID is on the other device's Fades Sync page, as Device ID.",
            );
            let field = ui.add(
                egui::TextEdit::singleline(&mut host.typed_id)
                    .hint_text("XXXXXXX-XXXXXXX-…")
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY),
            );
            if !field.has_focus() && ui.memory(|m| m.focused().is_none()) {
                field.request_focus();
            }
            ui.horizontal_wrapped(|ui| id_buttons(ui, &mut host));
        });
    if let Some(device) = picked {
        ask_whose(s, &mut host, Added::Nearby(device));
        return;
    }
    match shown.answer {
        Some(popup::Answer::Primary) => ask_whose(s, &mut host, Added::Typed),
        Some(popup::Answer::Cancel) => {
            host.scope.adding = false;
            host.typed_id.clear();
            host.notice = None;
        }
        Some(popup::Answer::Extra(_)) | None => {}
    }
}

/// Asks whose device `added` is, or says in the dialog why it cannot be
/// added (no ID, this device itself, listed already).
fn ask_whose(s: &Settings, host: &mut SyncHost, added: Added) {
    match listed(s, host, &added, Role::Me) {
        Ok(_) => {
            host.notice = None;
            host.scope.whose = Some(added);
        }
        Err(why) => host.notice = Some(tr(&why).to_owned()),
    }
}

/// The settings with `added` listed in `role`, with the address a nearby
/// device was heard at (tried first), or why it cannot be listed.
fn listed(
    s: &Settings,
    host: &SyncHost,
    added: &Added,
    role: Role,
) -> Result<SyncSettings, String> {
    let own = host
        .device_id()
        .ok_or_else(|| tr("This device has no ID yet.").to_owned())?;
    match added {
        Added::Typed => s
            .fades_sync
            .with_role(role, parse_device(&host.typed_id)?, "", own),
        Added::Nearby(device) => {
            let next = s.fades_sync.with_role(role, device.id, "", own)?;
            if device.address.is_empty() {
                return Ok(next);
            }
            // An address that cannot be read is only a hint lost.
            let with = next.with_address(&device.id.to_string(), &device.address);
            Ok(with.unwrap_or(next))
        }
    }
}

/// Lists `added` in `role` (it is asked to accept) and closes the dialog, or
/// says in it why not.
pub(super) fn list(s: &mut Settings, host: &mut SyncHost, added: &Added, role: Role) {
    match listed(s, host, added, role) {
        Ok(next) => {
            s.fades_sync = next;
            let said = match role {
                Role::Someone => "Added as someone else's:",
                Role::Me => "Added",
            };
            let short = match added {
                Added::Typed => host.typed_id.trim().chars().take(7).collect(),
                Added::Nearby(device) => device.id.short_text(),
            };
            host.note(format!("{} {short}", tr(said)));
            host.typed_id.clear();
            host.notice = None;
            host.scope.adding = false;
        }
        Err(why) => host.notice = Some(tr(&why).to_owned()),
    }
}

/// A nearby device in words: its name and the start of its ID.
fn nearby_label(device: &Device) -> String {
    let name = if device.name.is_empty() {
        tr("Fades device")
    } else {
        &device.name
    };
    format!("{name} · {}", device.id.short_text())
}

/// The devices found nearby: a row each (name and the start of its ID), and
/// what to do when there is none. The device picked, if one was.
fn nearby_list(ui: &mut Ui, nearby: &NearbyView) -> Option<Device> {
    ui.add_space(Space::S);
    text::caption(ui, tr("Nearby"));
    let mut picked = None;
    for d in &nearby.devices {
        let label = nearby_label(d);
        let size = vec2(ui.available_width(), 28.0);
        let row = ui.add(Button::new(&label).left().size(size));
        row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if row
            .on_hover_text(tr("Add this device. It is asked to accept."))
            .clicked()
        {
            picked = Some(d.clone());
        }
    }
    if nearby.devices.is_empty() {
        popup::hint(ui, nearby_empty(nearby));
    } else {
        popup::hint(ui, "Check that the ID matches the one on the other device.");
    }
    picked
}

/// Why the nearby list is empty.
fn nearby_empty(nearby: &NearbyView) -> &'static str {
    if nearby.off {
        "Finding devices on this network is switched off."
    } else if nearby.denied {
        "The system blocks finding devices on the local network. Allow it in Settings."
    } else if nearby.failed {
        "Finding nearby devices did not start."
    } else {
        "No devices found yet. The other device needs Fades Sync on and Discoverable on."
    }
}
