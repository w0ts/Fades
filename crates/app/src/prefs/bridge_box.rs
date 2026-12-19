//! The Controller Manager's bridge box rows, while a box is connected or an
//! install runs: its firmware, and installing the one that comes with the
//! app (not on iOS, which has no way to reach the box's loader).

use eframe::egui::Ui;
use fades_control::tunnel::firmware::{self, BUNDLED_VERSION, Offer};

use crate::bridge_box::{self, Install};
use crate::i18n::tr;
use crate::toolkit::{Space, text};

pub(super) fn rows(ui: &mut Ui) {
    let on_box = fades_control::tunnel::box_version();
    let install = bridge_box::install();
    if on_box.is_none() && install.is_none() {
        return;
    }
    ui.add_space(Space::L);
    text::section_title(ui, tr("Bridge Box"));
    if let Some(v) = on_box {
        text::note(ui, bridge_box::state_line(v));
    }
    if let Some(i) = &install {
        bridge_box::show(ui, i);
    }
    let wanted = on_box.is_some_and(|v| firmware::offer(v) == Offer::Update)
        || matches!(install, Some(Install::Failed(_)));
    if wanted && !bridge_box::installing() {
        install_button(ui);
    }
}

#[cfg(not(target_os = "ios"))]
fn install_button(ui: &mut Ui) {
    let label = format!(
        "{} {}",
        tr("Install Firmware"),
        bridge_box::version_text(BUNDLED_VERSION)
    );
    let pressed = ui
        .add(crate::toolkit::Button::new(&label))
        .on_hover_text(tr(
            "The box restarts to take it: the controllers behind it stop for a few seconds.",
        ))
        .clicked();
    if pressed {
        bridge_box::start_install(ui.ctx().clone());
    }
}

#[cfg(target_os = "ios")]
fn install_button(ui: &mut Ui) {
    text::hint(
        ui,
        tr("To install the newer firmware, plug the box into a computer with Fades."),
    );
}

/// The switch that leaves a controller's own link to a phone or tablet
/// unused, so that it is reached through the box only.
#[cfg(all(target_os = "ios", feature = "accessory"))]
pub(super) fn only_switch(ui: &mut Ui, s: &mut super::Settings) {
    ui.add_space(Space::L);
    super::search::check(ui, &mut s.bridge_box_only, "Bridge box only").on_hover_text(tr(
        "Controllers are reached through the bridge box only, never by their own link to this device.",
    ));
}

/// Nothing to switch where a controller has no link of its own to the device.
#[cfg(not(all(target_os = "ios", feature = "accessory")))]
pub(super) fn only_switch(_ui: &mut Ui, _s: &mut super::Settings) {}
