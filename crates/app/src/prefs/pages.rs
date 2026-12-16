use crate::toolkit::Space;
use crate::toolkit::text;

use eframe::egui::{self, RichText, Ui};
use fades_capability::StemModel;
use fades_engine::{EqModel, FilterModel, LimiterModel, StreamInfo};

use crate::deck_view::TEMPO_RANGES;
use crate::features::Feature;
use crate::i18n::tr;

use super::search;
use super::{MainOutput, Monitor, Prefs, Settings};
use crate::select::select;

pub(super) fn input_routing(ui: &mut Ui, s: &mut Settings, audio: Option<&StreamInfo>) {
    let inputs = audio.map_or(0, |a| a.inputs);
    if inputs == 0 {
        text::note(ui, tr("The audio device has no inputs."));
    }
    let row = |ui: &mut Ui, id: &str, title: &str, routing: &mut Option<(u16, u16)>| {
        ui.horizontal(|ui| {
            search::title(ui, title);
            for (side, name) in [(0, "L"), (1, "R")] {
                let current = routing.map(|(l, r)| if side == 0 { l } else { r });
                let label = |c: Option<u16>| {
                    c.map_or_else(
                        || "None".to_owned(),
                        |c| format!("{}: Input {}", c + 1, c + 1),
                    )
                };
                select((id, side), format!("{name} {}", label(current)))
                    .width(110.0)
                    .show(ui, |ui| {
                        for c in std::iter::once(None).chain((0..inputs).map(Some)) {
                            if ui.selectable_label(current == c, label(c)).clicked() {
                                *routing = match (c, *routing) {
                                    (None, _) => None,
                                    (Some(c), Some((l, r))) => {
                                        Some(if side == 0 { (c, r) } else { (l, c) })
                                    }
                                    (Some(c), None) => Some((c, c)),
                                };
                            }
                        }
                    });
            }
        });
    };
    row(ui, "send", "Input FX Send (Ext)", &mut s.input_routing.send);
}

pub fn device_combo(ui: &mut Ui, s: &mut Settings, devices: &[String]) -> bool {
    let current = s.device.clone().unwrap_or_else(|| "System default".into());
    let mut entries = vec![crate::search_combo::Entry::item(
        None,
        tr("System default"),
        s.device.is_none(),
    )];
    for name in devices {
        let on = s.device.as_deref() == Some(name.as_str());
        entries.push(crate::search_combo::Entry::item(
            Some(name.clone()),
            name.clone(),
            on,
        ));
    }
    if let (_, Some(device)) = crate::search_combo::show(ui, "device", current, 320.0, &entries)
        && device != s.device
    {
        match device {
            Some(name) => {
                crate::mixer_cards::switch_device(s, &name, crate::mixer_cards::first_time(&name));
            }
            None => s.device = None,
        }
        return true;
    }
    false
}

/// The output pairs a device of `channels` channels has, as `(left, right)`.
fn pairs_of(channels: u16) -> impl Iterator<Item = (u16, u16)> {
    (0..channels.saturating_sub(1))
        .step_by(2)
        .map(|l| (l, l + 1))
}

fn pair_name(l: u16, r: u16) -> String {
    format!("{}/{}", l + 1, r + 1)
}

/// "Auto 3/4": Auto and the pair it comes to on this device, if it has one.
fn auto_name(pair: Option<(u16, u16)>) -> String {
    pair.map_or_else(
        || tr("Auto").to_owned(),
        |(l, r)| format!("{} {}", tr("Auto"), pair_name(l, r)),
    )
}

/// What the Main dropdown lists: Auto (the first pair, named), then each pair.
pub(super) fn main_options(channels: u16) -> Vec<(MainOutput, String)> {
    let auto = fades_engine::main_channels(None, channels);
    std::iter::once((MainOutput::Auto, auto_name(Some(auto))))
        .chain(pairs_of(channels).map(|(l, r)| (MainOutput::Channels(l, r), pair_name(l, r))))
        .collect()
}

/// What the Monitor dropdown lists: Auto (the first pair after the main
/// output, named: the engine's own rule), None, then each pair.
pub(super) fn monitor_options(channels: u16, main: MainOutput) -> Vec<(Monitor, String)> {
    let main = fades_engine::main_channels(
        match main {
            MainOutput::Auto => None,
            MainOutput::Channels(l, r) => Some((l, r)),
        },
        channels,
    );
    let auto = fades_engine::monitor_channels(None, channels, main);
    [
        (Monitor::Auto, auto_name(auto)),
        (Monitor::None, tr("None").to_owned()),
    ]
    .into_iter()
    .chain(pairs_of(channels).map(|(l, r)| (Monitor::Channels(l, r), pair_name(l, r))))
    .collect()
}

fn shown<T: Copy + PartialEq>(options: &[(T, String)], now: T) -> String {
    options
        .iter()
        .find(|(v, _)| *v == now)
        .map_or_else(|| tr("Auto").to_owned(), |(_, name)| name.clone())
}

