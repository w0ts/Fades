use std::time::Duration;

use eframe::egui::{self, RichText, ScrollArea, Ui};
use fades_engine::{DECKS, EffectKind, StreamInfo, output_devices};

use crate::controls::Controls;
use crate::i18n::tr;
use crate::kits::KitLibrary;
use crate::status::DeckType;

mod effects;
mod folders;
mod groups;
mod kits;
mod layouts;
mod next;
mod pages;
mod retag;
mod screens;
pub(crate) mod search;
mod settings;

use crate::select::select;
pub use folders::FolderList;
pub use groups::Page;
pub use pages::device_combo;
use pages::{
    analyze_options, auto_fade, auto_gain, channel_filter, crossfader_curve, eq_model,
    external_mixing_mode, external_sync, features_page, file_management_page, global_settings,
    headroom, input_routing, limiter, loading, loop_recorder, mix_recorder, output_routing,
    sample_decks, transport, waveform_settings,
};
pub(crate) use settings::settings_path;
pub use settings::{
    DeviceAudio, DeviceRouting, InputRouting, Monitor, RecordingSource, Settings, keep_backup,
    stem_model_path, ui_state_path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    AudioSetup,
    OutputRouting,
    InputRouting,
    ExternalSync,
    Transport,
    DecksLayout,
    Layouts,
    Loading,
    SampleDecks,
    Mixer,
    Effects,
    DrumMachine,
    GlobalSettings,
    MixRecorder,
    LoopRecorder,
    Streaming,
    Broadcasting,
    BrowserDetails,
    FileManagement,
    AnalyzeOptions,
    Next,
    Tagging,
    ControllerManager,
    Native,
}

impl Section {
    const ALL: [Self; 24] = [
        Self::AudioSetup,
        Self::OutputRouting,
        Self::InputRouting,
        Self::ExternalSync,
        Self::Transport,
        Self::DecksLayout,
        Self::Layouts,
        Self::Loading,
        Self::SampleDecks,
        Self::Mixer,
        Self::Effects,
        Self::DrumMachine,
        Self::GlobalSettings,
        Self::MixRecorder,
        Self::LoopRecorder,
        Self::Streaming,
        Self::Broadcasting,
        Self::BrowserDetails,
        Self::FileManagement,
        Self::AnalyzeOptions,
        Self::Next,
        Self::Tagging,
        Self::ControllerManager,
        Self::Native,
    ];

    /// The page's title; the native controller's page is named after the model.
    fn title_for(self, native: Option<&'static str>) -> &'static str {
        match (self, native) {
            (Self::Native, Some(name)) => name,
            _ => self.title(),
        }
    }

    fn title(self) -> &'static str {
        tr(match self {
            Self::AudioSetup => "Audio Setup",
            Self::OutputRouting => "Output Routing",
            Self::InputRouting => "Input Routing",
            Self::ExternalSync => "External Sync",
            Self::Transport => "Transport",
            Self::DecksLayout => "Decks Layout",
            Self::Layouts => "Layouts",
            Self::Loading => "Loading",
            Self::SampleDecks => "Sample Decks",
            Self::Mixer => "Mixer",
            Self::Effects => "Effects",
            Self::DrumMachine => "Drum Machine",
            Self::GlobalSettings => "Global Settings",
            Self::MixRecorder => "Mix Recorder",
            Self::LoopRecorder => "Loop Recorder",
            Self::Streaming => "Streaming",
            Self::Broadcasting => "Broadcasting",
            Self::BrowserDetails => "Browser Details",
            Self::FileManagement => "File Management",
            Self::AnalyzeOptions => "Analyze Options",
            Self::Next => "Next",
            Self::Tagging => "Tagging",
            Self::ControllerManager => "Controller Manager",
            Self::Native => "Controller",
        })
    }

