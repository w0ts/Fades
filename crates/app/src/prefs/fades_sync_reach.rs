//! The parts of the Fades Sync page about being found and finding: the
//! switch "Discoverable" (next to Sync), and the
//! one Diagnostics area at the bottom, folded: the log (with Copy log), the
//! few facts (port, what this device announced, why each device that is
//! not connected is not), the network switches and the rejected devices.
//! The words come from `crate::sync_host::reach` and the host's log.

use crate::toolkit::Space;
use crate::toolkit::text;
use std::time::SystemTime;

use eframe::egui::{self, RichText, Ui};

use super::Settings;
use super::search;
use crate::i18n::tr;
use crate::sync_host::settings::Feature;
use crate::sync_host::{Handle, View, texts};
use crate::wifi_sync::rules;

/// The tallest the log gets before it scrolls.
const LOG_HEIGHT: f32 = 240.0;

/// The switch, next to Sync in the banner.
pub(super) fn switch(ui: &mut Ui, s: &mut Settings) {
    let mut on = s.fades_sync.findable();
    let was = on;
    search::check_with(
        ui,
        &mut on,
        "discoverable",
        "discoverable listen announce pending accept request find name rename device",
    );
    if on != was {
        s.fades_sync = s.fades_sync.with_findable(on);
    }
}

/// Each network feature: its switch and the words search finds it by.
const FEATURES: [(Feature, &str, &str); 5] = [
    (
        Feature::Discovery,
        "Global discovery",
        "internet find announce server",
    ),
    (Feature::Relay, "Relays", "relay internet firewall"),
    (Feature::Nat, "Port forwarding", "nat upnp router pcp"),
    (
        Feature::Mdns,
        "Find devices on this network",
        "mdns bonjour local",
    ),
    (
        Feature::LocalDiscovery,
        "Broadcast discovery",
        "udp local broadcast",
    ),
];

/// Diagnostics, folded: the log, the facts, the switches, the rejected
/// devices. It replaces every other fold and status line of the page.
pub(super) fn diagnostics(ui: &mut Ui, s: &mut Settings, handle: &Handle, view: &View) {
    egui::CollapsingHeader::new(tr("Diagnostics"))
        .id_salt("fades-sync-diagnostics")
        .default_open(false)
        .show(ui, |ui| {
            log(ui, handle);
            ui.add_space(Space::L);
            facts(ui, view);
            ui.add_space(Space::L);
            features(ui, s, view);
            refused(ui, s);
        });
}

/// The one log, newest at the bottom, with Copy log.
fn log(ui: &mut Ui, handle: &Handle) {
    let host = handle.borrow();
    let log = host.log();
    ui.horizontal_wrapped(|ui| {
        crate::toolkit::text::caption(ui, tr("Log"));
        if ui
            .add_enabled(!log.is_empty(), egui::Button::new(tr("Copy log")))
            .clicked()
        {
            crate::clipboard::copy(ui.ctx(), &log.text());
        }
    });
    if log.is_empty() {
        text::note(ui, tr("Nothing yet."));
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("fades-sync-log")
        .max_height(LOG_HEIGHT)
        .auto_shrink([false, true])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for line in log.lines() {
                ui.add(egui::Label::new(RichText::new(line.shown()).monospace().small()).wrap());
            }
        });
}

/// The facts: the port, the last sync, what this device announced, and why
/// each device that is not connected is not.
fn facts(ui: &mut Ui, view: &View) {
    let small = |ui: &mut Ui, text: &str| {
        ui.add(egui::Label::new(RichText::new(text).small().weak()).wrap());
    };
    match view.listen_port {
        Some(port) => small(ui, &format!("{} {port}", tr("Listening on port"))),
        None => small(
            ui,
            tr("Not running: no device to sync with, and Discoverable is off."),
        ),
    }
    if let Some((at, text)) = &view.last_round {
        let when = rules::ago(SystemTime::now().duration_since(*at).unwrap_or_default());
        small(ui, &format!("{} {text}, {when}.", tr("Last sync:")));
    }
    for line in &view.this_device {
        small(ui, line);
    }
    for d in view.devices.iter().filter(|d| !d.why.is_empty()) {
        small(ui, &format!("{}:", texts::shown_name(&d.name, &d.id)));
        for line in &d.why {
            small(ui, &format!("  {line}"));
        }
    }
}

/// The network switches.
fn features(ui: &mut Ui, s: &mut Settings, view: &View) {
    crate::toolkit::text::caption(ui, tr("Network"));
    for (feature, title, also) in FEATURES {
        if view.ios && feature == Feature::LocalDiscovery {
            continue;
        }
        let mut on = s.fades_sync.feature_on(feature);
        if search::check_with(ui, &mut on, title, also).changed() {
            s.fades_sync = s.fades_sync.with_feature(feature, on);
        }
    }
}

/// The rejected devices, each with Unreject.
fn refused(ui: &mut Ui, s: &mut Settings) {
    if s.fades_sync.refused.is_empty() {
        return;
    }
    ui.add_space(Space::L);
    crate::toolkit::text::caption(ui, tr("Rejected devices"));
    let mut unreject = None;
    for r in &s.fades_sync.refused {
        ui.horizontal_wrapped(|ui| {
            let name = if r.name.is_empty() {
                "—"
            } else {
                r.name.as_str()
            };
            ui.label(name);
            ui.label(RichText::new(&r.id).monospace().small().weak());
            if ui.small_button(tr("Unreject")).clicked() {
                unreject = Some(r.id.clone());
            }
        });
    }
    if let Some(id) = unreject {
        s.fades_sync = s.fades_sync.without_refused(&id);
    }
}