/// The Main and Monitor dropdowns of the internal mixing mode: each lists the
/// device's output pairs with Auto first. True when either changed (the
/// stream is opened again).
pub fn output_selects(ui: &mut Ui, s: &mut Settings, channels: u16) -> bool {
    let mut changed = false;
    egui::Grid::new("output routing")
        .num_columns(2)
        .spacing(Space::FORM)
        .show(ui, |ui| {
            let main = main_options(channels);
            search::title(ui, "Main");
            changed |= select("main output", shown(&main, s.main_output))
                .width(200.0)
                .options(ui, &mut s.main_output, main)
                .changed();
            ui.end_row();
            let monitor = monitor_options(channels, s.main_output);
            search::title(ui, "Monitor");
            changed |= select("monitor", shown(&monitor, s.monitor))
                .width(200.0)
                .options(ui, &mut s.monitor, monitor)
                .changed();
            ui.end_row();
        });
    changed
}

fn pair_label(pair: Option<(u16, u16)>) -> String {
    pair.map_or_else(
        || "None".to_owned(),
        |(l, r)| format!("{}/{}", l + 1, r + 1),
    )
}

fn output_pairs(channels: u16) -> Vec<Option<(u16, u16)>> {
    std::iter::once(None)
        .chain(
            (0..channels.saturating_sub(1))
                .step_by(2)
                .map(|l| Some((l, l + 1))),
        )
        .collect()
}

fn external_outputs(ui: &mut Ui, s: &mut Settings, channels: u16) {
    let x = &mut s.external_mixer;
    let mut rows: Vec<(String, &mut Option<(u16, u16)>)> = x
        .decks
        .iter_mut()
        .enumerate()
        .map(|(d, pair)| {
            (
                format!("Output Deck {}", fades_control::deck_letter(d)),
                pair,
            )
        })
        .collect();
    rows.push(("Output Preview".to_owned(), &mut x.preview));
    rows.push(("Output FX Return".to_owned(), &mut x.fx_return));
    egui::Grid::new("external outputs")
        .num_columns(2)
        .spacing(Space::FORM)
        .show(ui, |ui| {
            for (title, pair) in rows {
                search::title(ui, &title);
                select(&title, pair_label(*pair)).width(120.0).options(
                    ui,
                    pair,
                    output_pairs(channels)
                        .into_iter()
                        .map(|o| (o, pair_label(o))),
                );
                ui.end_row();
            }
        });
}

pub(super) fn output_routing(ui: &mut Ui, s: &mut Settings, audio: Option<&StreamInfo>) -> bool {
    let channels = audio.map_or(2, |a| a.channels);
    if s.external_mixer.on {
        external_outputs(ui, s, channels);
        ui.add_space(Space::M);
        external_controls(ui, s);
        return false;
    }
    output_selects(ui, s, channels)
}

pub(super) fn bpm_range_name(mode: u8) -> String {
    if mode == 9 {
        return "Automatic".to_owned();
    }
    let r = fades_analysis::BpmRange::from_mode(mode);
    format!("{:.0} - {:.0} BPM", r.min, r.max)
}

pub(super) fn analysis(ui: &mut Ui, s: &mut Settings) {
    ui.horizontal(|ui| {
        search::title(ui, "BPM range");
        select("bpm-range", bpm_range_name(s.bpm_range_mode)).options(
            ui,
            &mut s.bpm_range_mode,
            [9, 0, 1, 2, 3, 4, 5, 6, 7, 8].map(|m| (m, bpm_range_name(m))),
        );
    });
    search::check(
        ui,
        &mut s.fill_hotcues,
        "Fill empty hotcues 1–8 with section starts",
    );
    text::note(
        ui,
        tr(
            "After each analysis, on load and when the track's sections are found again, \
             the hotcue slots you have not set get the starts of its sections (intro, build, \
             drop, break…) in order, each named and coloured like its section; with more \
             sections than free slots, repeats give way first. Your own hotcues are never \
             changed, a section cue you rename or move becomes yours, and a slot you clear \
             stays empty.",
        ),
    );
}

#[allow(clippy::too_many_lines)]
pub(super) fn transport(ui: &mut Ui, s: &mut Settings, s4: bool) {
    egui::Grid::new("transport")
        .num_columns(2)
        .spacing(Space::FORM)
        .show(ui, |ui| {
            search::title(ui, "Default tempo range");
            select("range", format!("±{:.0}%", s.tempo_range * 100.0)).options(
                ui,
                &mut s.tempo_range,
                TEMPO_RANGES.map(|r| (r, format!("±{:.0}%", r * 100.0))),
            );
            ui.end_row();
            search::title(ui, "Tempo bend sensitivity");
            ui.add(egui::Slider::new(&mut s.bend_sensitivity, 0.0..=100.0).suffix("%"));
            ui.end_row();
            search::title(ui, "Track end warning");
            let shown = crate::track_end::snap_warning_s(s.end_warning_s);
            s.end_warning_s = shown;
            select("end warning", tr(crate::track_end::warning_label(shown)))
                .options(
                    ui,
                    &mut s.end_warning_s,
                    crate::track_end::WARNING_CHOICES_S
                        .map(|w| (w, tr(crate::track_end::warning_label(w)))),
                )
                .on_hover_text(tr("When the time left starts flashing red"));
            ui.end_row();
            search::title(ui, "Next cue warning");
            let shown = crate::next_cue::snap_warning_bars(s.section_warning_bars);
            s.section_warning_bars = shown;
            select(
                "next cue warning",
                tr(crate::next_cue::warning_label(shown)),
            )
            .options(
                ui,
                &mut s.section_warning_bars,
                crate::next_cue::WARNING_CHOICES_BARS
                    .map(|b| (b, tr(crate::next_cue::warning_label(b)))),
            )
            .on_hover_text(tr(
                "When the bars to the next cue (or to the track's end) turn red",
            ));
            ui.end_row();
            search::title(ui, "Keylock range");
            let shown = if s.keylock_scratch_range {
                "Scratch"
            } else {
                "Normal"
            };
            select("keylock range", shown).options(
                ui,
                &mut s.keylock_scratch_range,
                [
                    (false, tr("Normal (up to 2×)")),
                    (true, tr("Scratch (0.7–1.5×)")),
                ],
            );
            ui.end_row();
            search::title(ui, "Keylock quality");
            // The same setting as the Performance page's Keylock tile.
            crate::device_test::ui::keylock_select(ui, "keylock quality", &mut s.limits.keylock)
                .on_hover_text(tr(
                    "Fine keeps the pitch exact and the stereo image truer, for about five \
                     times the processor time of Light. Changing it fades a keylocked deck \
                     out and back in",
                ));
            ui.end_row();
            if s4 {
                jog_tension_row(ui, s);
            }
        });
}