    fn pending(self) -> Option<&'static str> {
        Some(match self {
            Self::Streaming => "Streaming services are not available yet.",
            Self::Broadcasting => "Broadcasting is not available yet.",
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Changes {
    pub settings: bool,
    pub restart_audio: bool,
    pub deck_types: [Option<DeckType>; DECKS],
    pub load_layout: Option<usize>,
    pub global: Option<Global>,
}

impl Changes {
    /// Both sections' changes together; where both chose, the later wins.
    #[must_use]
    fn merge(self, later: Self) -> Self {
        let mut deck_types = self.deck_types;
        for (slot, new) in deck_types.iter_mut().zip(later.deck_types) {
            if new.is_some() {
                *slot = new;
            }
        }
        Self {
            settings: self.settings || later.settings,
            restart_audio: self.restart_audio || later.restart_audio,
            deck_types,
            load_layout: later.load_layout.or(self.load_layout),
            global: later.global.or(self.global),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Global {
    ReportProblem,
    ShowLogFile,
    ResetSettings,
}

/// The window Preferences open in.
fn viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("preferences")
}

pub struct Prefs {
    pub open: bool,
    page: Page,
    devices: Vec<String>,
    fx_marks: (Option<EffectKind>, Option<usize>),
    search: search::Search,
    search_box: egui::Id,
    native: Option<&'static str>,
    screen_previews: screens::Previews,
    kit: kits::KitEditor,
    layouts: layouts::LayoutEditor,
    pub deck_setup: crate::layouts::DeckSetup,
    pub preview: Option<fades_engine::Track>,
    pub output_latency: Duration,
    buffer_drag: Option<u32>,
    model: next::Model,
    /// The music folders' list (File Management).
    pub folders: FolderList,
}

impl Prefs {
    pub fn new() -> Self {
        Self {
            open: false,
            page: Page::Audio,
            devices: Vec::new(),
            fx_marks: (None, None),
            search: search::Search::default(),
            search_box: egui::Id::NULL,
            native: None,
            screen_previews: screens::Previews::default(),
            kit: kits::KitEditor::default(),
            layouts: layouts::LayoutEditor::default(),
            deck_setup: crate::layouts::DeckSetup::default(),
            preview: None,
            output_latency: Duration::ZERO,
            buffer_drag: None,
            model: next::Model::default(),
            folders: FolderList::default(),
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.devices = output_devices();
            self.search.index = None;
        }
    }

    pub fn open_layouts(&mut self) {
        if !self.open {
            self.toggle();
        }
        self.page = Page::Layouts;
        self.layouts.scroll_to = true;
    }

    /// Opens Preferences (or brings them to the front) on `section`'s page,
    /// scrolled to its title.
    pub fn open_section(&mut self, ctx: &egui::Context, section: Section) {
        if !self.open {
            self.toggle();
        }
        self.search.query.clear();
        self.page = Page::of(section);
        search::Search::target_in(ctx, section.title_for(self.native).to_owned());
        ctx.send_viewport_cmd_to(viewport(), egui::ViewportCommand::Focus);
    }

    pub fn window(
        &mut self,
        ctx: &egui::Context,
        settings: &mut Settings,
        audio: Option<&StreamInfo>,
        controls: &mut Controls,
        kits: &mut KitLibrary,
    ) -> Changes {
        let mut changes = Changes::default();
        let mut open = self.open;
        let native = controls.selected_native();
        if native != self.native {
            self.native = native;
            self.search.index = None;
        }
        if !Page::shown(native, &settings.features).contains(&self.page) {
            self.page = Page::Features;
        }
        // Preferences open in a window of their own, beside the decks.
        let builder = egui::ViewportBuilder::default()
            .with_title(tr("Preferences"))
            .with_inner_size([900.0, 620.0])
            .with_min_inner_size([640.0, 400.0]);
        let id = viewport();
        ctx.show_viewport_immediate(id, builder, |root, _| {
            egui::CentralPanel::default().show(root, |ui| {
                if !self.search.query.trim().is_empty() && self.search.index.is_none() {
                    self.search.index = Some(self.index(ui, ctx, settings, audio, controls, kits));
                }
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(170.0);
                        self.search_box = ui
                            .add(
                                egui::TextEdit::singleline(&mut self.search.query)
                                    .id_salt("prefs-search")
                                    .hint_text("🔍 Search settings")
                                    .desired_width(f32::INFINITY),
                            )
                            .id;
                        ui.add_space(4.0);
                        ScrollArea::vertical().id_salt("pages").show(ui, |ui| {
                            if self.search.query.trim().is_empty() {
                                self.page_list(ui, &settings.features);
                            } else {
                                self.results(ui, &settings.features);
                            }
                        });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.heading(self.page.title());
                        ui.add_space(6.0);
                        self.search.begin(ui);
                        ScrollArea::vertical()
                            .id_salt("page")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                changes = self
                                    .group_ui(self.page, ui, ctx, settings, audio, controls, kits);
                            });
                    });
                });
            });
            if root.ctx().input(|i| i.viewport().close_requested()) {
                open = false;
            }
        });
        if open != self.open {
            self.open = open;
        }
        changes
    }

    fn page_list(&mut self, ui: &mut Ui, features: &crate::features::Features) {
        for page in Page::shown(self.native, features) {
            if page_row(ui, self.page == page, tr(page.title())).clicked() {
                self.page = page;
            }
        }
    }

    fn results(&mut self, ui: &mut Ui, features: &crate::features::Features) {
        let results = self.search.results(self.native, features);
        if results.is_empty() {
            ui.label(RichText::new(tr("No setting found.")).weak());
        }
        for (section, title) in results {
            let page = Page::of(section);
            let section_title = section.title_for(self.native);
            let text = if title == section_title {
                RichText::new(format!("{title}\n{}", page.title())).strong()
            } else {
                RichText::new(format!("{title}\n{} · {section_title}", page.title()))
            };
            if ui.selectable_label(self.page == page, text).clicked() {
                self.page = page;
                search::Search::target(ui, title);
            }
        }
    }

    /// Draws a page: its sections one under the other, each under its own
    /// title when there are several.
    #[allow(clippy::too_many_arguments)]
    fn group_ui(
        &mut self,
        page: Page,
        ui: &mut Ui,
        ctx: &egui::Context,
        s: &mut Settings,
        audio: Option<&StreamInfo>,
        controls: &mut Controls,
        kits: &mut KitLibrary,
    ) -> Changes {
        if page == Page::Features {
            let before = s.clone();
            features_page(ui, s);
            let samples_off = before.features.on(crate::features::Feature::SampleDecks)
                && !s.features.on(crate::features::Feature::SampleDecks);
            let deck_types = std::array::from_fn(|d| {
                let status = &s.status.decks[d];
                (samples_off && DeckType::of(status.deck_kind, status.live) == DeckType::Sample)
                    .then_some(DeckType::Track)
            });
            return Changes {
                settings: *s != before,
                deck_types,
                ..Changes::default()
            };
        }
        let sections = page.visible(self.native, &s.features);
        let titled = sections.len() > 1;
        let mut changes = Changes::default();
        for (n, &section) in sections.iter().enumerate() {
            if titled {
                if n > 0 {
                    ui.add_space(14.0);
                    ui.separator();
                }
                search::section_title(ui, section.title_for(self.native));
                ui.add_space(6.0);
            }
            ui.push_id(section.title(), |ui| {
                let c = self.page_ui(section, ui, ctx, s, audio, controls, kits);
                changes = changes.merge(c);
            });
        }
        changes
    }

    fn index(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        settings: &Settings,
        audio: Option<&StreamInfo>,
        controls: &mut Controls,
        kits: &mut KitLibrary,
    ) -> Vec<(Section, String)> {
        let mut hidden = ui.new_child(egui::UiBuilder::new().id_salt("prefs-index").invisible());
        let mut index = Vec::new();
        let sections = Page::ALL
            .into_iter()
            .flat_map(|p| p.searchable(self.native, &settings.features))
            .collect::<Vec<_>>();
        for page in sections {
            if page.pending().is_some() || page == Section::ControllerManager {
                continue;
            }
            let mut copy = settings.clone();
            let titles = search::Search::collect(&mut hidden, |ui| {
                ui.push_id(page.title_for(self.native), |ui| {
                    self.page_ui(page, ui, ctx, &mut copy, audio, controls, kits);
                });
            });
            index.extend(titles.into_iter().map(|t| (page, t)));
        }
        index
    }

    #[allow(clippy::too_many_arguments)]
    fn page_ui(
        &mut self,
        page: Section,
        ui: &mut Ui,
        ctx: &egui::Context,
        s: &mut Settings,
        audio: Option<&StreamInfo>,
        controls: &mut Controls,
        kits: &mut KitLibrary,
    ) -> Changes {
        if let Some(reason) = page.pending() {
            ui.label(RichText::new(tr(reason)).weak());
            return Changes::default();
        }
        let before = s.clone();
        let mut restart = false;
        let deck_types = [None; DECKS];
        let mut load_layout = None;
        let mut global = None;
        match page {
            Section::AudioSetup => restart = self.audio_setup(ui, s, audio),
            Section::OutputRouting => restart = output_routing(ui, s, audio),
            Section::InputRouting => input_routing(ui, s, audio),
            Section::Transport => {
                transport(ui, s, controls.native_connected(fades_control::s4mk3::NAME));
            }
            Section::DecksLayout => {
                // The decks' count, sizes, types and parts and the global
                // sections are set from their right-click menus.
                waveform_settings(ui, s);
            }
            Section::Layouts => load_layout = self.layouts.ui(ui, s, &self.deck_setup),
            Section::Loading => loading(ui, s),
            Section::SampleDecks => sample_decks(ui, s),
            Section::Mixer => {
                crossfader_curve(ui, s);
                ui.add_space(8.0);
                auto_fade(ui, s);
                ui.add_space(8.0);
                channel_filter(ui, s);
                ui.add_space(8.0);
                eq_model(ui, s);
                ui.add_space(8.0);
                auto_gain(ui, s);
                ui.add_space(8.0);
                headroom(ui, s);
                ui.add_space(8.0);
                limiter(ui, s);
                ui.add_space(8.0);
                search::title(ui, "Limiter: in the master section.");
                ui.add_space(8.0);
                external_mixing_mode(ui, s);
                ui.add_space(8.0);
                ui.label(tr(
                    "Headphone volume and cue mix: mappable to keyboard, MIDI or controllers.",
                ));
            }
            Section::Effects => self.effects(ui, s),
            Section::MixRecorder => mix_recorder(ui, s),
            Section::LoopRecorder => loop_recorder(ui, s),
            Section::ExternalSync => external_sync(ui, s),
            Section::DrumMachine => self.drum_machine(ui, kits),
            Section::GlobalSettings => {
                global = global_settings(ui);
            }
            Section::BrowserDetails => Self::browser_details(ui, s),
            Section::FileManagement => file_management_page(ui, s, &mut self.folders),
            Section::AnalyzeOptions => analyze_options(ui, s),
            Section::Next => next::next(ui, s, &mut self.model),
            Section::ControllerManager => {
                controllers(ui, ctx, s, controls, &mut self.screen_previews);
            }
            // Drawn inside the Controller Manager; here only to be searched.
            Section::Native => native_page(ui, s, controls, self.native, &mut self.screen_previews),
            other => retag::page(ui, s, other),
        }
        Changes {
            settings: *s != before,
            restart_audio: restart,
            deck_types,
            load_layout,
            global,
        }
    }

    fn audio_setup(&mut self, ui: &mut Ui, s: &mut Settings, audio: Option<&StreamInfo>) -> bool {
        let mut restart = false;
        egui::Grid::new("audio")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                search::title(ui, "Audio Device");
                restart |= device_combo(ui, s, &self.devices);
                ui.end_row();
                let Some(info) = audio else {
                    return;
                };

                search::title(ui, "Sample Rate");
                select("sample rate", format!("{} Hz", info.sample_rate)).show(ui, |ui| {
                    for &rate in &info.sample_rates {
                        if ui
                            .selectable_label(rate == info.sample_rate, format!("{rate} Hz"))
                            .clicked()
                            && rate != info.sample_rate
                        {
                            s.sample_rate = Some(rate);
                            restart = true;
                        }
                    }
                });
                ui.end_row();

                search::title(ui, "Buffer Size");
                ui.horizontal(|ui| restart |= self.buffer_slider(ui, s, info));
                ui.end_row();

                let buffer = info.buffer_frames.unwrap_or(0);
                let [processing, output, overall] =
                    latency_readout(buffer, self.output_latency, info.sample_rate);
                search::title(ui, "Latency");
                let tr = crate::i18n::tr;
                ui.monospace(format!(
                    "{} {processing:.1} ms · {} {output:.1} ms · {} {overall:.1} ms",
                    tr("Processing"),
                    tr("Output"),
                    tr("Overall"),
                ));
                ui.end_row();

                search::title(ui, "Outputs");
                ui.label(format!("{} channels on {}", info.channels, info.device));
                ui.end_row();
            });
        ui.label(
            RichText::new(crate::i18n::tr(
                "A new device, buffer or outputs keep the decks playing; a new sample rate \
                 unloads them.",
            ))
            .weak(),
        );
        restart
    }

    fn buffer_slider(&mut self, ui: &mut Ui, s: &mut Settings, info: &StreamInfo) -> bool {
        let current = info
            .buffer_frames
            .unwrap_or(fades_engine::DEFAULT_BUFFER_FRAMES);
        let Some((lo, hi)) = info.buffer_range.and_then(buffer_steps) else {
            ui.label(format!("{current} samples"));
            return false;
        };
        let mut value = self.buffer_drag.unwrap_or(current).clamp(lo, hi);
        ui.spacing_mut().slider_width = 260.0;
        let r = ui.add(
            egui::Slider::new(&mut value, lo..=hi)
                .step_by(f64::from(BUFFER_STEP))
                .show_value(false),
        );
        ui.label(format!("{value} samples"));
        if r.changed() {
            self.buffer_drag = Some(value);
        }
        if r.dragged() || self.buffer_drag.is_none() {
            return false;
        }
        self.buffer_drag = None;
        if value == current {
            return false;
        }
        s.buffer_frames = Some(value);
        true
    }
}

