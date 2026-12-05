use std::path::PathBuf;

use fades_engine::{
    Config, DECKS, EffectKind, EqModel, FX_UNITS, FilterModel, FxMode, FxRouting, LimiterModel,
    MIXER_FX_MAX_FADE_S, MIXER_FX_SLOTS, MixerFx,
};
use serde::{Deserialize, Serialize};

use crate::columns::ColumnLayout;
use crate::waveform::{WaveMode, WavePalette, WaveStyle};

/// A list saved as a list, a single value, or nothing.
fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        Many(Vec<String>),
        One(Option<String>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::Many(all) => all,
        OneOrMany::One(one) => one.into_iter().collect(),
    })
}

/// `outputs` with `port` switched on or off.
pub(crate) fn switched(outputs: &[String], port: &str, on: bool) -> Vec<String> {
    let others = outputs.iter().filter(|o| *o != port).cloned();
    if on {
        others.chain(std::iter::once(port.to_owned())).collect()
    } else {
        others.collect()
    }
}

pub(crate) fn settings_path() -> PathBuf {
    if let Some(path) = fades_formats::env::var_os("FADES_SETTINGS") {
        return PathBuf::from(path);
    }
    crate::dirs::data().join("settings.json")
}

pub fn stem_model_path() -> PathBuf {
    settings_path()
        .with_file_name("models")
        .join(fades_separate::MODEL_FILE)
}

pub fn ui_state_path() -> PathBuf {
    settings_path().with_file_name("ui-state.ron")
}

fn default_recordings_dir() -> PathBuf {
    crate::dirs::music().join("Recordings")
}

