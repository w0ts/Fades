use crate::toolkit::text;
use crate::toolkit::{Space, Type};
use std::time::Duration;

use eframe::egui::{self, RichText, ScrollArea, Ui};
use fades_engine::{DECKS, StreamInfo};

use crate::controls::Controls;
use crate::i18n::tr;
use crate::kits::KitLibrary;
use crate::status::DeckType;

mod addon_files;
pub(crate) mod backup;
mod bridge_box;
/// The part of the `full` screen inside the safe area `insets` (the status
/// bar, the notch, the home indicator): where a full-screen modal draws its
/// bar and pages.
pub(crate) fn screen_inner(full: egui::Rect, insets: egui::epaint::MarginF32) -> egui::Rect {
    egui::Rect::from_min_max(
        full.min + egui::vec2(insets.left, insets.top),
        full.max - egui::vec2(insets.right, insets.bottom),
    )
}

mod dvs;
mod dvs_log;
#[cfg(test)]
mod dvs_tests;
mod effects;
mod fades_sync;
pub(crate) mod fades_sync_ask;
mod fades_sync_devices;
mod fades_sync_guest;
mod fades_sync_reach;
mod fades_sync_removal;
pub(crate) mod fades_sync_scope;
mod fades_sync_share;
#[cfg(test)]
mod fades_sync_tests;
#[cfg(test)]
mod feature_switch_tests;
mod groups;
mod kits;
mod layouts;
#[cfg(test)]
mod mixing_tests;
mod next;
mod pages;
mod received_move;
mod retag;
mod screens;
pub(crate) mod search;
mod settings;
mod trash;
mod tree_nodes;
mod wifi;
mod wifi_receive;

use crate::select::select;
pub(crate) use addon_files::Listed as AddonListed;
pub(crate) use fades_sync::{banner_text, switch_sync};
pub use groups::Page;
pub use pages::device_combo;
use pages::{
    analysis, external_sync, feature_switches, file_management_page, general, global_settings,
    input_routing, loading, loop_recorder, mix_recorder, mixer_section, music_folder,
    output_routing, sample_decks, transport,
};
pub use settings::{
    DeviceAudio, DeviceRouting, InputRouting, MainOutput, Monitor, Settings, keep_backup,
    stem_model_path, ui_state_path,
};
pub(crate) use settings::{last_whole, settings_path};
pub(crate) use wifi_receive::{receiving, switch_receive};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    AudioSetup,
    OutputRouting,
    InputRouting,
    ExternalSync,
    /// This person's own devices: pairing, taking a computer's library,
    /// and what to keep in step between them.
    FadesSync,
    /// Receiving what other people send: the Receive switch and its lists.
    FadesShare,
    /// The daily backup of the library and the settings, and restore.
    Backup,
    Transport,
    Layouts,
    Loading,
    SampleDecks,
    Mixer,
    Effects,
    DrumMachine,
    MixRecorder,
    LoopRecorder,
    BrowserDetails,
    FileManagement,
    Analysis,
    Next,
    Tagging,
    ControllerManager,
    Native,
    /// The feature switches at the top of the General page.
    Features,
    /// How the app gets its new versions: an add-on's rows.
    Updates,
    /// The add-ons' own settings.
    Addon,
    /// The device test, and the limits it sets.
    Performance,
    /// The look of the app on this device.
    General,
    /// The DVS decks: their tuning, the inputs' calibration, each deck's
    /// own settings.
    Dvs,
}

