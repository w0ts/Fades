use eframe::egui::Ui;

use crate::i18n::tr;
use crate::modal::{self, Ask};
use crate::recorder::Options;
use crate::{App, theme, widgets};

impl App {
    /// Where recordings go (the app's own folder on iPad).
    pub(crate) fn recordings_dir(&self) -> std::path::PathBuf {
        if cfg!(target_os = "ios") {
            crate::dirs::recordings()
        } else {
            self.settings.recordings_dir.clone()
        }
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
        match self.recorder.start(rate, &self.recorder_options()) {
            Ok(tap) => self.outbox.push(tap),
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
        let ask = if stopping {
            let text = format!(
                "{} {}",
                tr("Stop recording?"),
                tr_clock(self.recorder.status().seconds)
            );
            Ask::new("Recording", text)
                .cancel("Keep Recording")
                .button("Stop and Save", ())
        } else {
            Ask::new("Recording", tr("Start recording?"))
                .cancel("Cancel")
                .button("Record", ())
        };
        self.rec_ask = Some((ask, stopping));
    }

    /// Shows the REC question; it closes itself when the recording
    /// changed state meanwhile (an error stopped it).
    pub(crate) fn recording_prompt(&mut self, ctx: &eframe::egui::Context) {
        let Some((_, stopping)) = &self.rec_ask else {
            return;
        };
        if *stopping != self.recorder.recording() {
            self.rec_ask = None;
            return;
        }
        let Some((ask, stopping)) = self.rec_ask.take() else {
            return;
        };
        let mut slot = Some(ask);
        if modal::show(ctx, &mut slot).is_some() {
            self.toggle_recording();
        } else if let Some(ask) = slot {
            self.rec_ask = Some((ask, stopping));
        }
    }

    pub(crate) fn finish_recording(&mut self) {
        if self.recorder.recording() {
            let untap = self.recorder.stop();
            self.outbox.push(untap);
        }
        self.poll_recorder();
    }

    pub(crate) fn poll_recorder(&mut self) {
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
        let label = if small {
            mark.to_owned()
        } else {
            format!("{mark} {}", clock_text(status.seconds))
        };
        if widgets::toggle(ui, &label, recording, t.danger)
            .on_hover_text(hint)
            .clicked()
        {
            self.request_recording_toggle();
        }
    }
}

fn tr_clock(seconds: f64) -> String {
    format!("{} {}", clock_text(seconds), tr("recorded"))
}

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
