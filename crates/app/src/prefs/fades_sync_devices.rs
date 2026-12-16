//! The Devices area of the Fades Sync page: the requests to connect (a
//! card each, Accept / Reject), a card per listed device (a header row of
//! state dot, name and status; one card open at a time, with its details and
//! the footer Rename, Pause / Resume, Remove), and the one Add device dialog (the device ID alone: typed,
//! pasted, scanned, or picked from the devices found nearby; one's own or
//! someone else's).

use crate::toolkit::text;
use crate::toolkit::{Space, Width};
use std::time::SystemTime;

use eframe::egui::{self, Align, Layout, RichText, Sense, Ui, vec2};

use super::Settings;
use super::wifi::problem;
use crate::i18n::tr;
use crate::sync_host::guests::Role;
use crate::sync_host::nearby::Device;
use crate::sync_host::nearby_follow::NearbyView;
use crate::sync_host::peers::Link;
use crate::sync_host::pending::{Answer, Request};
use crate::sync_host::roles;
use crate::sync_host::settings::parse_device;
use crate::sync_host::{DeviceView, Handle, SyncHost, View, overall, texts};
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
            host.add_as = None;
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
    let chosen = s.fades_sync.flowing();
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
        // Between two rounds of a sync that goes on it is syncing too.
        let syncing = view.working() || live.transfer.on();
        device_card(ui, s, handle, d, &live, (chosen, syncing), now);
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

/// What a device's status says, as an ink: up to date is good, syncing is
/// the accent, offline and paused are faint, and a sync that is off is dim.
pub(super) fn status_ink(d: &DeviceView, chosen: bool, syncing: bool, audio: bool) -> Ink {
    if d.paused || d.state.link == Link::Offline {
        Ink::Faint
    } else if !chosen {
        Ink::Dim
    } else if audio || syncing || !d.state.up_to_date {
        Ink::Accent
    } else {
        Ink::Good
    }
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
    if let Some(answer) = answer {
        let next = handle
            .borrow_mut()
            .answer_request(request.id, answer, &s.fades_sync);
        if let Some(next) = next {
            s.fades_sync = next;
        }
    }
}

/// When the roles differ: what the other side says, and on one of own
/// devices the one button that makes it someone else's here too.
fn roles_row(ui: &mut Ui, s: &mut Settings, handle: &Handle, d: &DeviceView, name: &str) {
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
        s.fades_sync = s.fades_sync.with_role_matched(&d.id);
        handle
            .borrow_mut()
            .note(format!("{} {name}", tr("Made someone else's:")));
    }
}

fn device_card(
    ui: &mut Ui,
    s: &mut Settings,
    handle: &Handle,
    d: &DeviceView,
    live: &Live,
    (chosen, syncing): (bool, bool),
    now: SystemTime,
) {
    let audio = live.audio;
    let t = crate::theme::get(ui.ctx());
    let name = texts::shown_name(&d.name, &d.id);
    let open = ui
        .ctx()
        .data(|m| m.get_temp::<String>(open_id()))
        .as_deref()
        == Some(d.id.as_str());
    let line = if d.guest.is_some() {
        format!(
            "{} · {} · {}",
            tr("Someone else"),
            texts::connection(d),
            texts::guest_line(d)
        )
    } else if d.roles_differ.is_some() {
        format!("{} · {}", tr("Roles differ"), texts::connection(d))
    } else {
        format!(
            "{} · {}",
            texts::connection(d),
            texts::device_line(d, chosen, audio, syncing, now)
        )
    };
    let ink = if d.roles_differ.is_some() {
        Ink::Danger
    } else if d.guest.is_some() {
        guest_ink(d)
    } else {
        status_ink(d, chosen, syncing, audio.is_some())
    };
    let frame = crate::theme::card(&t);
    let frame = if open {
        frame.stroke(egui::Stroke::new(crate::theme::BORDER, t.accent))
    } else {
        frame
    };
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let head = header(ui, d, &name, &line, ink);
        if head.clicked() {
            let next = if open { String::new() } else { d.id.clone() };
            ui.ctx().data_mut(|m| m.insert_temp(open_id(), next));
        }
        roles_row(ui, s, handle, d, &name);
        if !d.paused {
            transfer_rows(ui, &live.transfer);
        }
        if open {
            ui.add_space(Space::S);
            super::fades_sync_share::section(ui, s, handle, d, &name);
            super::fades_sync_guest::section(ui, s, handle, d, &name);
            ui.add_space(Space::S);
            details(ui, s, d, now);
            footer(ui, s, handle, d, &name);
        }
    });
    ui.add_space(Space::S);
}