pub fn keep_backup(path: &std::path::Path) {
    let mut backup = path.as_os_str().to_owned();
    backup.push(".bak");
    if let Err(e) = std::fs::copy(path, &backup) {
        log::warn!("cannot back up {}: {e}", path.display());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InputRouting {
    pub decks: [Option<(u16, u16)>; DECKS],
    pub microphone: Option<(u16, u16)>,
    #[serde(default)]
    pub send: Option<(u16, u16)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)]
pub struct ExternalMixer {
    pub on: bool,
    pub decks: [Option<(u16, u16)>; DECKS],
    pub preview: Option<(u16, u16)>,
    pub fx_return: Option<(u16, u16)>,
    pub headroom_db: f32,
    pub headroom_on_meters: bool,
    pub auto_gain: bool,
    pub master_volume_control: bool,
    pub eq_gain_control: bool,
    pub fx_control: bool,
}

impl Default for ExternalMixer {
    fn default() -> Self {
        Self {
            on: false,
            decks: [None; DECKS],
            preview: None,
            fx_return: None,
            headroom_db: 0.0,
            headroom_on_meters: false,
            auto_gain: true,
            master_volume_control: false,
            eq_gain_control: false,
            fx_control: false,
        }
    }
}

impl ExternalMixer {
    pub fn outputs(&self) -> fades_engine::Outputs {
        if !self.on {
            return fades_engine::Outputs::Internal;
        }
        fades_engine::Outputs::External(fades_engine::ExternalOutputs {
            decks: self.decks,
            preview: self.preview,
            fx_return: self.fx_return,
        })
    }

    pub fn lock(&self) -> crate::mixer_view::MixerLock {
        crate::mixer_view::MixerLock {
            channel: self.on,
            eq_gain: self.on && !self.eq_gain_control,
            master: self.on && !self.master_volume_control,
            fx: self.on && !self.fx_control,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeviceAudio {
    pub buffer_frames: Option<u32>,
    pub monitor: Monitor,
    #[serde(default)]
    pub routing: Option<DeviceRouting>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceRouting {
    pub sample_rate: Option<u32>,
    pub external: bool,
    pub decks: [Option<(u16, u16)>; DECKS],
    pub preview: Option<(u16, u16)>,
    pub fx_return: Option<(u16, u16)>,
    pub inputs: InputRouting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RecordingSource {
    #[default]
    Internal,
    Deck(usize),
    Send,
}

impl RecordingSource {
    pub fn engine(self, inputs: &InputRouting) -> fades_engine::RecordSource {
        use fades_engine::RecordSource::{Input, Master};
        match self {
            Self::Internal => Master,
            Self::Deck(d) => Input(inputs.decks.get(d).copied().flatten()),
            Self::Send => Input(inputs.send),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Monitor {
    #[default]
    Auto,
    None,
    Channels(u16, u16),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)]
pub struct Settings {
    pub device: Option<String>,
    pub buffer_frames: Option<u32>,
    pub sample_rate: Option<u32>,
    pub monitor: Monitor,
    pub master_mono: bool,
    pub monitor_mono: bool,
    pub eq_model: EqModel,
    pub headroom_db: f32,
    pub headroom_on_meters: bool,
    pub limiter_model: LimiterModel,
    pub tempo_range: f32,
    pub deck_tempo_ranges: [f32; DECKS],
    /// The decks' sizes. The two decks of a row share theirs (B takes A's,
    /// D takes C's when read: see `deck_view::by_row`).
    pub deck_sizes: [crate::deck_view::DeckSize; DECKS],
    /// The parts the decks show (big view, strip, loop controls, pads,
    /// header readouts), shared by the two decks of a row like the sizes.
    pub deck_parts: [crate::deck_view::DeckParts; DECKS],
    pub beat_jump_pages: [u8; DECKS],
    pub screen_layout: crate::screen::Layout,
    /// The layout of the 480 × 272 screens.
    pub screen_layout_wide: crate::screen::Layout,
    pub screen_idle_logo: bool,
    pub screen_quit_logo: bool,
    pub screen_logo: Option<PathBuf>,
    pub input_routing: InputRouting,
    pub external_mixer: ExternalMixer,
    pub microphone_gain: f32,
    pub status: crate::status::Status,
    pub bend_sensitivity: f64,
    pub bend_progressive: bool,
    pub keylock_scratch_range: bool,
    /// Keylock quality: the fine engine instead of the light one.
    pub keylock_fine: bool,
    #[serde(alias = "flux_pause")]
    pub slip_pause: bool,
    pub auto_master: bool,
    /// When Link starts: true keeps Fades' tempo and sets it on the
    /// session; false takes the session's tempo.
    pub link_lead: bool,
    pub clock_source_link: bool,
    pub on_air_master: bool,
    pub sample_decks_master: bool,
    /// With the auto master: a deck started while nothing plays runs at its
    /// track's own tempo, and the master tempo takes it.
    pub own_tempo_start: bool,
    pub auto_gain: bool,
    pub end_warning_s: f64,
    pub auto_fade_s: f64,
    pub jog_seconds_per_turn: f64,
    pub jog_sensitivity: f64,
    pub jog_nudge_sensitivity: f64,
    pub jog_tension: u8,
    pub mixer_fx_slots: [MixerFx; 4],
    /// The channel's FX button fades the mixer FX out instead of cutting it.
    pub mixer_fx_fade: bool,
    pub mixer_fx_fade_s: f32,
    pub jog_turntable: bool,
    pub tempo_fader_relative: bool,
    /// The S4 controllers' own options.
    pub s4: fades_control::s4_options::S4Options,
    pub platter_45: bool,
    pub played_state_delay: f64,
    pub deck_count: usize,
    /// The FX row (the FX units) shown. The master section stays in the
    /// app's bar (see `MASTER_IN_FX_ROW` in `app/layout.rs`).
    pub show_fx: bool,
    pub global_left_loop_recorder: bool,
    pub loop_recorder_decay: f32,
    pub loop_recorder_latency_ms: f32,
    pub xfader_curve: f32,
    pub show_crossfader: bool,
    pub filter_model: FilterModel,
    pub filter_resonance: f32,
    pub fx_units: usize,
    pub fx_routing: [FxRouting; FX_UNITS],
    pub fx_panel_mode: [FxMode; FX_UNITS],
    pub fx_pattern_kits: [String; FX_UNITS],
    pub recording_source: RecordingSource,
    pub recordings_dir: PathBuf,
    pub recording_prefix: String,
    pub recording_split_mb: u32,
    pub recording_gain: f32,
    pub recording_format: crate::recorder::Format,
    pub midi_clock_send: bool,
    /// The outputs the clock goes to. Earlier versions kept one, or none.
    #[serde(alias = "midi_clock_output", deserialize_with = "one_or_many")]
    pub midi_clock_outputs: Vec<String>,
    /// The clock goes to every MIDI output instead of the chosen ones.
    pub midi_clock_all_ports: bool,
    pub audio_switch: std::collections::BTreeMap<String, bool>,
    pub inactive_devices: std::collections::BTreeMap<String, DeviceAudio>,
    pub midi_clock_offset_ms: i32,
    pub stems_default_load: crate::stems::DefaultLoad,
    #[serde(alias = "remix_auto_play")]
    pub sample_auto_play: bool,
    #[serde(alias = "remix_one_shot_ignores_punch")]
    pub sample_one_shot_ignores_punch: bool,
    #[serde(alias = "remix_one_shot_ignores_quantize")]
    pub sample_one_shot_ignores_quantize: bool,
    #[serde(alias = "remix_auto_gain")]
    pub sample_auto_gain: bool,
    #[serde(alias = "remix_autosave_sets")]
    pub sample_autosave_sets: bool,
    pub samples_dir: PathBuf,
    pub sets_dir: PathBuf,
    pub stems_dir: PathBuf,
    pub stems_beside_track: bool,
    /// Separation starts when a track without stems is loaded, ahead of
    /// the playhead.
    pub realtime_stems: bool,
    /// Where realtime stems go once the whole track is separated.
    pub realtime_stems_keep: crate::realtime_stems::Keep,
    /// The stem cache's size limit.
    pub stem_cache_gb: u32,
    /// Features the user switched off.
    pub features: crate::features::Features,
    #[serde(alias = "reference_stems_dir")]
    pub foreign_stems_dir: Option<PathBuf>,
    pub fx_restore_params: bool,
    #[serde(default)]
    pub fx_snapshots: std::collections::HashMap<EffectKind, crate::fx_view::Snapshot>,
    pub fx_selection: Vec<EffectKind>,
    #[serde(default = "first_catalogue")]
    pub fx_catalogue: Vec<EffectKind>,
    pub layouts: Vec<crate::layouts::SavedLayout>,
    /// Switching layouts first saves the changes into the one left.
    pub auto_save_layouts: bool,
    pub browser_columns: ColumnLayout,
    /// The cards and rules of "Next".
    pub matching: crate::matching::MatchSettings,
    pub snap: bool,
    pub quantize: bool,
    pub load_only_stopped: bool,
    pub duplicate_same_track: bool,
    pub cue_to_marker: bool,
    pub auto_cue: [bool; DECKS],
    pub auto_cue_level_db: i32,
    pub music_folders: Vec<PathBuf>,
    /// When each music folder was last scanned, in seconds since 1970.
    pub folder_scans: std::collections::BTreeMap<PathBuf, u64>,
    pub tags_serialization: u8,
    /// How lookups fill the library (the keys are not here: `retag::secrets`).
    pub retag: crate::retag::RetagSettings,
    pub auto_analyze_import: bool,
    pub auto_analyze_on_load: bool,
    pub bpm_range_mode: u8,
    pub key_notation: u8,
    pub key_notation_exported: u8,
    pub key_highlight: crate::key_view::Highlight,
    pub key_reference_focus: bool,
    pub row_height: f32,
    pub list_inplace_edit: bool,
    pub library_xml: Option<PathBuf>,
    pub music_use_xml: bool,
    pub music_xml: Option<PathBuf>,
    pub import_folders_at_startup: bool,
    pub factory_kits_installed: bool,
    /// Latest factory kit generation installed, so kits added later reach
    /// existing users once.
    pub factory_kits: u8,
    #[serde(deserialize_with = "crate::browser::TreeNode::read_list")]
    pub hidden_tree_nodes: Vec<crate::browser::TreeNode>,
    /// Drives that never open as guests, by volume name.
    pub not_guest_drives: Vec<String>,
    pub favorites: Vec<String>,
    pub show_favorites: bool,
    /// The line under the track list (count, time, size).
    pub show_status_bar: bool,
    pub show_preview_player: bool,
    /// The maximized browser keeps the decks above it, as Micro decks.
    pub micro_decks_with_browser: bool,
    pub show_tooltips: bool,
    pub dismissed_version: Option<String>,
    pub wave_mode: WaveMode,
    /// The mode of the decks' track overviews, apart from the big view's.
    pub overview_wave_mode: WaveMode,
    pub wave_palette: WavePalette,
    pub wave_custom: [[u8; 3]; 3],
    /// The Track Editor's waveform mode and colours, its own: the decks'
    /// choices do not change it, nor it theirs.
    pub track_editor_wave: crate::waveform::WaveLook,
    /// Half the seconds the deck's close-up shows (zoomed waveform, stem
    /// lanes), the same on every deck.
    pub wave_zoom_s: f64,
    /// Half the seconds the waveform strips above the decks show, the same
    /// on every strip.
    pub strip_zoom_s: f64,
    /// The AUTO button's mode and the `AutoMix` transition length.
    pub automation: crate::automation::AutomationSettings,
    /// The date-list choices earlier versions saved, kept as they were so
    /// an add-on can take them over; the app itself no longer reads them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_lists: Option<serde_json::Value>,
    /// The analysis's automatic cues (drops, breaks) on the decks' waveforms.
    pub show_automatic_cues: bool,
    /// Empty hotcue slots 1–8 filled with the track's section cues on
    /// their own, after each analysis and on load.
    pub fill_hotcues: bool,
    /// Each live input deck's trim and what its view shows.
    pub live_input: crate::live_input::LiveInputSettings,
}

impl Default for Settings {
    #[allow(clippy::too_many_lines)]
    fn default() -> Self {
        Self {
            device: None,
            buffer_frames: None,
            sample_rate: None,
            monitor: Monitor::Auto,
            master_mono: false,
            monitor_mono: false,
            eq_model: EqModel::WideIsolator,
            headroom_db: fades_engine::DEFAULT_HEADROOM_DB,
            headroom_on_meters: false,
            limiter_model: LimiterModel::Transparent,
            tempo_range: 0.08,
            deck_tempo_ranges: [0.08; DECKS],
            deck_sizes: [crate::deck_view::DeckSize::Full; DECKS],
            deck_parts: [crate::deck_view::DeckParts::default(); DECKS],
            beat_jump_pages: [fades_control::pads::BEAT_JUMP_PAGE_START; DECKS],
            screen_layout: crate::screen::Layout::Standard,
            screen_layout_wide: crate::screen::Layout::WideDeck,
            screen_idle_logo: true,
            screen_quit_logo: true,
            screen_logo: None,
            input_routing: InputRouting::default(),
            external_mixer: ExternalMixer::default(),
            microphone_gain: 1.0,
            status: crate::status::Status::default(),
            bend_sensitivity: 100.0,
            bend_progressive: false,
            keylock_scratch_range: true,
            keylock_fine: false,
            slip_pause: false,
            auto_master: true,
            link_lead: false,
            clock_source_link: true,
            on_air_master: true,
            sample_decks_master: true,
            own_tempo_start: true,
            auto_gain: true,
            end_warning_s: crate::track_end::DEFAULT_WARNING_S,
            auto_fade_s: crate::auto_fade::DEFAULT_TIME_S,
            jog_seconds_per_turn: 1.8,
            jog_sensitivity: 0.5,
            jog_nudge_sensitivity: 0.5,
            jog_tension: 50,
            mixer_fx_slots: MIXER_FX_SLOTS,
            mixer_fx_fade: false,
            mixer_fx_fade_s: 1.0,
            jog_turntable: false,
            tempo_fader_relative: true,
            s4: fades_control::s4_options::S4Options::default(),
            platter_45: false,
            played_state_delay: 10.0,
            deck_count: 2,
            show_fx: true,
            global_left_loop_recorder: false,
            loop_recorder_decay: 0.0,
            loop_recorder_latency_ms: 0.0,
            xfader_curve: 0.0,
            show_crossfader: true,
            filter_model: FilterModel::Ladder,
            filter_resonance: 0.5,
            fx_units: 2,
            fx_routing: [FxRouting::Insert; FX_UNITS],
            fx_panel_mode: [FxMode::Group; FX_UNITS],
            fx_pattern_kits: std::array::from_fn(|_| String::new()),
            recordings_dir: default_recordings_dir(),
            recording_prefix: String::new(),
            recording_split_mb: 650,
            recording_gain: 0.5,
            recording_source: RecordingSource::default(),
            recording_format: crate::recorder::Format::default(),
            midi_clock_send: false,
            midi_clock_outputs: Vec::new(),
            midi_clock_all_ports: false,
            audio_switch: std::collections::BTreeMap::new(),
            inactive_devices: std::collections::BTreeMap::new(),
            midi_clock_offset_ms: 0,
            stems_default_load: crate::stems::DefaultLoad::default(),
            sample_auto_play: true,
            sample_one_shot_ignores_punch: true,
            sample_one_shot_ignores_quantize: true,
            sample_auto_gain: false,
            sample_autosave_sets: false,
            samples_dir: crate::dirs::music().join("Samples"),
            sets_dir: crate::dirs::music().join("Sample Sets"),
            stems_dir: crate::stems::default_dir(),
            stems_beside_track: false,
            realtime_stems: true,
            realtime_stems_keep: crate::realtime_stems::Keep::default(),
            stem_cache_gb: crate::realtime_stems::DEFAULT_CACHE_GB,
            features: crate::features::Features::default(),
            foreign_stems_dir: None,
            fx_restore_params: false,
            fx_snapshots: std::collections::HashMap::new(),
            fx_selection: default_fx_selection(),
            fx_catalogue: default_fx_selection(),
            layouts: Vec::new(),
            auto_save_layouts: false,
            browser_columns: ColumnLayout::default(),
            matching: crate::matching::MatchSettings::default(),
            snap: true,
            quantize: true,
            load_only_stopped: true,
            duplicate_same_track: true,
            cue_to_marker: true,
            auto_cue: [true; DECKS],
            auto_cue_level_db: crate::auto_cue::DEFAULT_LEVEL_DB,
            music_folders: Vec::new(),
            folder_scans: std::collections::BTreeMap::new(),
            tags_serialization: 2,
            retag: crate::retag::RetagSettings::default(),
            auto_analyze_import: true,
            auto_analyze_on_load: true,
            bpm_range_mode: 9,
            key_notation: 2,
            key_notation_exported: 2,
            key_highlight: crate::key_view::Highlight::default(),
            key_reference_focus: false,
            row_height: 24.0,
            list_inplace_edit: true,
            library_xml: None,
            music_use_xml: false,
            music_xml: None,
            import_folders_at_startup: true,
            factory_kits_installed: false,
            factory_kits: 0,
            hidden_tree_nodes: Vec::new(),
            not_guest_drives: Vec::new(),
            favorites: crate::favorites::defaults(),
            show_favorites: true,
            show_status_bar: true,
            show_preview_player: true,
            micro_decks_with_browser: true,
            show_tooltips: true,
            dismissed_version: None,
            wave_mode: WaveMode::default(),
            overview_wave_mode: WaveMode::default(),
            wave_palette: WavePalette::default(),
            wave_custom: [[0x2D, 0x6C, 0xFF], [0xFF, 0x9A, 0x2E], [0xF4, 0xF4, 0xF4]],
            track_editor_wave: crate::waveform::WaveLook::default(),
            wave_zoom_s: crate::deck_view::DEFAULT_ZOOM_S,
            strip_zoom_s: crate::deck_view::DEFAULT_ZOOM_S,
            automation: crate::automation::AutomationSettings::default(),
            date_lists: None,
            show_automatic_cues: true,
            fill_hotcues: true,
            live_input: crate::live_input::LiveInputSettings::default(),
        }
    }
}

fn first_catalogue() -> Vec<EffectKind> {
    use EffectKind::{BeatChopper, Delay, Filter, Flanger, Gater, LoFi, Phaser, Reverb, Ringmod};
    vec![
        Delay,
        Reverb,
        Filter,
        Flanger,
        Phaser,
        Gater,
        BeatChopper,
        LoFi,
        Ringmod,
    ]
}

fn add_new_effects(selection: &mut Vec<EffectKind>, known: &[EffectKind]) -> Vec<EffectKind> {
    let all = default_fx_selection();
    for &kind in &all {
        if !known.contains(&kind) && !selection.contains(&kind) {
            selection.push(kind);
        }
    }
    all
}

pub fn default_fx_selection() -> Vec<EffectKind> {
    EffectKind::ALL
        .into_iter()
        .filter(|&k| k != EffectKind::None)
        .collect()
}

impl Settings {
    pub fn analysis_options(&self) -> fades_analysis::Options {
        fades_analysis::Options {
            bpm_range: fades_analysis::BpmRange::from_mode(self.bpm_range_mode),
            ..fades_analysis::Options::default()
        }
    }

    pub fn load_analysis(&self) -> Option<fades_analysis::Options> {
        self.auto_analyze_on_load.then(|| self.analysis_options())
    }

    pub fn wave_style(&self, theme: &crate::theme::Theme) -> WaveStyle {
        let look = crate::waveform::WaveLook {
            mode: self.wave_mode,
            palette: self.wave_palette,
        };
        look.style(theme, self.wave_custom)
    }

    /// The Track Editor's own waveform style.
    pub fn track_editor_style(&self, theme: &crate::theme::Theme) -> WaveStyle {
        self.track_editor_wave.style(theme, self.wave_custom)
    }

    pub fn exists() -> bool {
        settings_path().exists()
    }

    /// Seconds the mixer FX take to fade out when switched off; 0 cuts them.
    pub fn mixer_fx_fade(&self) -> f32 {
        if self.mixer_fx_fade {
            self.mixer_fx_fade_s.clamp(0.0, MIXER_FX_MAX_FADE_S)
        } else {
            0.0
        }
    }

    pub fn load() -> Self {
        let Ok(text) = std::fs::read_to_string(settings_path()) else {
            return Self::default();
        };
        let (mut settings, rejected) = Self::from_json(&text);
        if !rejected.is_empty() {
            log::warn!("settings: ignoring unreadable values of {rejected:?}");
            keep_backup(&settings_path());
        }
        settings.fx_catalogue = add_new_effects(&mut settings.fx_selection, &settings.fx_catalogue);
        settings
    }

    pub fn from_json(text: &str) -> (Self, Vec<String>) {
        let (mut settings, rejected) = Self::read_fields(text);
        // Files from before the strips had a zoom of their own: the strips
        // keep the zoom they showed.
        if !text.contains("\"strip_zoom_s\"") {
            settings.strip_zoom_s = settings.wave_zoom_s;
        }
        // Files from before the overviews had a mode of their own: they
        // keep the one they showed.
        if !text.contains("\"overview_wave_mode\"") {
            settings.overview_wave_mode = settings.wave_mode.without_spectrogram();
        }
        // No longer settings: who can lead the tempo is fixed.
        settings.on_air_master = true;
        settings.sample_decks_master = true;
        settings.own_tempo_start = true;
        // Nor how a track loads.
        settings.load_only_stopped = true;
        settings.duplicate_same_track = true;
        settings.cue_to_marker = true;
        settings.auto_cue = [true; DECKS];
        settings.auto_cue_level_db = crate::auto_cue::DEFAULT_LEVEL_DB;
        // Nor importing and analysing, or where else stems and music come from.
        settings.import_folders_at_startup = true;
        settings.auto_analyze_import = true;
        settings.auto_analyze_on_load = true;
        settings.foreign_stems_dir = None;
        settings.music_use_xml = false;
        (settings, rejected)
    }

    fn read_fields(text: &str) -> (Self, Vec<String>) {
        if let Ok(settings) = serde_json::from_str(text) {
            return (settings, Vec::new());
        }
        let Ok(serde_json::Value::Object(fields)) = serde_json::from_str(text) else {
            return (Self::default(), vec!["(whole file)".to_owned()]);
        };
        let mut accepted = serde_json::Map::new();
        let mut rejected = Vec::new();
        for (key, value) in fields {
            let mut trial = accepted.clone();
            trial.insert(key.clone(), value);
            if serde_json::from_value::<Self>(serde_json::Value::Object(trial.clone())).is_ok() {
                accepted = trial;
            } else {
                rejected.push(key);
            }
        }
        let settings =
            serde_json::from_value(serde_json::Value::Object(accepted)).unwrap_or_default();
        (settings, rejected)
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = settings_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }

    pub fn headroom(&self) -> (f32, bool) {
        let x = &self.external_mixer;
        if x.on {
            (x.headroom_db, x.headroom_on_meters)
        } else {
            (self.headroom_db, self.headroom_on_meters)
        }
    }

    pub fn auto_gain_on(&self) -> bool {
        if self.external_mixer.on {
            self.external_mixer.auto_gain
        } else {
            self.auto_gain
        }
    }

    pub fn audio_config(&self) -> Config {
        Config {
            device: self.device.clone(),
            buffer_frames: self.buffer_frames,
            sample_rate: self.sample_rate,
            monitor: match self.monitor {
                Monitor::Auto => None,
                Monitor::None => Some((u16::MAX, u16::MAX)),
                Monitor::Channels(l, r) => Some((l, r)),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mixer_fx_cut_unless_the_fade_is_on() {
        let mut s = super::Settings {
            mixer_fx_fade_s: 2.5,
            ..Default::default()
        };
        assert!(s.mixer_fx_fade() == 0.0, "off: cut");
        s.mixer_fx_fade = true;
        assert!((s.mixer_fx_fade() - 2.5).abs() < 1e-6);
        s.mixer_fx_fade_s = 99.0;
        assert!(
            (s.mixer_fx_fade() - super::MIXER_FX_MAX_FADE_S).abs() < 1e-6,
            "kept in range"
        );
    }

    use super::*;

    #[test]
    fn who_can_lead_the_tempo_is_fixed_whatever_was_saved() {
        let (s, _) = Settings::from_json(
            r#"{"on_air_master": false, "sample_decks_master": false, "own_tempo_start": false}"#,
        );
        assert!(s.on_air_master && s.sample_decks_master && s.own_tempo_start);
        let d = Settings::default();
        assert!(d.on_air_master && d.sample_decks_master && d.own_tempo_start);
    }

    #[test]
    fn how_a_track_loads_is_fixed_whatever_was_saved() {
        let (s, _) = Settings::from_json(
            r#"{"load_only_stopped": false, "duplicate_same_track": false, "cue_to_marker": false,
                "auto_cue": [false, false, false, false], "auto_cue_level_db": -30}"#,
        );
        let d = Settings::default();
        for s in [&s, &d] {
            assert!(s.load_only_stopped && s.duplicate_same_track && s.cue_to_marker);
            assert_eq!(s.auto_cue, [true; DECKS]);
            assert_eq!(s.auto_cue_level_db, crate::auto_cue::DEFAULT_LEVEL_DB);
        }
    }

    #[test]
    fn importing_analysing_and_outside_sources_are_fixed_whatever_was_saved() {
        let (s, _) = Settings::from_json(
            r#"{"import_folders_at_startup": false, "auto_analyze_import": false,
                "auto_analyze_on_load": false, "foreign_stems_dir": "/x", "music_use_xml": true}"#,
        );
        assert!(s.import_folders_at_startup && s.auto_analyze_import && s.auto_analyze_on_load);
        assert_eq!(s.foreign_stems_dir, None);
        assert!(!s.music_use_xml);
    }

    #[test]
    fn each_mixing_mode_keeps_its_headroom_and_auto_gain() {
        let mut s = Settings::default();
        assert_eq!(s.headroom(), (fades_engine::DEFAULT_HEADROOM_DB, false));
        assert_eq!(s.external_mixer.outputs(), fades_engine::Outputs::Internal);
        s.external_mixer.on = true;
        s.auto_gain = false;
        assert_eq!(s.headroom(), (0.0, false));
        assert!(s.auto_gain_on());
        s.external_mixer.decks[1] = Some((2, 3));
        let fades_engine::Outputs::External(o) = s.external_mixer.outputs() else {
            panic!("external");
        };
        assert_eq!(o.decks[1], Some((2, 3)));
    }

    #[test]
    fn the_external_mixer_locks_what_its_switches_leave_off() {
        let mut x = ExternalMixer::default();
        assert_eq!(x.lock(), crate::mixer_view::MixerLock::default());
        x.on = true;
        x.eq_gain_control = true;
        let lock = x.lock();
        assert!(lock.channel && lock.master && lock.fx && !lock.eq_gain);
    }

    #[test]
    fn effects_new_to_the_catalogue_join_the_selection_once() {
        use EffectKind::{Delay, Echo, ModDecay, Reverb};
        let (mut s, _) = Settings::from_json(r#"{"fx_selection": ["Reverb", "Delay"]}"#);
        s.fx_catalogue = add_new_effects(&mut s.fx_selection, &s.fx_catalogue);
        let new: Vec<EffectKind> = default_fx_selection()
            .into_iter()
            .filter(|k| !first_catalogue().contains(k))
            .collect();
        assert_eq!(s.fx_selection[..2], [Reverb, Delay]);
        assert_eq!(s.fx_selection[2..], new[..]);
        assert_eq!(new.first(), Some(&Echo));
        assert_eq!(new.last(), Some(&ModDecay));
        s.fx_selection.truncate(2);
        let known = s.fx_catalogue.clone();
        add_new_effects(&mut s.fx_selection, &known);
        assert_eq!(s.fx_selection, [Reverb, Delay]);
    }

    #[test]
    fn clock_outputs_switch_on_and_off_one_by_one() {
        let on = switched(&[], "Jank", true);
        let both = switched(&on, "Jank #2", true);
        assert_eq!(both, ["Jank", "Jank #2"]);
        assert_eq!(switched(&both, "Jank #2", true), ["Jank", "Jank #2"]);
        assert_eq!(switched(&both, "Jank", false), ["Jank #2"]);
    }

    #[test]
    fn one_clock_output_saved_by_earlier_versions_loads_as_a_list() {
        let one: Settings = serde_json::from_str(r#"{"midi_clock_output": "Jank"}"#).unwrap();
        assert_eq!(one.midi_clock_outputs, ["Jank"]);
        let none: Settings = serde_json::from_str(r#"{"midi_clock_output": null}"#).unwrap();
        assert_eq!(none.midi_clock_outputs, Vec::<String>::new());
        let many: Settings =
            serde_json::from_str(r#"{"midi_clock_outputs": ["Jank", "Jank #2"]}"#).unwrap();
        assert_eq!(many.midi_clock_outputs, ["Jank", "Jank #2"]);
    }

    #[test]
    fn strips_keep_the_zoom_of_files_from_before_they_had_their_own() {
        let (old, _) = Settings::from_json(r#"{"wave_zoom_s": 12.0}"#);
        assert!((old.strip_zoom_s - 12.0).abs() < 1e-9);
        let (new, _) = Settings::from_json(r#"{"wave_zoom_s": 12.0, "strip_zoom_s": 3.0}"#);
        assert!((new.wave_zoom_s - 12.0).abs() < 1e-9);
        assert!((new.strip_zoom_s - 3.0).abs() < 1e-9);
    }

    #[test]
    fn settings_saved_with_the_old_field_names_load() {
        let s: Settings =
            serde_json::from_str(r#"{"flux_pause": true, "remix_auto_gain": true}"#).unwrap();
        assert!(s.slip_pause && s.sample_auto_gain);
    }

    #[test]
    fn earlier_date_list_choices_are_kept_as_saved() {
        let saved = r#"{"date_lists": {"imported_months": 6, "imported_prefix": "in-"}}"#;
        let (s, rejected) = Settings::from_json(saved);
        assert_eq!(rejected, Vec::<String>::new());
        let text = serde_json::to_string(&s).unwrap();
        let again: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(again["date_lists"]["imported_months"], 6);
        assert_eq!(again["date_lists"]["imported_prefix"], "in-");
        let fresh = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!fresh.contains("date_lists"), "nothing new is written");
    }

    #[test]
    fn settings_round_trip_and_old_files_load() {
        let s = Settings {
            device: Some("Kontrol S4 MK3".into()),
            monitor: Monitor::Channels(2, 3),
            ..Settings::default()
        };
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        let old: Settings = serde_json::from_str(r#"{"deck_count": 4}"#).unwrap();
        assert_eq!(old.deck_count, 4);
        assert_eq!(old.tempo_range, Settings::default().tempo_range);
        assert!(old.load_only_stopped, "protection is on unless turned off");
    }

    #[test]
    fn hidden_tree_nodes_round_trip_and_default_to_none() {
        use crate::browser::TreeNode;
        let old: Settings = serde_json::from_str(r#"{"deck_count": 2}"#).unwrap();
        assert!(old.hidden_tree_nodes.is_empty(), "everything shows");
        let s = Settings {
            hidden_tree_nodes: vec![TreeNode::Music, TreeNode::DjSoftware],
            ..Settings::default()
        };
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        let (later, rejected) =
            Settings::from_json(r#"{"hidden_tree_nodes": ["Tagging", "Unknown", "Loops"]}"#);
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(
            later.hidden_tree_nodes,
            [TreeNode::Tagging, TreeNode::Loops],
            "a node of a later version is skipped, the others kept"
        );
    }

    #[test]
    fn one_unreadable_value_keeps_the_rest() {
        let (s, rejected) =
            Settings::from_json(r#"{"deck_count": 4, "tempo_range": "wide", "snap": false}"#);
        assert_eq!(rejected, ["tempo_range"]);
        assert_eq!(s.deck_count, 4);
        assert!(!s.snap);
        assert_eq!(s.tempo_range, Settings::default().tempo_range);
        let (s, rejected) = Settings::from_json("not json");
        assert_eq!(s, Settings::default());
        assert_eq!(rejected.len(), 1);
        let (_, rejected) = Settings::from_json(r#"{"deck_count": 2}"#);
        assert_eq!(rejected, Vec::<String>::new());
    }

    #[test]
    fn automatic_cues_show_unless_switched_off() {
        let (old, _) = Settings::from_json(r#"{"deck_count": 2}"#);
        assert!(old.show_automatic_cues, "files from before show them");
        let (off, _) = Settings::from_json(r#"{"show_automatic_cues": false}"#);
        assert!(!off.show_automatic_cues);
        let (bad, rejected) = Settings::from_json(r#"{"show_automatic_cues": "yes"}"#);
        assert_eq!(rejected, ["show_automatic_cues"]);
        assert!(bad.show_automatic_cues);
    }

    #[test]
    fn empty_hotcues_fill_unless_switched_off() {
        let (old, _) = Settings::from_json(r#"{"deck_count": 2}"#);
        assert!(old.fill_hotcues, "files from before fill them");
        let (off, _) = Settings::from_json(r#"{"fill_hotcues": false}"#);
        assert!(!off.fill_hotcues);
        let (bad, rejected) = Settings::from_json(r#"{"fill_hotcues": 1}"#);
        assert_eq!(rejected, ["fill_hotcues"]);
        assert!(bad.fill_hotcues);
    }

    #[test]
    fn folder_scan_times_round_trip_and_old_files_have_none() {
        let (old, rejected) = Settings::from_json(r#"{"music_folders": ["/Volumes/USB/Music"]}"#);
        assert_eq!(rejected, Vec::<String>::new());
        assert_eq!(old.music_folders, [PathBuf::from("/Volumes/USB/Music")]);
        assert!(old.folder_scans.is_empty(), "never scanned");
        let s = Settings {
            folder_scans: [(PathBuf::from("/Volumes/USB/Music"), 1_790_000_000)].into(),
            ..old
        };
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(Settings::from_json(&text).0, s);
        let (bad, rejected) = Settings::from_json(r#"{"folder_scans": {"/m": "today"}}"#);
        assert_eq!(rejected, ["folder_scans"]);
        assert!(bad.folder_scans.is_empty());
    }

    #[test]
    fn the_overviews_keep_the_mode_they_showed_before_they_had_their_own() {
        use crate::waveform::WaveMode;
        let mode = |json: &str| Settings::from_json(json).0.overview_wave_mode;
        assert_eq!(mode(r#"{"wave_mode": "Mono"}"#), WaveMode::Mono);
        assert_eq!(
            mode(r#"{"wave_mode": "FullSpectrogram"}"#),
            WaveMode::Spectrum,
            "the whole track showed no spectrogram"
        );
        assert_eq!(mode("{}"), WaveMode::default());
        assert_eq!(
            mode(r#"{"wave_mode": "Mono", "overview_wave_mode": "Spectrogram"}"#),
            WaveMode::Spectrogram
        );
        let s = Settings {
            wave_mode: WaveMode::Stems,
            overview_wave_mode: WaveMode::FullSpectrogram,
            ..Settings::default()
        };
        let (round, rejected) = Settings::from_json(&serde_json::to_string(&s).unwrap());
        assert_eq!(rejected, Vec::<String>::new());
        assert_eq!(
            (round.wave_mode, round.overview_wave_mode),
            (WaveMode::Stems, WaveMode::FullSpectrogram)
        );
    }

    #[test]
    fn the_track_editor_keeps_a_waveform_look_of_its_own() {
        use crate::waveform::{WaveLook, WaveMode, WavePalette};
        let (old, rejected) = Settings::from_json(r#"{"wave_mode": "Mono"}"#);
        assert_eq!(rejected, Vec::<String>::new());
        assert_eq!(
            old.track_editor_wave,
            WaveLook::default(),
            "files from before"
        );
        let (s, _) = Settings::from_json(
            r#"{"wave_mode": "Mono", "track_editor_wave": {"mode": "Spectrum", "palette": "Fire"}}"#,
        );
        assert_eq!(s.wave_mode, WaveMode::Mono);
        assert_eq!(
            s.track_editor_wave,
            WaveLook {
                mode: WaveMode::Spectrum,
                palette: WavePalette::Fire,
            }
        );
        let (part, _) = Settings::from_json(r#"{"track_editor_wave": {"palette": "Ice"}}"#);
        assert_eq!(part.track_editor_wave.palette, WavePalette::Ice);
        assert_eq!(part.track_editor_wave.mode, WaveMode::default());
        let (bad, rejected) =
            Settings::from_json(r#"{"deck_count": 2, "track_editor_wave": {"mode": "Hologram"}}"#);
        assert_eq!(rejected, ["track_editor_wave"]);
        assert_eq!(bad.deck_count, 2, "the rest is kept");
        assert_eq!(bad.track_editor_wave, WaveLook::default());
    }

    #[test]
    fn monitor_maps_to_engine_config() {
        let mut s = Settings::default();
        assert_eq!(s.audio_config().monitor, None);
        s.monitor = Monitor::None;
        assert_eq!(s.audio_config().monitor, Some((u16::MAX, u16::MAX)));
        s.monitor = Monitor::Channels(4, 5);
        assert_eq!(s.audio_config().monitor, Some((4, 5)));
    }
}