/// The S4 MK3 jog wheel tension: a row of the transport grid.
fn jog_tension_row(ui: &mut Ui, s: &mut Settings) {
    search::title(ui, "Jogwheel tension (S4 MK3)");
    ui.add(egui::Slider::new(&mut s.jog_tension, 0..=255))
        .on_hover_text(crate::i18n::tr(
            "Turning resistance the jog wheel motors give in jog mode; \
                     low values let a spun wheel run on longer",
        ));
    ui.end_row();
}

pub(super) fn key_notation_name(value: u8) -> &'static str {
    match value {
        0 => "Musical (all sharps)",
        1 => "Musical Key",
        _ => "Open Key",
    }
}

const EQ_MODELS: [(EqModel, &str, &str); 7] = [
    (
        EqModel::WideIsolator,
        "Isolator 284 Hz / 4.65 kHz",
        "Three bands, full kill at the bottom, +6 dB at the top",
    ),
    (
        EqModel::Isolator,
        "Isolator 250 Hz / 2.5 kHz",
        "The app's earlier isolator",
    ),
    (
        EqModel::Classic,
        "Classic",
        "Smooth three-band EQ: −24 dB at the bottom, +12 dB at the top",
    ),
    (
        EqModel::ThreeCentre,
        "64 Hz / 1.9 kHz / 12.75 kHz",
        "Three bands: −24 dB to +12 dB at each centre",
    ),
    (
        EqModel::SweepingShelves,
        "Sweeping shelves",
        "Low and high shelves whose corners move with the knob, 1.2 kHz mid",
    ),
    (
        EqModel::WideBands,
        "Wide 70 Hz / 1 kHz",
        "Very wide low and mid bands, −27 dB to +6 dB; moving high shelf",
    ),
    (
        EqModel::FourBand,
        "4-band",
        "Low and high shelves and two mids (350 Hz, 1.85 kHz) whose \
         frequency and width follow the knob; adds MID LO",
    ),
];

fn eq_model_name(model: EqModel) -> &'static str {
    EQ_MODELS
        .iter()
        .find(|(m, _, _)| *m == model)
        .map_or("", |(_, name, _)| name)
}

pub(super) fn eq_model(ui: &mut Ui, s: &mut Settings) {
    search::heading(ui, "EQ");
    select("eq-model", eq_model_name(s.eq_model)).show(ui, |ui| {
        for (model, name, hover) in EQ_MODELS {
            ui.selectable_value(&mut s.eq_model, model, name)
                .on_hover_text(hover);
        }
    });
}

pub(super) fn limiter(ui: &mut Ui, s: &mut Settings) {
    search::heading(ui, "Limiter");
    ui.horizontal(|ui| {
        search::radio(
            ui,
            &mut s.limiter_model,
            LimiterModel::Transparent,
            "Transparent",
        )
        .on_hover_text(tr(
            "Look-ahead limiter (about 3 ms) with a smooth gain curve, 35 ms release",
        ));
        search::radio(ui, &mut s.limiter_model, LimiterModel::Classic, "Classic")
            .on_hover_text(tr("Short look-ahead (0.7 ms), 200 ms release"));
        search::radio(ui, &mut s.limiter_model, LimiterModel::Standard, "Standard").on_hover_text(
            tr("The app's earlier limiter: 1.5 ms look-ahead, 100 ms release"),
        );
    });
}

/// What the app still takes over from an external mixer.
fn external_controls(ui: &mut Ui, s: &mut Settings) {
    let x = &mut s.external_mixer;
    search::check(
        ui,
        &mut x.master_volume_control,
        "Enable Master Volume Control",
    )
    .on_hover_text(tr("MAIN sets the level of every deck output"));
    search::check(ui, &mut x.eq_gain_control, "Enable GAIN");
}

