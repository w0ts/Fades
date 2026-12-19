//! Installing the bridge box firmware that comes with the app: one install
//! at a time for the whole app (there is one loader on the bus), followed by
//! the Preferences rows and the offer that pops up when a board shows up.

use std::sync::{Mutex, PoisonError};

use eframe::egui::Ui;
use fades_control::tunnel::firmware::{self, BUNDLED_VERSION, Offer};

use crate::i18n::tr;
use crate::toolkit::{page, text};

/// An install on its way, or just ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Install {
    /// No box answered: waiting for the user to press the board's button.
    PressButton,
    Running {
        done: usize,
        total: usize,
    },
    Done,
    Failed(String),
}

static INSTALL: Mutex<Option<Install>> = Mutex::new(None);

fn set(to: Option<Install>) {
    *INSTALL.lock().unwrap_or_else(PoisonError::into_inner) = to;
}

/// The install under way or last ended, if any.
pub(crate) fn install() -> Option<Install> {
    INSTALL
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

pub(crate) fn installing() -> bool {
    matches!(
        install(),
        Some(Install::PressButton | Install::Running { .. })
    )
}

pub(crate) fn version_text(v: [u8; 3]) -> String {
    format!("{}.{}.{}", v[0], v[1], v[2])
}

/// What the box has, next to what the app comes with.
pub(crate) fn state_line(on_box: [u8; 3]) -> String {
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
pub(crate) fn share(install: &Install) -> Option<f32> {
    match *install {
        Install::Running { done, total } if total > 0 =>
        {
            #[expect(clippy::cast_precision_loss, reason = "a few hundred blocks at most")]
            Some(done as f32 / total as f32)
        }
        Install::PressButton | Install::Running { .. } => None,
        Install::Done | Install::Failed(_) => Some(1.0),
    }
}

/// The install's progress and outcome, in a few lines.
pub(crate) fn show(ui: &mut Ui, install: &Install) {
    match install {
        Install::PressButton => {
            page::progress(ui, None);
            text::hint(
                ui,
                tr("Press the button on the board: the install starts as soon as it is pressed."),
            );
        }
        Install::Running { .. } => {
            page::progress(ui, share(install));
            text::hint(
                ui,
                tr("Installing. Leave the box plugged in: it starts again by itself when done."),
            );
        }
        Install::Done => {
            text::note(ui, tr("Installed. The box started with its new firmware."));
        }
        Install::Failed(why) => {
            text::note(ui, format!("{} {why}", tr("The install did not finish:")));
        }
    }
    if installing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Installs the firmware that comes with the app, on a thread of its own;
/// nothing when an install is already under way.
#[cfg(not(target_os = "ios"))]
pub(crate) fn start_install(ctx: eframe::egui::Context) {
    use fades_control::tunnel::flash::{self, Step};
    if installing() {
        return;
    }
    set(Some(Install::Running { done: 0, total: 0 }));
    let update = move |to: Install| {
        set(Some(to));
        ctx.request_repaint();
    };
    let spawned = std::thread::Builder::new()
        .name("bridge box install".into())
        .spawn(move || {
            let result = flash::flash(firmware::BUNDLED_HEX, |step| match step {
                Step::PressButton => update(Install::PressButton),
                Step::Writing(done, total) => update(Install::Running { done, total }),
                Step::Restarting | Step::Starting => {}
            });
            match result {
                Ok(()) => {
                    log::info!(
                        "bridge box: firmware {} installed",
                        version_text(BUNDLED_VERSION)
                    );
                    update(Install::Done);
                }
                Err(why) => {
                    log::warn!("bridge box: the firmware install failed: {why}");
                    update(Install::Failed(why));
                }
            }
        });
    if let Err(e) = spawned {
        set(Some(Install::Failed(e.to_string())));
    }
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
        assert_eq!(share(&Install::PressButton), None);
        assert_eq!(share(&Install::Running { done: 5, total: 10 }), Some(0.5));
        assert_eq!(share(&Install::Done), Some(1.0));
    }
}