/// The header row, the whole of it a click that opens or closes the card:
/// the state dot and the name, the status right-aligned in its ink (under
/// the name when the two do not fit one row).
fn header(ui: &mut Ui, d: &DeviceView, name: &str, line: &str, ink: Ink) -> egui::Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let wide = |ui: &Ui, text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font.clone(), Ink::Text.color())
            .size()
            .x
    };
    let spacing = ui.spacing().item_spacing.x;
    let need = wide(ui, name) + wide(ui, line) + ui.spacing().interact_size.y + 4.0 * spacing;
    let side_by_side = need <= ui.available_width();
    let shown = ui.scope(|ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            state_dot(ui, !d.paused && d.state.link != Link::Offline);
            ui.label(RichText::new(name).strong());
            if side_by_side {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(crate::toolkit::ink::rich(line, ink));
                });
            }
        });
        if !side_by_side {
            ui.add(egui::Label::new(crate::toolkit::ink::rich(line, ink)).wrap());
        }
    });
    let key = egui::Id::unique(("fades-sync-device-head", &d.id));
    let head = ui.interact(shown.response.rect, key, Sense::click());
    head.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    head.on_hover_cursor(egui::CursorIcon::PointingHand)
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

/// A line of the expanded card: the label on the left, the value right.
fn row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        text::note(ui, tr(label));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(value);
        });
    });
}

/// The footer of the open card: Rename, Pause or Resume, Remove (which asks
/// first).
fn footer(ui: &mut Ui, s: &mut Settings, handle: &Handle, d: &DeviceView, name: &str) {
    ui.add_space(Space::S);
    ui.horizontal_wrapped(|ui| {
        name_cell(ui, s, d);
        let pause = if d.paused { "Resume" } else { "Pause" };
        if text_button(ui, pause).clicked() {
            s.fades_sync = s.fades_sync.with_paused(&d.id, !d.paused);
            handle.borrow_mut().note(format!("{} {name}", tr(pause)));
        }
        if text_button(ui, "Remove").clicked() {
            handle.borrow_mut().scope.forget = Some((
                d.id.clone(),
                name.to_owned(),
                crate::modal::Ask::destructive(
                    "Remove device",
                    format!(
                        "{} {name}? {}",
                        tr("Remove"),
                        if d.guest.is_some() {
                            tr("It stops sharing with this device. What it already received stays with it.")
                        } else {
                            tr("It stops syncing with this device. Its tracks and lists already here stay.")
                        }
                    ),
                    "Remove",
                    (),
                ),
            ));
        }
    });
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

/// The open card's body: what is known of the device as label and value
/// rows (connection, when it was last seen and last up to date, its short
/// ID), the full ID, the last error, and under Advanced the optional address.
fn details(ui: &mut Ui, s: &mut Settings, d: &DeviceView, now: SystemTime) {
    let since =
        |at: SystemTime| crate::wifi_sync::rules::ago(now.duration_since(at).unwrap_or_default());
    row(ui, "Connection", texts::connection(d));
    if let Some(at) = d.state.last_seen.filter(|_| d.state.link == Link::Offline) {
        row(ui, "Last seen", &since(at));
    }
    if let Some(at) = d.state.synced_at {
        row(ui, "Up to date", &since(at));
    }
    let short: String = d.id.chars().take(7).collect();
    row(ui, "ID", &short);
    ui.add(egui::Label::new(RichText::new(&d.id).monospace().small().weak()).wrap());
    if let Some(why) = d.state.problem.as_ref().filter(|_| !d.paused) {
        ui.label(crate::toolkit::ink::rich(
            format!("{} {why}", tr("Last error:")),
            Ink::Danger,
        ));
    }
    address_fold(ui, s, d);
}

/// The name being typed for device `id` (Rename), kept in egui's memory.
pub(super) fn rename_id(id: &str) -> egui::Id {
    egui::Id::unique(("fades-sync-rename", id))
}

/// The address being typed for device `id`, and why the last one was
/// refused, kept in egui's memory.
fn address_id(id: &str) -> egui::Id {
    egui::Id::unique(("fades-sync-address", id))
}

/// Rename, or the field to rename while it is open: Enter or leaving the
/// field keeps the name, Escape keeps the old one, empty brings back the
/// name the device gives itself.
fn name_cell(ui: &mut Ui, s: &mut Settings, d: &DeviceView) {
    let key = rename_id(&d.id);
    let Some(mut typed) = ui.ctx().data(|m| m.get_temp::<String>(key)) else {
        if text_button(ui, "Rename")
            .on_hover_text(tr("Empty: the name the device gives itself."))
            .clicked()
        {
            ui.ctx().data_mut(|m| m.insert_temp(key, d.name.clone()));
        }
        return;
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
}

/// Advanced, folded: the optional address the device is tried at first.
fn address_fold(ui: &mut Ui, s: &mut Settings, d: &DeviceView) {
    egui::CollapsingHeader::new(tr("Advanced"))
        .id_salt(("fades-sync-device-advanced", &d.id))
        .show(ui, |ui| {
            let key = address_id(&d.id);
            let (mut typed, refused) = ui
                .ctx()
                .data(|m| m.get_temp::<(String, Option<String>)>(key))
                .unwrap_or_else(|| (d.address.clone(), None));
            let field = ui
                .horizontal_wrapped(|ui| {
                    ui.label(tr("Address"));
                    ui.add(
                        egui::TextEdit::singleline(&mut typed)
                            .hint_text(tr("Found automatically"))
                            .desired_width(Width::WIDE.min(ui.available_width())),
                    )
                })
                .inner;
            let refused = if field.lost_focus() {
                match s.fades_sync.with_address(&d.id, &typed) {
                    Ok(next) => {
                        s.fades_sync = next;
                        typed =
                            crate::sync_host::settings::clean_address(&typed).unwrap_or_default();
                        None
                    }
                    Err(why) => Some(why),
                }
            } else {
                refused
            };
            if let Some(why) = &refused {
                problem(ui, tr(why));
            }
            text::note(
                ui,
                tr(
                    "Optional. Empty: found through discovery and relays. A host or IP address, \
                 with an optional :port, is tried first; discovery and relays still help.",
                ),
            );
            ui.ctx().data_mut(|m| m.insert_temp(key, (typed, refused)));
        });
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

/// Whose device is being added, above the ways to add one: a nearby row
/// adds at a tap, so the choice comes first.
fn role_choice(ui: &mut Ui, chosen: &mut Option<Role>) {
    ui.horizontal_wrapped(|ui| {
        for (role, label) in [
            (Role::Me, "My own device"),
            (Role::Someone, "Someone else's"),
        ] {
            let on = *chosen == Some(role);
            let button = ui.add(Button::new(tr(label)).lit(on));
            button.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, tr(label))
            });
            if button.clicked() {
                *chosen = Some(role);
            }
        }
    });
    popup::hint(ui, chosen.map_or(CHOOSE_ROLE, Role::explains));
}