/// The Mixer section of the Audio page: the crossfader, the filter, the EQ
/// and the limiter only with the internal mixer, as an external one does
/// those itself (their settings stay stored).
pub(super) fn mixer_section(ui: &mut Ui, s: &mut Settings) {
    if !s.external_mixer.on {
        crossfader_curve(ui, s);
        ui.add_space(Space::L);
        channel_filter(ui, s);
        ui.add_space(Space::L);
        eq_model(ui, s);
        ui.add_space(Space::L);
        limiter(ui, s);
    }
}

pub(super) fn channel_filter(ui: &mut Ui, s: &mut Settings) {
    search::heading(ui, "Channel filter");
    ui.horizontal(|ui| {
        search::radio(ui, &mut s.filter_model, FilterModel::Standard, "Standard")
            .on_hover_text(tr("Smooth sweep, no resonance peak"));
        search::radio(ui, &mut s.filter_model, FilterModel::Ladder, "Ladder").on_hover_text(tr(
            "Four-pole ladder: low-pass 98 Hz–15 kHz, high-pass 46 Hz–5.3 kHz",
        ));
        search::radio(ui, &mut s.filter_model, FilterModel::Club, "Club").on_hover_text(
            crate::i18n::tr(
                "Resonant sweep modelled on club mixers: cubic cut-off law, \
                 low-pass 100 Hz–25 kHz, high-pass 20 Hz–8.2 kHz",
            ),
        );
    });
    ui.add_enabled_ui(s.filter_model == FilterModel::Club, |ui| {
        ui.add(
            egui::Slider::new(&mut s.filter_resonance, 0.0..=1.0)
                .show_value(false)
                .text("Resonance"),
        )
        .on_hover_text(tr("Left: no peak · centre: default · right: strong peak"));
    });
}

pub(super) fn crossfader_curve(ui: &mut Ui, s: &mut Settings) {
    search::heading(ui, "Crossfader curve");
    ui.horizontal(|ui| {
        for (value, name) in [(0.0, "Smooth"), (0.5, "Additive"), (1.0, "Sharp cut")] {
            if ui
                .selectable_label((s.xfader_curve - value).abs() < 1e-3, name)
                .clicked()
            {
                s.xfader_curve = value;
            }
        }
    });
    ui.add(
        egui::Slider::new(&mut s.xfader_curve, 0.0..=1.0)
            .show_value(false)
            .text("Fine"),
    );
    text::note(
        ui,
        crate::i18n::tr(
            "Smooth: long blends without a dip. Sharp cut: both sides full until the very \
             end, for scratching.",
        ),
    );
}

pub(super) fn loading(ui: &mut Ui, s: &mut Settings) {
    search::title(ui, "Stem Loading");
    ui.horizontal(|ui| {
        for mode in crate::stems::DefaultLoad::ALL {
            search::radio(ui, &mut s.stems_default_load, mode, mode.name());
        }
    });
    text::note(
        ui,
        crate::i18n::tr(
            "What loading a stem file does. The other way is the loading alternative \
             (a mapping or the browser's Load menu).",
        ),
    );
}

pub(super) fn sample_decks(ui: &mut Ui, s: &mut Settings) {
    search::title(ui, "Behaviors");
    search::check(
        ui,
        &mut s.sample_auto_play,
        "Auto Enable Deck Play on Sample Trigger",
    );
    text::note(
        ui,
        tr("The sample deck starts when a sample is triggered, even if it was stopped."),
    );
    search::check(
        ui,
        &mut s.sample_one_shot_ignores_punch,
        "One-Shot Samples Ignore Punch Mode",
    );
    text::note(
        ui,
        crate::i18n::tr(
            "A one-shot always starts from its beginning; without it, it goes on from \
             where the previous sample was.",
        ),
    );
    search::check(
        ui,
        &mut s.sample_one_shot_ignores_quantize,
        "One-Shot Samples Ignore Quantize Mode",
    );
    text::note(
        ui,
        tr("A one-shot plays at once instead of on the next quantize point."),
    );
    ui.add_space(Space::L);
    search::title(ui, "Loading");
    search::check(
        ui,
        &mut s.sample_auto_gain,
        "Set Auto-Gain When Loading Samples",
    );
    text::note(
        ui,
        tr("The sample's stored auto-gain becomes the cell's gain."),
    );
    ui.add_space(Space::L);
    search::title(ui, "Saving");
    search::check(
        ui,
        &mut s.sample_autosave_sets,
        "Auto-Save Edited Sample Sets",
    );
    text::note(
        ui,
        crate::i18n::tr(
            "An edited set is saved when the deck leaves it; otherwise its changes are lost.",
        ),
    );
    ui.add_space(Space::L);
    search::title(ui, "Samples Folder");
    folder_line(ui, &crate::storage::folders::samples(s));
    text::note(ui, tr("Where captured samples are written."));
    ui.add_space(Space::L);
    search::title(ui, "Sample Sets Folder");
    folder_line(ui, &crate::storage::folders::sample_sets(s));
    text::note(ui, tr("Where imported sample sets are kept."));
    ui.add_space(Space::L);
    text::note(
        ui,
        crate::i18n::tr(
            "A deck becomes a sample deck with the SAMPLE button in its header; the slot \
             volume, filter and FX controls are the stems' (Slot Volume, Slot Filter…).",
        ),
    );
}

