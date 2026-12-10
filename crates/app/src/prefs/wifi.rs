//! The Fades Share page of Preferences: what other people send to this
//! device. The logic is `crate::wifi_sync`; this only draws it. (This
//! person's own devices are the Fades Sync page, `prefs/fades_sync.rs`.)

use std::time::Duration;

use eframe::egui::{RichText, Ui};

use super::Settings;
use super::wifi_receive;
use crate::wifi_sync::Handle;

/// How often the section redraws while something is running.
const REFRESH: Duration = Duration::from_millis(250);

/// The Fades Share page: what other people send to this device.
pub(super) fn share_section(ui: &mut Ui, s: &mut Settings, handle: Option<&Handle>) {
    let Some(handle) = handle else {
        wifi_receive::titles(ui);
        return;
    };
    let view = handle.borrow().view();
    if let Some(error) = &view.error {
        problem(ui, error);
    }
    wifi_receive::section(ui, s, handle, &view);
    if view.busy {
        ui.ctx().request_repaint_after(REFRESH);
    }
}

pub(super) fn problem(ui: &mut Ui, text: &str) {
    let danger = crate::theme::get(ui.ctx()).danger;
    ui.label(RichText::new(text).color(danger));
}