/// What the Add device dialog says until whose device it is was picked.
const CHOOSE_ROLE: &str = "Choose whose device it is.";

/// The Add device dialog, while open: whose device it is, and its ID (typed,
/// pasted, scanned on iOS, or picked nearby); Add device (Enter) lists it,
/// Cancel (Esc) closes.
pub(super) fn add_dialog(ctx: &egui::Context, s: &mut Settings, handle: &Handle) {
    let mut host = handle.borrow_mut();
    if !host.scope.adding {
        return;
    }
    take_id(ctx, &mut host);
    let ready = !host.typed_id.trim().is_empty() && host.add_as.is_some();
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
            role_choice(ui, &mut host.add_as);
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
        add_nearby(s, &mut host, &device);
        return;
    }
    match shown.answer {
        Some(popup::Answer::Primary) => add(s, &mut host),
        Some(popup::Answer::Cancel) => {
            host.scope.adding = false;
            host.typed_id.clear();
            host.notice = None;
        }
        Some(popup::Answer::Extra(_)) | None => {}
    }
}

/// Lists the typed device in the chosen role, or says why not (the dialog
/// stays open).
fn add(s: &mut Settings, host: &mut SyncHost) {
    let added = host
        .device_id()
        .ok_or_else(|| tr("This device has no ID yet.").to_owned())
        .and_then(|own| {
            let role = host.add_as.ok_or_else(|| CHOOSE_ROLE.to_owned())?;
            let id = parse_device(&host.typed_id)?;
            s.fades_sync.with_role(role, id, "", own)
        });
    match added {
        Ok(next) => {
            s.fades_sync = next;
            let short: String = host.typed_id.trim().chars().take(7).collect();
            let said = match host.add_as {
                Some(Role::Someone) => "Added as someone else's:",
                _ => "Added",
            };
            host.note(format!("{} {short}", tr(said)));
            host.typed_id.clear();
            host.notice = None;
            host.scope.adding = false;
        }
        Err(why) => host.notice = Some(tr(&why).to_owned()),
    }
}

/// The devices found nearby: a row each (name and the start of its ID), and
/// what to do when there is none. The device picked, if one was.
fn nearby_list(ui: &mut Ui, nearby: &NearbyView) -> Option<Device> {
    ui.add_space(Space::S);
    text::caption(ui, tr("Nearby"));
    let mut picked = None;
    for d in &nearby.devices {
        let name = if d.name.is_empty() {
            tr("Fades device")
        } else {
            &d.name
        };
        let label = format!("{name} · {}", d.id.short_text());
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

/// Lists the device picked from the nearby list, trying the address it was
/// heard at first; it is asked to accept. The dialog stays open with the
/// reason when it cannot be listed.
fn add_nearby(s: &mut Settings, host: &mut SyncHost, device: &Device) {
    let typed = std::mem::replace(&mut host.typed_id, device.id.to_string());
    add(s, host);
    if host.scope.adding {
        host.typed_id = typed;
        return;
    }
    if !device.address.is_empty()
        && let Ok(next) = s
            .fades_sync
            .with_address(&device.id.to_string(), &device.address)
    {
        s.fades_sync = next;
    }
}