pub(super) fn global_settings(ui: &mut Ui) -> Option<super::Global> {
    let mut action = None;
    ui.horizontal(|ui| {
        if ui
            .add(crate::toolkit::Button::new(tr("About Fades")))
            .on_hover_text(tr(
                "Shows the version, the day it was built and the website",
            ))
            .clicked()
        {
            action = Some(super::Global::About);
        }
        ui.hyperlink_to(tr("Fades Website"), crate::support::WEBSITE);
        if ui
            .button(tr("Show Log File"))
            .on_hover_text(tr("Shows the log file in the file manager"))
            .clicked()
        {
            action = Some(super::Global::ShowLogFile);
        }
        if ui
            .button(tr("Reset All Settings…"))
            .on_hover_text(tr(
                "Deletes all of Fades' configuration and restarts it as on first launch; \
                 the music library stays",
            ))
            .clicked()
        {
            action = Some(super::Global::ResetSettings);
        }
        if ui
            .add(crate::toolkit::Button::new(tr("Run setup again")))
            .on_hover_text(tr(
                "Where Fades keeps your music, the models and the performance test",
            ))
            .clicked()
        {
            action = Some(super::Global::RunSetup);
        }
    });
    action
}

pub fn tags_serialization(ui: &mut Ui, s: &mut Settings) {
    ui.horizontal(|ui| {
        search::title(ui, "Tags");
        let write = s.tags_serialization == 2;
        let shown = tr(if write {
            "Write all tags to files"
        } else {
            "Do not write any tags to files"
        });
        select("tags-serialization", shown).show(ui, |ui| {
            ui.selectable_value(
                &mut s.tags_serialization,
                0,
                tr("Do not write any tags to files"),
            )
            .on_hover_text(tr("The music files are never changed"));
            ui.selectable_value(&mut s.tags_serialization, 2, tr("Write all tags to files"))
                .on_hover_text(tr(
                    "Edits, ratings and analysis results are written into the files' tags",
                ));
        });
    });
}

impl Prefs {
    pub(super) fn browser_details(ui: &mut Ui, s: &mut Settings) {
        // The columns are chosen with a right-click on a column header.
        super::tree_nodes::library_nodes(ui, s);
        ui.add_space(Space::L);
        egui::Grid::new("keys")
            .num_columns(2)
            .spacing(Space::FORM)
            .show(ui, |ui| {
                search::title(ui, "Key displayed in the app");
                select("key-notation", key_notation_name(s.key_notation)).options(
                    ui,
                    &mut s.key_notation,
                    [2, 1, 0].map(|v| (v, key_notation_name(v))),
                );
                ui.end_row();
                search::title(ui, "Key written to file tags").on_hover_text(tr(
                    "The notation written into the files, for other applications",
                ));
                select(
                    "key-notation-exported",
                    key_notation_name(s.key_notation_exported),
                )
                .options(
                    ui,
                    &mut s.key_notation_exported,
                    [2, 1, 0].map(|v| (v, key_notation_name(v))),
                );
                ui.end_row();
                search::title(ui, "Key highlighting");
                select("key-highlight", s.key_highlight.name()).options(
                    ui,
                    &mut s.key_highlight,
                    crate::key_view::Highlight::ALL.map(|h| (h, h.name())),
                );
                ui.end_row();
                search::title(ui, "List row height");
                ui.add(
                    egui::Slider::new(&mut s.row_height, 18.0..=48.0)
                        .step_by(1.0)
                        .fixed_decimals(0)
                        .suffix(" pt"),
                );
                ui.end_row();
                search::title(ui, "Allow editing in the list");
                search::check(ui, &mut s.list_inplace_edit, "");
                ui.end_row();
                search::title(ui, "Dim played tracks")
                    .on_hover_text(tr("The tracks played in this time show dimmed in the list"));
                select("played-window", tr(s.played_window.name())).options(
                    ui,
                    &mut s.played_window,
                    crate::played_lately::PlayedWindow::ALL.map(|w| (w, tr(w.name()))),
                );
                ui.end_row();
                // An iPad's favorites bar always shows: the sources fold and
                // Cards are in it.
                if !cfg!(target_os = "ios") || crate::phone::on(ui.ctx()) {
                    search::title(ui, "Show playlist favorites");
                    search::check(ui, &mut s.show_favorites, "");
                    ui.end_row();
                }
                search::title(ui, "Show Preview Player");
                search::check(ui, &mut s.show_preview_player, "");
                ui.end_row();
                search::title(ui, "Compact hub");
                search::check(ui, &mut s.compact_hub, "").on_hover_text(tr(
                    "For small and touch screens: the mixer in the middle, with buttons \
                     that open each deck, the library and the preferences beside it",
                ));
                ui.end_row();
                search::title(ui, "Micro decks over the maximized browser");
                search::check(ui, &mut s.micro_decks_with_browser, "")
                    .on_hover_text(tr("Off: the maximized browser fills the window"));
                ui.end_row();
                search::title(ui, "Key reference");
                ui.horizontal(|ui| {
                    search::radio(ui, &mut s.key_reference_focus, false, "Master Deck");
                    search::radio(ui, &mut s.key_reference_focus, true, "Deck Focus");
                })
                .response
                .on_hover_text(tr("That deck must have key lock on"));
                ui.end_row();
            });
    }
}

