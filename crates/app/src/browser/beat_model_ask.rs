//! The beat model on its first use: "Analyse beat grid" or "Analyse harder"
//! without the model asks before downloading it, as Generate Stems asks for
//! the separation model. The download is checked by its SHA-256
//! ([`crate::model_bundle`]) and shows its progress with the background
//! jobs; the tracks asked for go on once the model is there.

use eframe::egui::{self, Ui};

use super::Browser;
use crate::activity::Level;
use crate::i18n::tr;
use crate::model_bundle::ModelDownload;
use crate::toolkit::popup::{self, Answer, Popup};
use crate::toolkit::{Button, Space, Width};

/// The tracks waiting for the beat model, and its download.
#[derive(Debug, Default)]
pub(super) struct BeatModelAsk {
    /// The tracks asked for, and whether "Analyse harder" asked.
    waiting: Option<(Vec<i64>, bool)>,
    /// The question is on screen.
    asking: bool,
    download: Option<ModelDownload>,
}

impl Browser {
    /// `tracks` need the beat model, which is not there: asks to download
    /// it, or, while it downloads, they wait for it instead of the tracks
    /// asked for before.
    pub(super) fn ask_beat_model(&mut self, tracks: &[i64], harder: bool) {
        let ask = &mut self.beat_model_ask;
        ask.waiting = Some((tracks.to_vec(), harder));
        ask.asking = ask.download.is_none();
    }

    /// The question about downloading the beat model, while it is asked.
    pub(crate) fn beat_model_dialog(&mut self, ctx: &egui::Context) {
        if !self.beat_model_ask.asking {
            return;
        }
        let item = crate::beat_model::item();
        let answer = Popup::new("beat-model", "Flexible Beat Grids")
            .cancel("Cancel")
            .primary("Download")
            .show(ctx, |ui| {
                popup::lead(
                    ui,
                    &format!(
                        "{} ({} MB), {}",
                        tr("The beat grid analysis needs the beat model"),
                        item.size / 1_000_000,
                        tr("downloaded once from the Fades releases on GitHub.")
                    ),
                );
                ui.add_space(Space::S);
                popup::hint(ui, &format!("Saved to {}", item.path.display()));
            })
            .answer;
        if let Some(answer) = answer {
            self.answer_beat_model(answer, ctx);
        }
    }

    /// The answer to the question: Download starts it, anything else lets
    /// the waiting tracks go.
    pub(crate) fn answer_beat_model(&mut self, answer: Answer, ctx: &egui::Context) {
        let ask = &mut self.beat_model_ask;
        ask.asking = false;
        if answer == Answer::Primary {
            ask.download = Some(ModelDownload::start(vec![crate::beat_model::item()], ctx));
        } else {
            ask.waiting = None;
        }
    }

    /// Follows the download; once the model is there, the waiting tracks
    /// go to the analysis. With the feature switched off they stop waiting.
    pub(super) fn poll_beat_model(&mut self) {
        if let Some(result) = self
            .beat_model_ask
            .download
            .as_ref()
            .and_then(ModelDownload::poll)
        {
            self.beat_model_ask.download = None;
            match result {
                Ok(()) => {
                    self.beat_grids.model = crate::beat_model::usable();
                    self.activity
                        .push(Level::Done, tr("Beat model downloaded").to_owned());
                }
                Err(e) => {
                    self.beat_model_ask.waiting = None;
                    self.activity.push(
                        Level::Error,
                        format!("{} {e}", tr("Beat model not downloaded:")),
                    );
                }
            }
        }
        if !self.beat_grids.on {
            self.beat_model_ask.waiting = None;
            self.beat_model_ask.asking = false;
            return;
        }
        let ask = &self.beat_model_ask;
        if ask.asking || ask.download.is_some() || !self.beat_grids.ready() {
            return;
        }
        if let Some((tracks, harder)) = self.beat_model_ask.waiting.take() {
            if harder {
                self.analyse_harder(&tracks);
            } else {
                self.analyse_beat_grids(&tracks);
            }
        }
    }

    /// The download's progress, with the background jobs.
    pub(super) fn beat_model_status(&mut self, ui: &mut Ui) {
        let Some(download) = &self.beat_model_ask.download else {
            return;
        };
        if ui.add(Button::new(tr("Cancel"))).clicked() {
            download.cancel();
        }
        let done = download.fraction();
        let bar = ui.add(
            egui::ProgressBar::new(done)
                .desired_width(Width::FIELD)
                .text(format!(
                    "{} {:.0}%",
                    tr("Downloading the beat model"),
                    100.0 * done
                )),
        );
        self.activity_toggle(&bar);
    }

    #[cfg(test)]
    pub(crate) fn beat_model_asked(&self) -> bool {
        self.beat_model_ask.asking
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::beat_grid_queue::BeatGridQueue;

    fn browser_with_track() -> (Browser, i64, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("fades-beat-ask-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("song.wav");
        std::fs::write(&file, b"RIFF....WAVE").unwrap();
        let mut b = Browser::in_memory();
        let id = b.add_files(std::slice::from_ref(&file))[0];
        b.ctx = Some(egui::Context::default());
        (b, id, dir)
    }

    #[test]
    fn declining_lets_the_tracks_go_and_a_model_that_arrives_takes_them() {
        let (mut b, id, dir) = browser_with_track();
        b.beat_grids = BeatGridQueue::with_run(|_, _, _| Ok(None));
        b.beat_grids.on = true;
        b.analyse_beat_grids(&[id]);
        assert!(b.beat_model_asked(), "no model: the question");
        b.answer_beat_model(Answer::Cancel, &egui::Context::default());
        assert!(!b.beat_model_asked());
        b.beat_grids.model = Some(PathBuf::from("/models/beats.onnx"));
        b.poll_beat_model();
        assert!(b.beat_grids.poll().is_empty(), "declined: nothing waits");

        b.beat_grids.model = None;
        b.analyse_harder(&[id]);
        assert!(b.beat_model_asked());
        // The model arrives (as when its download ends) once answered.
        b.beat_model_ask.asking = false;
        b.beat_grids.model = Some(PathBuf::from("/models/beats.onnx"));
        b.poll_beat_model();
        assert!(b.beat_model_ask.waiting.is_none(), "the tracks went on");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn with_the_feature_off_nothing_is_asked_or_kept_waiting() {
        let (mut b, id, dir) = browser_with_track();
        b.analyse_beat_grids(&[id]);
        b.analyse_harder(&[id]);
        assert!(!b.beat_model_asked(), "off: no question");
        b.ask_beat_model(&[id], false);
        b.poll_beat_model();
        assert!(!b.beat_model_asked() && b.beat_model_ask.waiting.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