impl Section {
    const ALL: [Self; 29] = [
        Self::AudioSetup,
        Self::OutputRouting,
        Self::InputRouting,
        Self::ExternalSync,
        Self::FadesSync,
        Self::FadesShare,
        Self::Backup,
        Self::Transport,
        Self::Layouts,
        Self::Loading,
        Self::SampleDecks,
        Self::Mixer,
        Self::Effects,
        Self::DrumMachine,
        Self::MixRecorder,
        Self::LoopRecorder,
        Self::BrowserDetails,
        Self::FileManagement,
        Self::Analysis,
        Self::Next,
        Self::Tagging,
        Self::ControllerManager,
        Self::Native,
        Self::Features,
        Self::Updates,
        Self::Addon,
        Self::Performance,
        Self::General,
        Self::Dvs,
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
            Self::FadesSync => "Sync & Share",
            Self::FadesShare => "Fades Share",
            Self::Backup => "Backup",
            Self::Transport => "Transport",
            Self::Layouts => "Layouts",
            Self::Loading => "Loading",
            Self::SampleDecks => "Sample Decks",
            Self::Mixer => "Mixer",
            Self::Effects => "Effects",
            Self::DrumMachine => "Drum Machine",
            Self::MixRecorder => "Mix Recorder",
            Self::LoopRecorder => "Loop Recorder",
            Self::BrowserDetails => "Browser Details",
            Self::FileManagement => "File Management",
            Self::Analysis => "Analysis",
            Self::Next => "Next",
            Self::Tagging => "Tagging",
            Self::ControllerManager => "Controller Manager",
            Self::Native => "Controller",
            Self::Features => "Features",
            Self::Updates => "Updates",
            Self::Addon => "Add-on",
            Self::Performance => "Performance",
            Self::General => "General",
            Self::Dvs => "DVS",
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
    About,
    ShowLogFile,
    ShowDvsLogFolder,
    ResetSettings,
    /// The setup from its first step.
    RunSetup,
    /// The add-on at this place in the list was switched on: asked about like a new one.
    AskAddon(usize),
    /// Another music folder.
    MusicFolder,
    /// What there is to do about the move into it.
    Move(crate::setup::move_view::Action),
    ClearStemCache,
    EmptyTrash,
    /// How long Fades' own trash keeps deleted files.
    KeepDeletedFor(crate::trash::KeepFor),
}

/// The window Preferences open in.
fn viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("preferences")
}

pub struct Prefs {
    pub open: bool,
    /// What Fades' own trash holds; none where the system's is used.
    pub(crate) trash: Option<crate::browser::TrashHeld>,
    /// The add-ons' files; `None` in a program that opens none.
    pub(crate) addon_files: Option<Vec<addon_files::Listed>>,
    /// Where the hub's column of buttons starts, when the screen is to stop
    /// there and leave it as the way back (no Done then).
    pub(crate) beside: Option<f32>,
    page: Page,
    devices: Vec<String>,
    search: search::Search,
    search_box: egui::Id,
    native: Option<&'static str>,
    screen_previews: screens::Previews,
    bridge_box: bridge_box::BridgeBox,
    kit: kits::KitEditor,
    layouts: layouts::LayoutEditor,
    pub deck_setup: crate::layouts::DeckSetup,
    /// What each deck reads of its record, for the DVS page (set by the app
    /// each frame the page shows).
    pub(crate) dvs: [crate::timecode::DeckMonitor; DECKS],
    pub preview: Option<fades_engine::Track>,
    /// Kits, and sounds of kits, the person deleted.
    pub(crate) kits_to_trash: Vec<(std::path::PathBuf, crate::trash::What)>,
    pub output_latency: Duration,
    /// Whether the list of the input pairs is open (the app clears it
    /// before each frame's drawing).
    pub(crate) input_pairs_open: bool,
    /// The meter strip's sampler (`meters`): runs while the Performance page draws.
    pub(crate) meters: crate::meters::Meters,
    buffer_drag: Option<u32>,
    model: next::Model,
    /// Wi-Fi sync's manager, shared with the app (`None` in the page tests).
    pub(crate) wifi: Option<crate::wifi_sync::Handle>,
    /// Fades Sync's host, shared with the app (`None` in the page tests).
    pub(crate) sync: Option<crate::sync_host::Handle>,
    /// The Backup section's state (`prefs/backup.rs`).
    pub(crate) backup: backup::State,
    /// The Performance page's device test: what it shows (set by the app each
    /// frame) and what the person asked for.
    pub(crate) device_test: crate::device_test::ui::View,
}