/// The music folders are not here: they are managed in the browser's
/// FOLDERS section.
pub(super) fn file_management_page(
    ui: &mut Ui,
    s: &mut Settings,
    using: Option<StemModel>,
) -> Option<super::Global> {
    let mut action = None;
    tags_serialization(ui, s);
    ui.add_space(Space::L);
    if s.features.on(crate::features::Feature::Stems) {
        // iOS keeps stems in its cache only: no files, so no location.
        if crate::stems::KEEPS_FILES {
            stem_folders(ui, s);
            ui.add_space(Space::L);
        }
        if realtime_stems(ui, s, using) {
            action = Some(super::Global::ClearStemCache);
        }
        ui.add_space(Space::L);
    }
    action
}

/// Whether the files there were have moved into the music folder.
fn files_stand(state: &crate::storage::root::MoveState) -> Option<&'static str> {
    use crate::storage::root::MoveState;
    match state {
        MoveState::Never => None,
        MoveState::Offered => Some("Your files have not moved there yet."),
        MoveState::Running(_) | MoveState::Undoing(_) => Some("Your files are moving."),
        MoveState::Waiting(_) => {
            Some("Your files are there. What was on a deck moves at the next start.")
        }
        MoveState::Stopped(_) => Some("Some of your files are there, the rest has not moved."),
        MoveState::Done(_) => Some("Your files are there."),
        MoveState::Declined => Some("The files from before stay where they were."),
    }
}

/// The music folder, once people may choose one: where it is, and what can
/// be done about the files moved into it.
pub(super) fn music_folder(ui: &mut Ui, s: &Settings) -> Option<super::Global> {
    use super::Global;
    use crate::setup::move_view::Action;
    use crate::storage::root::MoveState;
    let mut pressed = None;
    search::title(ui, "Music Folder");
    ui.horizontal_wrapped(|ui| {
        let folder = s.storage_root.as_ref();
        let shown = folder.map_or_else(|| tr("Not chosen").to_owned(), |f| f.display().to_string());
        ui.label(RichText::new(shown).monospace());
        let mut add = |ui: &mut Ui, text: &str, action: Global| {
            if ui.add(crate::toolkit::Button::new(tr(text))).clicked() {
                pressed = Some(action);
            }
        };
        add(ui, "Change…", Global::MusicFolder);
        if matches!(s.storage_move, MoveState::Stopped(_) | MoveState::Offered) {
            let name = if s.storage_move == MoveState::Offered {
                "Move the files"
            } else {
                "Move the rest"
            };
            add(ui, name, Global::Move(Action::Rest));
        }
        if crate::storage::folders::undoable(s).is_some() {
            add(ui, "Undo the move", Global::Move(Action::Undo));
        }
    });
    text::note(ui, tr("Where Fades keeps what it writes."));
    if let Some(stands) = files_stand(&s.storage_move) {
        text::note(ui, tr(stands));
    }
    ui.add_space(Space::L);
    pressed
}

/// A folder Fades writes to.
fn folder_line(ui: &mut Ui, folder: &std::path::Path) {
    ui.label(RichText::new(folder.display().to_string()).monospace());
}

/// The realtime stems' settings; true when Clear was pressed.
fn realtime_stems(ui: &mut Ui, s: &mut Settings, using: Option<StemModel>) -> bool {
    let mut clear = false;
    search::heading(ui, "Realtime Stems");
    search::check(ui, &mut s.realtime_stems, "Separate on load").on_hover_text(tr(
        "Loading a track without stems starts separating it, ahead of the playhead. \
         Until the stems are there the track plays as it is. Switch off on a computer \
         that cannot keep up.",
    ));
    stem_model_choice(ui, s, using);
    if !s.realtime_stems {
        return clear;
    }
    ui.horizontal(|ui| {
        for keep in crate::realtime_stems::Keep::ALL {
            search::radio(ui, &mut s.realtime_stems_keep, keep, keep.name());
        }
    });
    if s.realtime_stems_keep == crate::realtime_stems::Keep::Cache {
        ui.horizontal(|ui| {
            search::title(ui, "Stem Cache Size");
            ui.add(
                egui::DragValue::new(&mut s.stem_cache_gb)
                    .range(1..=500)
                    .suffix(" GB"),
            );
            clear = ui
                .add(crate::toolkit::Button::new(tr("Clear")))
                .on_hover_text(tr("Removes every stem file from the cache"))
                .clicked();
        });
    }
    text::note(
        ui,
        tr(
            "Stem files go where Generate Stems puts them. The stem cache is a folder \
             next to the settings: when it is full, the stems used longest ago go first.",
        ),
    );
    clear
}

/// The stem quality, where there is a choice (iOS): Fast takes less memory,
/// Best is cleaner. Computers always use Best. It is the Performance page's
/// own setting (`limits.stem_model`), shown here too; `using` is the model
/// the separations really run on.
fn stem_model_choice(ui: &mut Ui, s: &mut Settings, using: Option<StemModel>) {
    if !cfg!(target_os = "ios") {
        return;
    }
    ui.horizontal(|ui| {
        search::title(ui, "Stem Quality");
        for (choice, name) in crate::device_test::apply::STEM_QUALITY_CHOICES {
            search::radio(ui, &mut s.limits.stem_model, choice, name);
        }
    });
    let quality = match using {
        Some(StemModel::Short) => fades_separate::Quality::Short,
        _ => fades_separate::Quality::Long,
    };
    let used = if quality == fades_separate::Quality::Short {
        "Fast"
    } else {
        "Best"
    };
    text::note(
        ui,
        format!(
            "{} {}: {} MB",
            tr("Using"),
            tr(used),
            quality.model_size() / 1_000_000,
        ),
    );
}

