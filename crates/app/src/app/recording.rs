use eframe::egui::Ui;

use crate::i18n::tr;
use crate::modal::{self, Ask};
use crate::recorder::Options;
use crate::{App, theme, widgets};

impl App {
    /// Where recordings go.
    pub(crate) fn recordings_dir(&self) -> std::path::PathBuf {
        crate::storage::folders::recordings(&self.settings)
    }

    fn recorder_options(&self) -> Options {
        Options {
            dir: self.recordings_dir(),
            // No prefix and no splitting of its own: a file only ends at the
            // WAV size limit.
            prefix: String::new(),
            split_mb: u32::MAX,
            format: self.settings.recording_format,
        }
    }

    pub(crate) fn toggle_recording(&mut self) {
        if self.recorder.recording() {
            self.finish_recording();
            return;
        }
        let Ok(engine) = &self.engine else {
            return;
        };
        let rate = engine.info().sample_rate;
        if let Err(away) = crate::storage::folders::ready(&self.settings) {
            crate::toast::error(away.clone());
            self.recorder.set_error(away);
            return;
        }
        match self.recorder.start(rate, &self.recorder_options()) {
            Ok(tap) => {
                self.outbox.push(tap);
                self.start_track_list();
            }
            Err(e) => {
                crate::toast::error(format!("Cannot record: {e}"));
                self.recorder.set_error(format!("Cannot record: {e}"));
            }
        }
    }

    /// What the REC button and the keyboard ask for: with the setting on,
    /// a question first; controllers call `toggle_recording` at once (a
    /// button press must not wait on a dialog the DJ may not see).
    pub(crate) fn request_recording_toggle(&mut self) {
        if !self.settings.confirm_recording {
            self.toggle_recording();
            return;
        }
        let stopping = self.recorder.recording();
        let seconds = stopping.then(|| self.recorder.status().seconds);
        self.rec_ask = Some((
            record_ask(
                "Recording",
                ("Start recording?", "Stop recording?"),
                seconds,
            ),
            stopping,
        ));
    }

    /// Shows the REC question; it closes itself when the recording
    /// changed state meanwhile (an error stopped it).
    pub(crate) fn recording_prompt(&mut self, ctx: &eframe::egui::Context) {
        let running = self.recorder.recording();
        if show_record_ask(ctx, &mut self.rec_ask, running) {
            self.toggle_recording();
        }
    }

    pub(crate) fn finish_recording(&mut self) {
        if self.recorder.recording() {
            let state = self.engine_state();
            self.list_recorded_tracks(&state);
            let untap = self.recorder.stop();
            self.outbox.push(untap);
        }
        self.poll_recorder();
    }

    pub(crate) fn poll_recorder(&mut self) {
        if self.recorder.ended() {
            let why = self.recorder.status().error.unwrap_or_default();
            crate::toast::error(format!("{} {why}", tr("The recording stopped:")));
            // Its files so far are kept and listed; REC goes off.
            self.finish_recording();
            return;
        }
        let files = self.recorder.take_finished();
        if !files.is_empty() {
            self.browser.add_recordings(&files);
        }
    }

    pub(crate) fn set_recording_gain(&mut self, knob: f32) {
        self.settings.recording_gain = knob.clamp(0.0, 1.0);
        self.recorder.set_gain(self.settings.recording_gain);
    }

    pub(crate) fn load_last_recording(&mut self, deck: usize) {
        if let Some(path) = self.recorder.last.clone() {
            self.open_file(deck, path);
        }
    }

    /// REC with the time recorded, in the master section. A failed
    /// recording shows its error on hover and a warning sign.
    pub(crate) fn rec_button(&mut self, ui: &mut Ui, t: &theme::Theme) {
        self.rec_button_sized(ui, t, false);
    }

    /// The REC button; `small` for a slot too narrow for the time: the dot
    /// alone (the hint tells the time).
    pub(crate) fn rec_button_sized(&mut self, ui: &mut Ui, t: &theme::Theme, small: bool) {
        let status = self.recorder.status();
        let recording = self.recorder.recording();
        if recording {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        let hint = status.error.clone().unwrap_or_else(|| {
            status.file.as_ref().map_or_else(
                || tr("Record the mix").to_owned(),
                |f| {
                    format!(
                        "Recording to {} · {}",
                        f.display(),
                        clock_text(status.seconds)
                    )
                },
            )
        });
        let mark = if status.error.is_some() { "⚠" } else { "●" };
        let (label, widest) = if small {
            (mark.to_owned(), mark.to_owned())
        } else {
            (
                format!("{mark} {}", clock_text(status.seconds)),
                format!("{mark} {WIDEST_CLOCK}"),
            )
        };
        if widgets::toggle_steady(ui, (&label, &widest), recording, t.danger)
            .on_hover_text(hint)
            .clicked()
        {
            self.request_recording_toggle();
        }
    }
}

/// The question before a recorder starts or stops: `start`, or `stop`
/// with the time recorded when `seconds` is given (it runs). REC's and
/// SET's.
pub(super) fn record_ask(
    title: &str,
    (start, stop): (&str, &str),
    seconds: Option<f64>,
) -> Ask<()> {
    match seconds {
        Some(seconds) => {
            let text = format!("{} {} {}", tr(stop), clock_text(seconds), tr("recorded"));
            Ask::new(title, text)
                .cancel("Keep Recording")
                .button("Stop and Save", ())
        }
        None => Ask::new(title, tr(start))
            .cancel("Cancel")
            .button("Record", ()),
    }
}

/// Shows a recorder's question (and whether it asked to stop); true once
/// it was answered yes. It closes itself when the recorder changed state
/// meanwhile (`running`: an error or another way stopped it).
pub(super) fn show_record_ask(
    ctx: &eframe::egui::Context,
    asking: &mut Option<(Ask<()>, bool)>,
    running: bool,
) -> bool {
    let Some((ask, stopping)) = asking.take() else {
        return false;
    };
    if stopping != running {
        return false;
    }
    let mut slot = Some(ask);
    if modal::show(ctx, &mut slot).is_some() {
        return true;
    }
    *asking = slot.map(|ask| (ask, stopping));
    false
}

/// As wide as any time of `clock_text`: what a button with one keeps room
/// for.
pub(super) const WIDEST_CLOCK: &str = "00:00";

/// Seconds recorded as hours, minutes and seconds.
/// M:SS for the first hour, then H:MM.
pub(super) fn clock_text(seconds: f64) -> String {
    let secs = seconds as u64;
    if secs < 3600 {
        format!("{}:{:02}", secs / 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 3600, secs / 60 % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::clock_text;

    #[test]
    fn the_rec_clock_shows_minutes_then_hours() {
        assert_eq!(clock_text(0.0), "0:00");
        assert_eq!(clock_text(75.4), "1:15");
        assert_eq!(clock_text(3599.0), "59:59");
        assert_eq!(clock_text(3600.0 + 25.0 * 60.0), "1:25");
    }
}
