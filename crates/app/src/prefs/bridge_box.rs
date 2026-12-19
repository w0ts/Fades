//! The Controller Manager's bridge box rows, while a box is connected: its
//! firmware, and installing the one that comes with the app (not on iOS,
//! which has no way to reach the box's loader).

use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::Ui;
use fades_control::tunnel::firmware::{self, BUNDLED_VERSION, Offer};

use crate::i18n::tr;
use crate::toolkit::{Space, page, text};

/// An install on its way, or just ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Install {
    Running { done: usize, total: usize },
    Done,
    Failed(String),
}

#[derive(Default)]
pub(super) struct BridgeBox {
    install: Option<Arc<Mutex<Install>>>,
}

pub(super) fn version_text(v: [u8; 3]) -> String {
    format!("{}.{}.{}", v[0], v[1], v[2])
}

/// The line under the title: the box's firmware, next to the app's.
pub(super) fn state_line(on_box: [u8; 3]) -> String {
    let have = version_text(on_box);
    match firmware::offer(on_box) {
        Offer::Update => format!(
            "{} {have}; {} {}",
            tr("Firmware"),
            tr("this version of Fades comes with"),
            version_text(BUNDLED_VERSION)
        ),
        Offer::Current => format!("{} {have} {}", tr("Firmware"), tr("(up to date)")),
        Offer::Newer => format!(
            "{} {have} {}",
            tr("Firmware"),
            tr("(newer than this version of Fades)")
        ),
    }
}

/// The share of the install done, for its progress line.
pub(super) fn share(install: &Install) -> Option<f32> {
    match *install {
        Install::Running { done, total } if total > 0 =>
        {
            #[expect(clippy::cast_precision_loss, reason = "a few hundred blocks at most")]
            Some(done as f32 / total as f32)
        }
        Install::Running { .. } => None,
        Install::Done | Install::Failed(_) => Some(1.0),
    }
}

pub(super) fn rows(ui: &mut Ui, state: &mut BridgeBox) {
    let on_box = fades_control::tunnel::box_version();
    let install = state
        .install
        .as_ref()
        .map(|i| i.lock().unwrap_or_else(PoisonError::into_inner).clone());
    if on_box.is_none() && install.is_none() {
        return;
    }
    ui.add_space(Space::L);
    text::section_title(ui, tr("Bridge Box"));
    if let Some(v) = on_box {
        text::note(ui, state_line(v));
    }
    match &install {
        Some(i @ Install::Running { .. }) => {
            page::progress(ui, share(i));
            text::hint(
                ui,
                tr("Installing. Leave the box plugged in: it starts again by itself when done."),
            );
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        Some(Install::Done) => {
            text::note(
                ui,
                tr("Installed. The box started again with its new firmware."),
            );
        }
        Some(Install::Failed(why)) => {
            text::note(ui, format!("{} {why}", tr("The install did not finish:")));
        }
        None => {}
    }
    let running = matches!(install, Some(Install::Running { .. }));
    let wanted = on_box.is_some_and(|v| firmware::offer(v) == Offer::Update)
        || matches!(install, Some(Install::Failed(_)));
    if wanted && !running {
        install_button(ui, state);
    }
}

#[cfg(not(target_os = "ios"))]
fn install_button(ui: &mut Ui, state: &mut BridgeBox) {
    let label = format!(
        "{} {}",
        tr("Install Firmware"),
        version_text(BUNDLED_VERSION)
    );
    let pressed = ui
        .add(crate::toolkit::Button::new(&label))
        .on_hover_text(tr(
            "The box restarts to take it: the controllers behind it stop for a few seconds.",
        ))
        .clicked();
    if pressed {
        state.install = Some(start_install(ui.ctx().clone()));
    }
}

#[cfg(target_os = "ios")]
fn install_button(ui: &mut Ui, _state: &mut BridgeBox) {
    text::hint(
        ui,
        tr("To install the newer firmware, plug the box into a computer with Fades."),
    );
}

#[cfg(not(target_os = "ios"))]
fn start_install(ctx: eframe::egui::Context) -> Arc<Mutex<Install>> {
    use fades_control::tunnel::flash::{self, Step};
    let install = Arc::new(Mutex::new(Install::Running { done: 0, total: 0 }));
    let shared = Arc::clone(&install);
    let set = move |to: Install| {
        *shared.lock().unwrap_or_else(PoisonError::into_inner) = to;
        ctx.request_repaint();
    };
    let spawned = std::thread::Builder::new()
        .name("bridge box install".into())
        .spawn(move || {
            let result = flash::flash(firmware::BUNDLED_HEX, |step| {
                if let Step::Writing(done, total) = step {
                    set(Install::Running { done, total });
                }
            });
            match result {
                Ok(()) => {
                    log::info!(
                        "bridge box: firmware {} installed",
                        version_text(BUNDLED_VERSION)
                    );
                    set(Install::Done);
                }
                Err(why) => {
                    log::warn!("bridge box: the firmware install failed: {why}");
                    set(Install::Failed(why));
                }
            }
        });
    if let Err(e) = spawned {
        *install.lock().unwrap_or_else(PoisonError::into_inner) = Install::Failed(e.to_string());
    }
    install
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_says_what_the_box_has_next_to_the_app() {
        assert!(state_line([0, 1, 0]).contains("comes with"));
        assert!(state_line(BUNDLED_VERSION).contains("up to date"));
        assert!(state_line([9, 9, 9]).contains("newer"));
    }

    #[test]
    fn the_progress_follows_the_blocks() {
        assert_eq!(share(&Install::Running { done: 0, total: 0 }), None);
        assert_eq!(share(&Install::Running { done: 5, total: 10 }), Some(0.5));
        assert_eq!(share(&Install::Done), Some(1.0));
    }
}