fn stem_folders(ui: &mut Ui, s: &mut Settings) {
    egui::Grid::new("stem-folders")
        .num_columns(2)
        .spacing(Space::FORM)
        .show(ui, |ui| {
            search::title(ui, "Stem Files Location");
            folder_line(ui, &crate::storage::folders::stems(s));
            ui.end_row();
            search::title(ui, "Save Next to the Track");
            crate::widgets::check(ui, &mut s.stems_beside_track, "").on_hover_text(
                crate::i18n::tr(
                    "New stems are saved beside their track (Song.mp3 gives Song.fstem). \
                     When that folder cannot be written, they go to the folder above.",
                ),
            );
            ui.end_row();
        });
    text::note(
        ui,
        crate::i18n::tr(
            "Generate Stems writes each track's stems in this folder, or beside the \
             track when Save Next to the Track is on and that folder can be written.",
        ),
    );
}

/// The feature switches at the top of the General page: one per feature,
/// side by side, wrapping onto more lines when the width does not fit.
pub(super) fn feature_switches(ui: &mut Ui, s: &mut Settings) {
    let features: Vec<Feature> = std::iter::once(Feature::Timecode)
        .chain(
            Feature::ALL
                .into_iter()
                .filter(|&f| f.switchable() && f.built_in() && f != Feature::Timecode),
        )
        .collect();
    let widths: Vec<f32> = features.iter().map(|&f| switch_width(ui, f)).collect();
    for row in switch_rows(&widths, ui.available_width(), Space::XXL) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = Space::XXL;
            for &feature in &features[row] {
                feature_row(ui, s, feature);
            }
        });
    }
}

/// The width of a feature's switch: its box, its name and some room.
fn switch_width(ui: &Ui, feature: Feature) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let name = ui
        .painter()
        .layout_no_wrap(
            tr(feature.label()).to_owned(),
            font,
            ui.visuals().text_color(),
        )
        .size()
        .x;
    let spacing = ui.spacing();
    spacing.icon_width + spacing.icon_spacing + name + Space::XS
}

/// The switches in lines: as many to a line as fit in `room`, `gap` apart.
/// A switch wider than a line stands alone.
pub(super) fn switch_rows(widths: &[f32], room: f32, gap: f32) -> Vec<std::ops::Range<usize>> {
    let mut rows = Vec::new();
    let (mut start, mut used) = (0, 0.0_f32);
    for (i, &width) in widths.iter().enumerate() {
        let needed = if i == start {
            width
        } else {
            used + gap + width
        };
        if i > start && needed > room {
            rows.push(start..i);
            (start, used) = (i, width);
        } else {
            used = needed;
        }
    }
    if start < widths.len() {
        rows.push(start..widths.len());
    }
    rows
}

/// One feature's switch, with where it is set up on hover.
fn feature_row(ui: &mut Ui, s: &mut Settings, feature: Feature) -> egui::Response {
    let mut on = s.features.on(feature);
    let mut row = search::check_with(ui, &mut on, feature.label(), feature.keywords());
    if let Some(hint) = feature.hint() {
        row = row.on_hover_text(tr(hint));
    }
    if row.changed() {
        s.features = s.features.with(feature, on);
    }
    row
}

pub(super) fn loop_recorder(ui: &mut Ui, s: &mut Settings) {
    loop_recorder_timing(ui, s);
    loop_recorder_note(ui);
}

fn loop_recorder_timing(ui: &mut Ui, s: &mut Settings) {
    ui.horizontal(|ui| {
        search::title(ui, "Loop Decay");
        ui.add(egui::Slider::new(&mut s.loop_recorder_decay, 0.0..=100.0).suffix(" %"));
    })
    .response
    .on_hover_text(tr("How much of the loop fades out on each overdub pass"));
    ui.horizontal(|ui| {
        search::title(ui, "Rec Latency");
        ui.add(egui::Slider::new(&mut s.loop_recorder_latency_ms, 0.0..=100.0).suffix(" ms"));
    })
    .response
    .on_hover_text(tr(
        "With the EXT source: how late its input arrives, so it is recorded on the beat",
    ));
}

fn loop_recorder_note(ui: &mut Ui) {
    text::note(
        ui,
        crate::i18n::tr(
            "The recorder's panel shows on the FX row's left side \
             (right-click the FX row to choose it there).",
        ),
    );
}

pub(super) fn mix_recorder(ui: &mut Ui, s: &mut Settings) {
    egui::Grid::new("recorder-file")
        .num_columns(2)
        .spacing(Space::FORM)
        .show(ui, |ui| {
            // On iOS the app records into its own folder (shown in Files).
            if !cfg!(target_os = "ios") {
                search::title(ui, "Directory");
                folder_line(ui, &crate::storage::folders::recordings(s));
                ui.end_row();
            }
            search::title(ui, "Format");
            ui.horizontal(|ui| {
                for f in crate::recorder::Format::ALL {
                    search::radio(ui, &mut s.recording_format, f, f.name());
                }
            });
            ui.end_row();
        });
}

