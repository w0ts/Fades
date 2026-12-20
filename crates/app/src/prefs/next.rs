//! Preferences ▸ Next: how the matches are filtered and ranked,
//! what a load from them does (AUTO's transition length and style), and the
//! similarity model.

use crate::toolkit::text;
use crate::toolkit::{Space, Width};
use eframe::egui::{self, Ui};

use super::search;
use super::settings::Settings;
use crate::automation::{AutomationSettings, RAMP_BARS, Style};
use crate::i18n::tr;
use crate::matching::settings::MAX_BPM_WINDOW;
use crate::model_bundle::ModelDownload;
use crate::select::select;
use crate::theme;

/// The models' download, while there is one.
#[derive(Debug, Default)]
pub(super) struct Model {
    download: Option<ModelDownload>,
    error: Option<String>,
}

/// How far a note is set in from the controls it explains.
const INDENT: f32 = Space::PAGE;

pub(super) fn next(ui: &mut Ui, s: &mut Settings, model: &mut Model) {
    matching(ui, s);
    ui.add_space(Space::XL);
    automix(ui, s);
    ui.add_space(Space::XL);
    model.ui(ui);
}

/// The one slider of this page; `semitones` adds the unit and its value.
fn range_slider(ui: &mut Ui, value: &mut u8, range: std::ops::RangeInclusive<u8>, semitones: bool) {
    let slider = egui::Slider::new(value, range);
    ui.add(if semitones {
        slider.suffix(tr(" semitones"))
    } else {
        slider.show_value(false)
    });
}

fn matching(ui: &mut Ui, s: &mut Settings) {
    let m = &mut s.matching;
    ui.horizontal(|ui| {
        search::check(ui, &mut m.bpm_restrict, "Restrict BPM");
        ui.add_enabled_ui(m.bpm_restrict, |ui| {
            range_slider(ui, &mut m.bpm_window, 1..=MAX_BPM_WINDOW, false);
            let shown = if m.bpm_restrict {
                format!("±{}%", m.bpm_window)
            } else {
                "—".to_owned()
            };
            ui.label(shown);
        });
    });
    search::check(ui, &mut m.harmonic_only, "Harmonic keys only");
    text::hint_indented(
        ui,
        INDENT,
        tr(
            "Hide tracks outside the current track's mixing set (same key, ±1 on the wheel, relative major/minor). Off = every key is suggested, with closer keys ranked higher.",
        ),
    );
    ui.horizontal(|ui| {
        search::title(ui, "Transpose up to:");
        range_slider(
            ui,
            &mut m.shift_range,
            0..=fades_library::matching::scores::MAX_SHIFT_RANGE,
            true,
        );
    });
}

fn automix(ui: &mut Ui, s: &mut Settings) {
    transition_length(ui, &mut s.automation);
    transition_style(ui, &mut s.automation);
    text::hint_indented(
        ui,
        INDENT,
        tr(
            "Select the AutoMix mode with the AUTO button over the Next list. It acts only on tracks loaded from there.",
        ),
    );
}

fn bars_label(bars: Option<u32>) -> String {
    bars.map_or_else(
        || tr("Automatic").to_owned(),
        |b| format!("{b} {}", tr("bars")),
    )
}

fn transition_length(ui: &mut Ui, a: &mut AutomationSettings) {
    ui.horizontal(|ui| {
        search::title(ui, "Transition length:");
        let mut choice = (!a.auto_length).then_some(a.ramp_bars);
        let options = std::iter::once(None)
            .chain(RAMP_BARS.map(Some))
            .map(|b| (b, bars_label(b)));
        select("transition-length", bars_label(choice)).options(ui, &mut choice, options);
        a.auto_length = choice.is_none();
        if let Some(bars) = choice {
            a.ramp_bars = bars;
        }
    })
    .response
    .on_hover_text(tr(
        "How long the AutoMix transition lasts, in bars of the playing track.",
    ));
}

fn style_label(style: Option<Style>) -> String {
    style.map_or_else(|| tr("Automatic").to_owned(), |s| tr(s.name()).to_owned())
}

fn transition_style(ui: &mut Ui, a: &mut AutomationSettings) {
    ui.horizontal(|ui| {
        search::title(ui, "Transition style:");
        let options = std::iter::once(None)
            .chain(Style::ALL.map(Some))
            .map(|st| (st, style_label(st)));
        select("transition-style", style_label(a.style)).options(ui, &mut a.style, options);
    })
    .response
    .on_hover_text(tr(
        "How the AutoMix transition sounds: chosen for each pair of tracks, or always the same.",
    ));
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
                        .desired_width(Width::FIELD)
                        .text(tr("Downloading the models")),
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
        let size = crate::model_bundle::total(&crate::model_bundle::missing_now()) / 1_000_000;
        if ui
            .button(format!("{} ({size} MB)", tr("Download the Models")))
            .on_hover_text(tr(
                "Lets the Similarity card rank tracks that sound like the playing one. Tracks get their sound when they are analysed. The stem model comes in the same download when it is not there yet.",
            ))
            .clicked()
        {
            self.error = None;
            self.download = Some(ModelDownload::start(
                crate::model_bundle::missing_now(),
                ui.ctx(),
            ));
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
        assert!(m.bpm_restrict, "within ±20 % out of the box");
        assert_eq!(m.bpm_window, 20);
        assert!(!m.harmonic_only);
        assert_eq!(m.shift_range, 3);
        assert!((m.tempo_window() - 20.0).abs() < f64::EPSILON);
    }
}
