use eframe::egui::Ui;

use crate::i18n::tr;
use crate::recorder::Options;
use crate::{App, theme, widgets};

impl App {
    fn recorder_options(&self) -> Options {
        Options {
            dir: self.settings.recordings_dir.clone(),
            prefix: self.settings.recording_prefix.clone(),
            split_mb: self.settings.recording_split_mb,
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
        let status = self.recorder.status();
        let recording = self.recorder.recording();
        if recording {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        let hint = status.error.clone().unwrap_or_else(|| {
            status.file.as_ref().map_or_else(
                || tr("Record the mix").to_owned(),
                |f| format!("Recording to {}", f.display()),
            )
        });
        let mark = if status.error.is_some() { "⚠" } else { "●" };
        let label = format!("{mark} {}", clock_text(status.seconds));
        if widgets::toggle(ui, &label, recording, t.danger)
            .on_hover_text(hint)
            .clicked()
        {
            self.toggle_recording();
        }
    }
}

/// Seconds recorded as hours, minutes and seconds.
/// M:SS for the first hour, then H:MM.
fn clock_text(seconds: f64) -> String {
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