/// The General page: what holds for the whole app on this device.
pub(super) fn general(ui: &mut Ui, s: &mut Settings) {
    egui::Grid::new("general")
        .num_columns(2)
        .spacing(Space::FORM)
        .show(ui, |ui| {
            search::title(ui, "Keep the screen on");
            crate::widgets::check(ui, &mut s.keep_screen_awake, "While a deck plays")
                .on_hover_text(tr(
                    "No screen saver or display sleep while a deck plays; when nothing plays the \
                 system's own settings apply",
                ));
            ui.end_row();
        });
    search::check(
        ui,
        &mut s.deck_tint,
        "Tint the decks and the mixer strips with their deck colour",
    );
    ui.add_enabled_ui(s.deck_tint, |ui| {
        search::check(
            ui,
            &mut s.deck_tint_cover,
            "Use the colour of the cover art instead",
        )
        .on_hover_text(tr("A track without a cover keeps its deck's colour"));
    });
    search::check(ui, &mut s.tint_by_section, "Tint the waveform by section");
}

pub(super) fn external_sync(ui: &mut Ui, s: &mut Settings) {
    search::heading(ui, "External Clock Source");
    ui.horizontal(|ui| {
        search::radio(ui, &mut s.clock_source_link, true, "Link");
        search::radio(ui, &mut s.clock_source_link, false, "External (MIDI clock)");
    })
    .response
    .on_hover_text(crate::i18n::tr(
        "Link: the master clock panel shows LINK, to share tempo and phase with other apps on \
         the network. External: it shows EXT, to follow a MIDI clock.",
    ));
    ui.add_space(Space::L);
    search::heading(ui, "MIDI Clock Settings");
    let mut mode = (s.midi_clock_send, s.midi_clock_all_ports);
    ui.horizontal(|ui| {
        search::title(ui, "MIDI Clock Out:");
        search::radio(ui, &mut mode, (false, s.midi_clock_all_ports), "Off");
        search::radio(ui, &mut mode, (true, true), "All MIDI Ports");
        search::radio(ui, &mut mode, (true, false), "Chosen Ports");
    })
    .response
    .on_hover_text(tr(
        "On, the master clock panel shows START and SYNC. All MIDI Ports \
         sends to every MIDI output there is, plugged in now or later.",
    ));
    (s.midi_clock_send, s.midi_clock_all_ports) = mode;
    if s.midi_clock_send && !s.midi_clock_all_ports {
        search::title(ui, "MIDI Clock Outputs");
        clock_outputs(ui, &mut s.midi_clock_outputs);
    }
    if s.midi_clock_send {
        ui.horizontal(|ui| {
            search::title(ui, "Stop the clock after:");
            ui.add(
                egui::DragValue::new(&mut s.midi_clock_stop_after_s)
                    .range(0..=600)
                    .suffix(" s"),
            );
        })
        .response
        .on_hover_text(tr(
            "The clock starts with the first deck that plays and stops this long after the \
             last one stopped.",
        ));
        search::title(ui, "MIDI Clock Offsets");
        clock_offsets(ui, s);
    }
}

/// A switch for each MIDI output the clock can go to; an output switched
/// on but unplugged stays listed, so it can be switched off.
/// One offset for each output the MIDI clock goes to, by its name; an
/// output's offset is kept while it is unplugged.
fn clock_offsets(ui: &mut Ui, s: &mut Settings) {
    let present = fades_control::midi::output_ports();
    let ports = crate::midi_clock::wanted(s.midi_clock_all_ports, &s.midi_clock_outputs, &present);
    if ports.is_empty() {
        text::note(ui, tr("No MIDI clock output"));
    }
    egui::Grid::new("midi clock offsets").show(ui, |ui| {
        for port in ports {
            ui.label(&port);
            let mut ms = crate::midi_clock::Offsets::of(s).of_port(&port);
            if ui
                .add(
                    egui::DragValue::new(&mut ms)
                        .range(-1000..=1000)
                        .suffix(" ms"),
                )
                .on_hover_text(tr(
                    "MIDI clock offset for this output: positive sends earlier",
                ))
                .changed()
            {
                s.midi_clock_offsets.insert(port, ms);
            }
            ui.end_row();
        }
    });
}

fn clock_outputs(ui: &mut Ui, outputs: &mut Vec<String>) {
    let present = fades_control::midi::output_ports();
    let missing = outputs.iter().filter(|o| !present.contains(o)).cloned();
    let listed: Vec<(String, bool)> = present
        .iter()
        .map(|p| (p.clone(), true))
        .chain(missing.map(|m| (m, false)))
        .collect();
    if listed.is_empty() {
        text::note(ui, tr("No MIDI output found"));
    }
    for (port, plugged) in listed {
        let mut on = outputs.contains(&port);
        let text = if plugged {
            port.clone()
        } else {
            format!("{port} {}", tr("(unplugged)"))
        };
        if crate::widgets::check(ui, &mut on, text).changed() {
            *outputs = super::settings::switched(outputs, &port, on);
        }
    }
}