const BUFFER_STEP: u32 = 64;

fn buffer_steps((min, max): (u32, u32)) -> Option<(u32, u32)> {
    let lo = min.max(1).div_ceil(BUFFER_STEP) * BUFFER_STEP;
    let hi = max / BUFFER_STEP * BUFFER_STEP;
    (lo <= hi).then_some((lo, hi))
}

fn latency_readout(buffer: u32, measured: Duration, rate: u32) -> [f64; 3] {
    let rate = f64::from(rate.max(1));
    let ms = |frames: f64| (frames * 1000.0 / rate * 10.0).round() / 10.0;
    let buffer = f64::from(buffer);
    let device = (measured.as_secs_f64() * rate).round() - buffer;
    let (processing, output) = (ms(buffer), ms(device.max(0.0)));
    [processing, output, processing + output]
}

/// The list of controllers and the one chosen, with a native controller's
/// own settings under its name.
fn controllers(
    ui: &mut Ui,
    ctx: &egui::Context,
    s: &mut Settings,
    controls: &mut Controls,
    previews: &mut screens::Previews,
) {
    controls.contents(ui, ctx, &mut |ui, controls, name| {
        native_page(ui, s, controls, Some(name), previews);
    });
}

/// The S4 group: the S4 controllers' own options, those the controller
/// named `name` has.
fn s4_options(ui: &mut Ui, s4: &mut fades_control::s4_options::S4Options, name: &str) {
    use fades_control::s4_options::{has_pickers, is_s4};
    if !is_s4(name) {
        return;
    }
    ui.add_space(6.0);
    search::heading(ui, "S4");
    if has_pickers(name) {
        search::check(
            ui,
            &mut s4.shift_flip,
            "Double SHIFT: tap flips hot cue banks, hold opens the pad modes",
        )
        .on_hover_text(tr(
            "Tap SHIFT twice quickly: the four colour pads play hot cues 5–8 and pulse \
             slowly; tap twice again for 1–4. Tap, then hold SHIFT: pads 1–4 pick the mode \
             while SHIFT is held: hot cues and stems, hot cues 1–8, beat jump, loops. A \
             quick double tap brings beat jump or loops back to hot cues.",
        ));
        search::check(
            ui,
            &mut s4.fx_picker,
            "SIZE / UNDO / REC / PLAY + channel CUE pick the FX knob's effect",
        )
        .on_hover_text(tr(
            "Hold SIZE, UNDO, REC or PLAY and press a channel's CUE: its FX knob plays the \
             filter, mixer FX 1, 2 or 3. Off, those four buttons run the loop recorder \
             without SHIFT.",
        ));
    }
    search::check(
        ui,
        &mut s4.jog_touch,
        "Touching the jog wheel holds the track",
    )
    .on_hover_text(tr(
        "Off, touching the top of the wheel does nothing: turning it only bends the \
             tempo, as by its edge.",
    ));
}