impl Prefs {
    pub fn new() -> Self {
        Self {
            open: false,
            beside: None,
            page: Page::Audio,
            devices: Vec::new(),
            search: search::Search::default(),
            search_box: egui::Id::NULL,
            native: None,
            screen_previews: screens::Previews::default(),
            bridge_box: bridge_box::BridgeBox::default(),
            kit: kits::KitEditor::default(),
            layouts: layouts::LayoutEditor::default(),
            deck_setup: crate::layouts::DeckSetup::default(),
            dvs: std::array::from_fn(|_| crate::timecode::DeckMonitor::default()),
            preview: None,
            kits_to_trash: Vec::new(),
            output_latency: Duration::ZERO,
            input_pairs_open: false,
            meters: crate::meters::Meters::new(),
            buffer_drag: None,
            model: next::Model::default(),
            wifi: None,
            sync: None,
            backup: backup::State::default(),
            device_test: crate::device_test::ui::View::default(),
            trash: None,
            addon_files: None,
        }
    }

    /// The output devices the app's scan listed last (listing them here
    /// would wait on the system).
    pub(crate) fn set_devices(&mut self, devices: &[String]) {
        self.devices = devices.to_vec();
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.search.index = None;
        }
    }

    /// Opens Preferences on `page` (the contrast audit walks every page).
    #[cfg(test)]
    pub(crate) fn show_page(&mut self, page: Page) {
        if !self.open {
            self.toggle();
        }
        self.page = page;
    }

    pub fn open_layouts(&mut self) {
        if !self.open {
            self.toggle();
        }
        self.page = Page::Layouts;
        self.layouts.scroll_to = true;
    }

    /// Whether the open page is the one `section` is on.
    pub(crate) fn shows(&self, section: Section) -> bool {
        self.open && self.page == Page::of(section)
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
            self.page = Page::General;
        }
        // Preferences open in a window of their own, beside the decks.
        let builder = egui::ViewportBuilder::default()
            .with_title(tr("Preferences"))
            .with_inner_size([900.0, 620.0])
            .with_min_inner_size([640.0, 400.0]);
        let id = viewport();
        ctx.show_viewport_immediate(id, builder, |root, _| {
            // Esc closes the window when nothing in it takes the Esc first.
            let escaped = crate::escape::begin(root.ctx(), false, true, false)
                == Some(crate::escape::Layer::Window);
            egui::CentralPanel::default().show(root, |ui| {
                changes = self.contents(ui, ctx, settings, audio, controls, kits);
            });
            if escaped || root.ctx().input(|i| i.viewport().close_requested()) {
                open = false;
            }
            crate::escape::end(root.ctx());
        });
        // The contents may have closed it too (the screen's back button).
        self.open = self.open && open;
        changes
    }

    /// The pages and their list: what both the window and the screen show.
    fn contents(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        settings: &mut Settings,
        audio: Option<&StreamInfo>,
        controls: &mut Controls,
        kits: &mut KitLibrary,
    ) -> Changes {
        let mut changes = Changes::default();
        if !self.search.query.trim().is_empty() && self.search.index.is_none() {
            self.search.index = Some(self.index(ui, ctx, settings, audio, controls, kits));
        }
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(if cfg!(target_os = "ios") {
                    210.0
                } else {
                    170.0
                });
                self.search_box = ui
                    .add(
                        egui::TextEdit::singleline(&mut self.search.query)
                            .id_salt("prefs-search")
                            .hint_text("🔍 Search settings")
                            .desired_width(f32::INFINITY),
                    )
                    .id;
                ui.add_space(Space::S);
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
                self.search.begin(ui);
                ScrollArea::vertical()
                    .id_salt("page")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        changes =
                            self.group_ui(self.page, ui, ctx, settings, audio, controls, kits);
                    });
            });
        });
        changes
    }

    /// Preferences as a screen of their own over the whole window (the
    /// compact hub, where there are no windows), like a full-screen modal:
    /// the screen's colour covers everything, the deck strips and meters
    /// in the safe area too; the bar and the pages stay inside the safe
    /// area. Done at the top right (a finger tall) and the swipe in from
    /// the left edge (`App::back_requested`) leave it. With `beside` set it
    /// stops at the column of buttons, which takes Done's place; on a phone
    /// the title goes too, for the room.
    pub fn screen(
        &mut self,
        ctx: &egui::Context,
        settings: &mut Settings,
        audio: Option<&StreamInfo>,
        controls: &mut Controls,
        kits: &mut KitLibrary,
    ) -> Changes {
        let mut changes = Changes::default();
        let full = ctx.viewport_rect();
        let mut inner = screen_inner(full, ctx.input(egui::InputState::safe_area_insets).0);
        let mut cover = full;
        if let Some(column) = self.beside {
            cover.max.x = column;
            inner.max.x = inner.max.x.min(column);
        }
        let fill = crate::theme::get(ctx).surface;
        let touch = crate::phone::TOUCH_TARGET / ctx.zoom_factor();
        egui::Area::new(egui::Id::unique("prefs screen"))
            .order(egui::Order::Foreground)
            .fixed_pos(cover.min)
            .show(ctx, |ui| {
                ui.set_min_size(cover.size());
                ui.set_max_size(cover.size());
                ui.painter().rect_filled(cover, 0.0, fill);
                // Taps on the covered strips go nowhere.
                ui.interact(
                    cover,
                    ui.scope_id().with("cover"),
                    egui::Sense::click_and_drag(),
                );
                let margin = Space::S;
                let body = inner.shrink(margin);
                ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                    // A page wider than its room is cut at the column, not
                    // drawn over it.
                    ui.shrink_clip_rect(inner);
                    ui.set_min_size(body.size());
                    let phone = crate::phone::on(ctx);
                    ui.horizontal(|ui| {
                        if phone && self.beside.is_some() {
                            return;
                        }
                        ui.set_min_height(touch);
                        ui.heading(tr("Preferences"));
                        if self.beside.is_some() {
                            return;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label = tr("Done");
                            let done = crate::toolkit::Button::new(label)
                                .role(crate::toolkit::Role::Primary)
                                .size(egui::vec2(touch * 2.0, touch));
                            if ui.add(done).clicked() {
                                self.open = false;
                            }
                        });
                    });
                    if !(phone && self.beside.is_some()) {
                        ui.add_space(Space::S);
                    }
                    changes = self.contents(ui, ctx, settings, audio, controls, kits);
                });
            });
        changes
    }

    fn page_list(&mut self, ui: &mut Ui, features: &crate::features::Features) {
        for page in Page::shown(self.native, features) {
            if page_row(ui, self.page == page, &page.title()).clicked() {
                self.page = page;
            }
        }
    }

    fn results(&mut self, ui: &mut Ui, features: &crate::features::Features) {
        let results = self.search.results(self.native, features);
        if results.is_empty() {
            text::note(ui, tr("No setting found."));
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
        let sections = page.visible(self.native, &s.features);
        let mut changes = Changes::default();
        for (n, &section) in sections.iter().enumerate() {
            // An external mixer does the mixing itself: no Mixer section.
            if section == Section::Mixer && s.external_mixer.on {
                continue;
            }
            if n > 0 {
                ui.add_space(Space::XL);
                ui.separator();
            }
            // The Internal / External switch: after the device setup, above
            // the routing it changes.
            if section == Section::OutputRouting {
                let before = s.external_mixer.on;
                search::mixing_mode(ui, &mut s.external_mixer.on);
                ui.add_space(Space::L);
                changes.settings |= s.external_mixer.on != before;
            }
            // Every page starts with the same first-level title, underlined,
            // and so does each section after it.
            search::section_title(ui, section.title_for(self.native));
            ui.add_space(Space::M);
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
    ) -> Vec<search::Indexed> {
        let mut hidden = ui.new_child(egui::UiBuilder::new().id_salt("prefs-index").invisible());
        let mut index = Vec::new();
        let sections = Page::ALL
            .into_iter()
            .flat_map(|p| p.searchable(self.native, &settings.features))
            .collect::<Vec<_>>();
        for page in sections {
            if page == Section::ControllerManager {
                continue;
            }
            let mut copy = settings.clone();
            let titles = search::Search::collect_words(&mut hidden, |ui| {
                ui.push_id(page.title_for(self.native), |ui| {
                    self.page_ui(page, ui, ctx, &mut copy, audio, controls, kits);
                });
            });
            index.extend(titles.into_iter().map(|(t, also)| (page, t, also)));
        }
        let mut on = settings.external_mixer.on;
        let titles = search::Search::collect_words(&mut hidden, |ui| {
            search::mixing_mode(ui, &mut on);
        });
        index.extend(
            titles
                .into_iter()
                .map(|(t, also)| (Section::AudioSetup, t, also)),
        );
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
        let before = s.clone();
        let mut restart = false;
        let mut deck_types = [None; DECKS];
        let mut load_layout = None;
        let mut global = None;
        match page {
            Section::AudioSetup => restart = self.audio_setup(ui, s, audio),
            Section::OutputRouting => restart = output_routing(ui, s, audio),
            Section::InputRouting => self.input_pairs_open = input_routing(ui, s, audio),
            Section::Dvs => {
                dvs::section(ui, s, audio.map_or(0, |a| a.inputs), &self.dvs);
            }
            Section::Transport => {
                transport(ui, s, controls.native_connected(fades_control::s4mk3::NAME));
            }
            Section::Layouts => load_layout = self.layouts.ui(ui, s, &self.deck_setup),
            Section::Loading => loading(ui, s),
            Section::Features => {
                feature_switches(ui, s);
                // Sample decks switched off: their decks turn back to tracks.
                let samples_off = before.features.on(crate::features::Feature::SampleDecks)
                    && !s.features.on(crate::features::Feature::SampleDecks);
                deck_types = std::array::from_fn(|d| {
                    let status = &s.status.decks[d];
                    (samples_off && DeckType::of(status.deck_kind, status.live) == DeckType::Sample)
                        .then_some(DeckType::Track)
                });
            }
            Section::SampleDecks => sample_decks(ui, s),
            Section::Mixer => mixer_section(ui, s),
            Section::Effects => effects::effects(ui, s),
            Section::MixRecorder => mix_recorder(ui, s),
            Section::LoopRecorder => loop_recorder(ui, s),
            Section::ExternalSync => external_sync(ui, s, &controls.output_ports()),
            Section::FadesSync => fades_sync::section(ui, s, self.sync.as_ref()),
            Section::FadesShare => wifi::share_section(ui, s, self.wifi.as_ref()),
            Section::Backup => backup::section(ui, &mut self.backup),
            Section::DrumMachine => self.drum_machine(ui, kits),
            Section::BrowserDetails => Self::browser_details(ui, s),
            Section::FileManagement => {
                let asked = self.trash.and_then(|held| trash::section(ui, held));
                global = music_folder(ui, s)
                    .or_else(|| file_management_page(ui, s, self.device_test.status.using))
                    .or(asked);
                received_move::section(ui, s, self.sync.as_ref(), self.wifi.as_ref());
            }
            Section::Analysis => analysis(ui, s),
            Section::Next => next::next(ui, s, &mut self.model),
            Section::ControllerManager => {
                let learning = controls.learning();
                controllers(ui, ctx, s, controls, &mut self.screen_previews);
                bridge_box::rows(ui, &mut self.bridge_box);
                // Learn mode works on the main window: Preferences step aside.
                if !learning && controls.learning() {
                    self.open = false;
                }
            }
            // Drawn inside the Controller Manager; here only to be searched.
            Section::Native => native_page(ui, s, controls, self.native, &mut self.screen_previews),
            Section::Updates => crate::addon::update_rows(ui),
            Section::Addon => crate::addon::settings_rows(ui),
            Section::Performance => {
                // The meters sit with the test: they run while this page draws.
                self.meters.touch();
                crate::meters::strip(ui, &self.meters.snapshot());
                crate::device_test::ui::section(ui, s, &mut self.device_test);
                ui.add_space(Space::L);
                diagnose_row(ui, s);
            }
            Section::General => {
                general(ui, s);
                ui.add_space(Space::L);
                let folder = dvs_log::rows(ui, s);
                ui.add_space(Space::L);
                global = global_settings(ui).or(folder);
                if let Some(files) = &self.addon_files {
                    ui.add_space(Space::L);
                    global = addon_files::rows(ui, &mut s.addon_answers, files).or(global);
                }
            }
            other @ Section::Tagging => retag::page(ui, s, other),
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
            .spacing(Space::FORM)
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
            });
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

/// The Diagnose switch (`spikes`): one line, its hint beside it.
fn diagnose_row(ui: &mut Ui, s: &mut Settings) {
    ui.horizontal(|ui| {
        search::check_with(
            ui,
            &mut s.diagnose,
            "Diagnose",
            "spike dropout audio load recorder log",
        );
        text::hint(
            ui,
            tr("Writes what ran around each audio spike to Logs/spikes"),
        );
    });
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
    controls.offer(&s.features);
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
    ui.add_space(Space::M);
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
    ui.add_space(Space::M);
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
        text::note(
            ui,
            tr(
                "In TT mode the motor turns the platter and the track follows it: touch to \
                 scratch, SHIFT + PLAY lets it run down. The tempo fader moves platter and track \
                 ±8 %; SYNC does not apply.",
            ),
        );
    }
    if has.jogs {
        text::note(ui, tr("Jog sensitivity: Transport page."));
    }
    s4_options(ui, &mut s.s4, name);
    if has.touch_strip {
        text::note(
            ui,
            tr(
                "Touch strip: each half moves the deck on its side, and SHIFT seeks a stopped \
                 deck. Hold a finger on it and press a loop or FX button to use it for that.",
            ),
        );
    }
    if has.sound_card {
        text::note(ui, tr("Built-in sound card: choose it in Audio Setup."));
    }
    if has.calibration || has.stored_calibration {
        ui.add_space(Space::M);
        search::heading(ui, "Calibration");
        if has.calibration {
            controls.calibration_section(ui, Some(name));
        } else {
            text::note(ui, tr("Uses the calibration saved in the controller."));
        }
    }
    if has.screens {
        ui.add_space(Space::M);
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
    let row = if cfg!(target_os = "ios") { 40.0 } else { 26.0 };
    let size = egui::vec2(ui.available_width(), row);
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
        crate::toolkit::sans(Type::BODY),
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

    /// Draws the window once per entry of `events`.
    fn frames(prefs: &mut Prefs, settings: &mut Settings, frames: Vec<Vec<egui::Event>>) {
        let ctx = egui::Context::default();
        let mut controls = Controls::detached();
        let mut kits = KitLibrary::none();
        for events in frames {
            let input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                prefs.window(ui.ctx(), settings, None, &mut controls, &mut kits);
            });
            output.textures_delta.clear();
        }
    }

    /// What searching `query` finds, each with the page it opens.
    fn found(query: &str) -> Vec<(String, Page)> {
        let mut prefs = Prefs::new();
        prefs.open = true;
        query.clone_into(&mut prefs.search.query);
        let mut settings = Settings::default();
        frames(&mut prefs, &mut settings, vec![Vec::new()]);
        prefs
            .search
            .results(None, &settings.features)
            .into_iter()
            .map(|(section, title)| (title, Page::of(section)))
            .collect()
    }

    #[test]
    fn the_next_settings_are_found_on_their_own_page() {
        crate::addon::unregister_all();
        let found = found("transition style");
        assert!(
            found.contains(&("Transition style:".to_owned(), Page::Next)),
            "{found:?}"
        );
        let ctx = egui::Context::default();
        let mut prefs = Prefs::new();
        prefs.open_section(&ctx, Section::Next);
        assert_eq!(prefs.page, Page::Next);
    }

    /// The FX units' count is set from the FX row's and the mixer's
    /// right-click panels; the pre-selection list and the mixer FX slots are
    /// not on the Effects page.
    #[test]
    fn the_effects_page_has_no_pre_selection_and_no_mixer_fx_slots() {
        crate::addon::unregister_all();
        assert_eq!(found("2 fx units"), []);
        for kept in ["FX unit routing", "Restore parameters when switching FX"] {
            assert!(
                found(kept).contains(&(kept.to_owned(), Page::Effects)),
                "{kept}"
            );
        }
        assert_eq!(found("FX pre-selection"), []);
        assert_eq!(found("Mixer FX slot 1"), []);
    }

    struct Plugged;

    impl crate::addon::Addon for Plugged {
        fn name(&self) -> String {
            "Plugged".into()
        }

        fn settings_ui(&mut self, ui: &mut Ui) {
            search::check(ui, &mut false, "Plugged switch");
        }

        fn updates_ui(&mut self, ui: &mut Ui) {
            search::title(ui, "Plugged update token");
        }
    }

    #[test]
    fn an_addons_settings_are_found_on_its_page_and_its_updates_on_its_page() {
        crate::addon::register(vec![Box::new(Plugged)]);
        let switch = found("plugged switch");
        let token = found("plugged update token");
        let tagging = found("filling the library");
        crate::addon::unregister_all();
        assert_eq!(switch, [("Plugged switch".to_owned(), Page::Addon)]);
        assert_eq!(token, [("Plugged update token".to_owned(), Page::Addon)]);
        assert!(
            tagging.iter().all(|(_, page)| *page == Page::Library),
            "the add-on's rows left Tagging: {tagging:?}"
        );
    }

    #[test]
    fn without_an_addon_its_page_falls_back_to_general() {
        crate::addon::unregister_all();
        let mut prefs = Prefs::new();
        prefs.open = true;
        prefs.page = Page::Addon;
        frames(&mut prefs, &mut Settings::default(), vec![Vec::new()]);
        assert_eq!(prefs.page, Page::General);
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

    #[test]
    fn esc_leaves_the_search_box_first_then_closes_the_window() {
        let ctx = egui::Context::default();
        let mut prefs = Prefs::new();
        prefs.open = true;
        let mut settings = Settings::default();
        let mut controls = Controls::detached();
        let mut kits = KitLibrary::none();
        let mut frame = |prefs: &mut Prefs, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                prefs.window(ui.ctx(), &mut settings, None, &mut controls, &mut kits);
            });
            output.textures_delta.clear();
        };
        let escape = || egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut prefs, Vec::new());
        ctx.memory_mut(|m| m.request_focus(prefs.search_box));
        frame(&mut prefs, vec![egui::Event::Text("mix".into())]);
        frame(&mut prefs, Vec::new());
        assert!(ctx.memory(|m| m.has_focus(prefs.search_box)));
        frame(&mut prefs, vec![escape()]);
        assert!(prefs.open, "the first Esc only leaves the search box");
        assert!(!ctx.memory(|m| m.has_focus(prefs.search_box)));
        assert_eq!(prefs.search.query, "mix", "what was typed stays");
        frame(&mut prefs, vec![escape()]);
        assert!(!prefs.open, "the second Esc closes Preferences");
    }
}
