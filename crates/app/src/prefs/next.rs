//! Preferences ▸ Library ▸ Next: how the matches are filtered and ranked,
//! what a load from them does (AUTO's transition length), and the
//! similarity model.

use eframe::egui::{self, RichText, Ui};

use super::search;
use super::settings::Settings;
use crate::automation::RAMP_BARS;
use crate::i18n::tr;
use crate::matching::settings::MAX_BPM_WINDOW;
use crate::select::select;
use crate::sound_model::ModelDownload;
use crate::theme;

/// The similarity model's download, while there is one.
#[derive(Debug, Default)]
pub(super) struct Model {
    download: Option<ModelDownload>,
    error: Option<String>,
}

fn note(ui: &mut Ui, text: &str) {
    let faint = theme::get(ui.ctx()).text_faint;
    ui.horizontal(|ui| {
        ui.add_space(24.0);
        ui.add(egui::Label::new(RichText::new(tr(text)).small().color(faint)).wrap());
    });
}

pub(super) fn next(ui: &mut Ui, s: &mut Settings, model: &mut Model) {
    matching(ui, s);
    ui.add_space(12.0);
    automix(ui, s);
    ui.add_space(12.0);
    model.ui(ui);
}

fn matching(ui: &mut Ui, s: &mut Settings) {
    let m = &mut s.matching;
    ui.horizontal(|ui| {
        search::check(ui, &mut m.bpm_restrict, "Restrict BPM");
        ui.add_enabled_ui(m.bpm_restrict, |ui| {
            ui.add(egui::Slider::new(&mut m.bpm_window, 1..=MAX_BPM_WINDOW).show_value(false));
            let shown = if m.bpm_restrict {
                format!("±{}%", m.bpm_window)
            } else {
                "—".to_owned()
            };
            ui.label(shown);
        });
    });
    note(
        ui,
        "Only suggest tracks within this tempo window of the current track (doubled and halved tempos count). Off = match any tempo.",
    );
    search::check(ui, &mut m.harmonic_only, "Harmonic keys only");
    note(
        ui,
        "Hide tracks outside the current track's mixing set (same key, ±1 on the wheel, relative major/minor). Off = every key is suggested, with closer keys ranked higher.",
    );
    ui.horizontal(|ui| {
        search::title(ui, "Transpose up to:");
        ui.add(
            egui::DragValue::new(&mut m.shift_range)
                .range(1..=fades_library::matching::scores::MAX_SHIFT_RANGE)
                .suffix(tr(" semitones")),
        );
    });
    note(
        ui,
        "How far the Key card's \"Key-T\" mode may shift a deck's key to make a track fit. A semitone is seven places round the wheel; each one costs a little, so a track that already fits still wins. Loading a match sets the deck's key shift.",
    );
}

fn automix(ui: &mut Ui, s: &mut Settings) {
    ui.horizontal(|ui| {
        search::title(ui, "Transition length:");
        let bars = &mut s.automation.ramp_bars;
        select("transition-length", format!("{bars} {}", tr("bars"))).options(
            ui,
            bars,
            RAMP_BARS.map(|b| (b, format!("{b} {}", tr("bars")))),
        );
    })
    .response
    .on_hover_text(tr(
        "Duration of the AutoMix volume ramp, measured in bars and timed to the current master tempo.",
    ));
    note(
        ui,
        "Select the AutoMix mode with the AUTO button over the Next list. It acts only on tracks loaded from there.",
    );
}

impl Model {
    /// The similarity model: its download, or that it is there.
    fn ui(&mut self, ui: &mut Ui) {
        if let Some(result) = self.download.as_ref().and_then(ModelDownload::poll) {
            self.download = None;
            self.error = result.err();
        }
        if let Some(download) = &self.download {
            ui.horizontal(|ui| {
                ui.add(
                    egui::ProgressBar::new(download.fraction())
                        .desired_width(160.0)
                        .text(tr("Downloading the similarity model")),
                );
                if ui.small_button(tr("Cancel")).clicked() {
                    download.cancel();
                }
            });
            return;
        }
        if crate::sound_model::installed() {
            search::title(
                ui,
                "Similarity model installed: analysed tracks get their sound.",
            );
            return;
        }
        let size = fades_separate::embed::MODEL_SIZE / 1_000_000;
        if ui
            .button(format!("{} ({size} MB)", tr("Download the Similarity Model")))
            .on_hover_text(tr(
                "Lets the Similarity card rank tracks that sound like the playing one. Tracks get their sound when they are analysed.",
            ))
            .clicked()
        {
            self.error = None;
            self.download = Some(ModelDownload::start(ui.ctx()));
        }
        if let Some(e) = &self.error {
            let danger = theme::get(ui.ctx()).danger;
            ui.colored_label(danger, format!("{} {e}", tr("Download failed:")));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::matching::MatchSettings;

    #[test]
    fn the_defaults_are_the_reference_ones() {
        let m = MatchSettings::default();
        assert!(!m.bpm_restrict, "any tempo out of the box");
        assert_eq!(m.bpm_window, 10);
        assert!(!m.harmonic_only);
        assert_eq!(m.shift_range, 3);
        assert!(m.tempo_window().abs() < f64::EPSILON);
    }
}