/// The chosen native controller's page: the sections its hardware has.
fn native_page(
    ui: &mut Ui,
    s: &mut Settings,
    controls: &mut Controls,
    native: Option<&'static str>,
    previews: &mut screens::Previews,
) {
    let Some(name) = native else {
        return;
    };
    controls.device_section(ui, name);
    let Some(has) = fades_control::kontrol::features(name) else {
        return;
    };
    ui.add_space(6.0);
    if has.jogs {
        ui.horizontal(|ui| {
            search::title(ui, "Jog mode at start-up:");
            search::radio(ui, &mut s.jog_turntable, false, "Jog");
            if has.motors {
                search::radio(ui, &mut s.jog_turntable, true, "TT (turntable)");
            } else {
                search::radio(ui, &mut s.jog_turntable, true, "Vinyl (touch to scratch)");
            }
        });
    }
    if has.tempo_fader {
        ui.horizontal(|ui| {
            search::title(ui, "Tempo fader:");
            search::radio(ui, &mut s.tempo_fader_relative, true, "Relative");
            search::radio(ui, &mut s.tempo_fader_relative, false, "Absolute");
        })
        .response
        .on_hover_text(tr(
            "Relative: moving the fader changes the tempo by that much, wherever it is. \
             Absolute: the fader position is the tempo. SHIFT + SYNC locks the tempo at 0 %.",
        ));
    }
    if has.motors {
        ui.horizontal(|ui| {
            search::title(ui, "Turntable base speed:");
            search::radio(ui, &mut s.platter_45, false, "33.3 RPM");
            search::radio(ui, &mut s.platter_45, true, "45 RPM");
        })
        .response
        .on_hover_text(tr(
            "How fast the platter turns in TT mode while the deck plays",
        ));
        ui.label(
            RichText::new(tr(
                "In TT mode the motor turns the platter and the track follows it: touch to \
                 scratch, SHIFT + PLAY lets it run down. The tempo fader moves platter and track \
                 ±8 %; SYNC does not apply.",
            ))
            .weak(),
        );
    }
    if has.jogs {
        ui.label(RichText::new(tr("Jog sensitivity: Transport page.")).weak());
    }
    s4_options(ui, &mut s.s4, name);
    if has.touch_strip {
        ui.label(
            RichText::new(tr(
                "Touch strip: each half moves the deck on its side, and SHIFT seeks a stopped \
                 deck. Hold a finger on it and press a loop or FX button to use it for that.",
            ))
            .weak(),
        );
    }
    if has.sound_card {
        ui.label(RichText::new(tr("Built-in sound card: choose it in Audio Setup.")).weak());
    }
    if has.calibration || has.stored_calibration {
        ui.add_space(6.0);
        search::heading(ui, "Calibration");
        if has.calibration {
            controls.calibration_section(ui, Some(name));
        } else {
            ui.label(RichText::new(tr("Uses the calibration saved in the controller.")).weak());
        }
    }
    if has.screens {
        ui.add_space(6.0);
        let size = fades_control::kontrol::layout(name)
            .and_then(|l| l.screens)
            .map_or((crate::screen::WIDTH, crate::screen::HEIGHT), |p| {
                (p.width, p.height)
            });
        screens::screens(ui, s, previews, size);
    }
}

/// A page in the list on the left: the open one is lit in the mode blue.
fn page_row(ui: &mut Ui, open: bool, text: &str) -> egui::Response {
    let p = crate::toolkit::palette();
    let size = egui::vec2(ui.available_width(), 26.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let fill = if open {
        Some(p.lit)
    } else if response.hovered() {
        Some(p.control_hover)
    } else {
        None
    };
    let painter = ui.painter_at(rect);
    if let Some(fill) = fill {
        painter.rect_filled(rect, 3.0, fill);
    }
    let ink = if open {
        crate::toolkit::ink_on(p.lit)
    } else {
        p.text
    };
    painter.text(
        rect.left_center() + egui::vec2(10.0, 0.0),
        egui::Align2::LEFT_CENTER,
        text,
        crate::toolkit::sans(13.0),
        ink,
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controller_section_is_named_after_the_model() {
        let x1 = Some(fades_control::kontrol::x1mk2::NAME);
        assert_eq!(Section::Native.title_for(x1), "Kontrol X1 MK2");
        assert_eq!(Section::Mixer.title_for(x1), Section::Mixer.title());
    }

    #[test]
    fn every_native_controller_gets_a_page_with_its_own_sections() {
        let ctx = egui::Context::default();
        let mut controls = Controls::detached();
        let mut previews = screens::Previews::default();
        for model in fades_control::controller::models() {
            let mut s = Settings::default();
            let titles = std::cell::RefCell::new(Vec::new());
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    *titles.borrow_mut() = search::Search::collect(ui, |ui| {
                        native_page(ui, &mut s, &mut controls, Some(model.name), &mut previews);
                    });
                });
            });
            out.textures_delta.clear();
            let titles = titles.into_inner();
            let has = fades_control::kontrol::features(model.name).expect("features");
            let shows = |t: &str| titles.iter().any(|x| x == t);
            assert_eq!(shows("Jog mode at start-up:"), has.jogs, "{}", model.name);
            assert_eq!(shows("Tempo fader:"), has.tempo_fader, "{}", model.name);
            assert_eq!(shows("Turntable base speed:"), has.motors, "{}", model.name);
            assert_eq!(
                shows("Calibration"),
                has.calibration || has.stored_calibration,
                "{}",
                model.name
            );
        }
    }

    #[test]
    fn buffer_slider_moves_in_steps_of_64_inside_the_device_range() {
        assert_eq!(buffer_steps((14, 4096)), Some((64, 4096)));
        assert_eq!(buffer_steps((100, 1000)), Some((128, 960)));
        assert_eq!(buffer_steps((65, 100)), None);
    }

    #[test]
    fn latency_is_the_buffer_plus_what_the_device_adds() {
        let measured = Duration::from_secs_f64(688.0 / 44_100.0);
        let [p, o, all] = latency_readout(512, measured, 44_100);
        assert!((p - 11.6).abs() < 1e-9, "{p}");
        assert!((o - 4.0).abs() < 1e-9, "{o}");
        assert!((all - 15.6).abs() < 1e-9, "{all}");
        assert_eq!(
            latency_readout(256, Duration::ZERO, 48_000),
            [5.3, 0.0, 5.3]
        );
    }

    #[test]
    fn a_section_asked_for_shows_its_page() {
        let ctx = egui::Context::default();
        let mut prefs = Prefs::new();
        // Already open: opening lists the sound devices.
        prefs.open = true;
        prefs.search.query = "jog".to_owned();
        prefs.open_section(&ctx, Section::Tagging);
        assert!(prefs.open);
        assert_eq!(prefs.page, Page::Library);
        assert!(prefs.search.query.is_empty(), "the page shows, not results");
    }

    #[test]
    fn the_search_box_keeps_focus_when_the_first_letter_indexes_the_pages() {
        let ctx = egui::Context::default();
        let mut prefs = Prefs::new();
        prefs.open = true;
        let mut settings = Settings::default();
        let mut controls = Controls::detached();
        let mut kits = KitLibrary::none();
        let mut frame = |prefs: &mut Prefs, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                events,
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                prefs.window(ui.ctx(), &mut settings, None, &mut controls, &mut kits);
            });
            output.textures_delta.clear();
        };
        frame(&mut prefs, Vec::new());
        ctx.memory_mut(|m| m.request_focus(prefs.search_box));
        frame(&mut prefs, Vec::new());
        for letter in ["m", "i", "x"] {
            frame(&mut prefs, vec![egui::Event::Text(letter.into())]);
            frame(&mut prefs, Vec::new());
        }
        assert_eq!(prefs.search.query, "mix", "every letter reached the box");
        assert!(prefs.search.index.is_some(), "the pages were indexed");
    }
}
