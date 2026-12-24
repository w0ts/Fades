use std::path::PathBuf;

use fades_engine::{
    Config, DECKS, EffectKind, EqModel, FX_UNITS, FilterModel, FxMode, FxRouting, LimiterModel,
    MIXER_FX_SLOTS, MixerFx,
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
        .join(fades_separate::model_file())
}

pub fn ui_state_path() -> PathBuf {
    settings_path().with_file_name("ui-state.ron")
}

/// The master headroom with the internal mixer, fixed (once the Headroom
/// preference's default).
pub const HEADROOM_DB: f32 = fades_engine::DEFAULT_HEADROOM_DB;
/// The master headroom with an external mixer, fixed (once that mode's
/// default): the decks go out at full level.
pub const EXTERNAL_HEADROOM_DB: f32 = 0.0;

fn default_recordings_dir() -> PathBuf {
    crate::dirs::recordings()
}

/// The `music_folders` of a settings file (every file before collections,
/// and the active collections' folders since); none when unreadable.
/// The stem quality an earlier version saved under `stems_quality` (Auto when
/// it is missing or unreadable).
fn saved_stems_quality(text: &str) -> fades_separate::Preference {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("stems_quality").cloned())
        .and_then(|q| serde_json::from_value(q).ok())
        .unwrap_or_default()
}

/// Whether an earlier file had the fine keylock on (`keylock_fine`, a
/// boolean that is now the Performance page's keylock choice).
fn saved_keylock_fine(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("keylock_fine").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

/// The limits with an earlier file's own keylock engine folded in. The old
/// boolean defaulted to Light and was written always, so `true` was the
/// person's own choice (Fine, kept as theirs) and `false` could be the
/// default: it becomes Auto, which stays Light until a test says Fine fits.
/// What the person set on the page wins.
fn migrated_keylock(
    limits: fades_capability::LimitChoices,
    saved_fine: bool,
) -> fades_capability::LimitChoices {
    use fades_capability::{Choice, KeylockQuality};
    let keylock = match (limits.keylock, saved_fine) {
        (Choice::Auto, true) => Choice::Manual(KeylockQuality::Fine),
        (kept, _) => kept,
    };
    fades_capability::LimitChoices { keylock, ..limits }
}

/// The limits with an earlier file's own stem quality folded in: Fast or Best
/// becomes the Performance page's Fast or Best while that is still
/// Automatic; what the person set there wins, and Auto stays Auto.
fn migrated_limits(
    limits: fades_capability::LimitChoices,
    saved: fades_separate::Preference,
) -> fades_capability::LimitChoices {
    use fades_capability::{Choice, StemModel};
    use fades_separate::Preference;
    let stem_model = match (limits.stem_model, saved) {
        (Choice::Auto, Preference::Fast) => Choice::Manual(StemModel::Short),
        (Choice::Auto, Preference::Best) => Choice::Manual(StemModel::Long),
        (kept, _) => kept,
    };
    fades_capability::LimitChoices {
        stem_model,
        ..limits
    }
}

fn saved_music_folders(text: &str) -> Vec<PathBuf> {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("music_folders").cloned())
        .and_then(|folders| serde_json::from_value(folders).ok())
        .unwrap_or_default()
}

/// Where the settings as they last loaded whole are kept, beside them.
pub(crate) fn last_whole(path: &std::path::Path) -> PathBuf {
    let mut copy = path.as_os_str().to_owned();
    copy.push(".whole.bak");
    PathBuf::from(copy)
}

/// The text of the settings file at `path`: as it is when it is a JSON object
/// (and then a copy is kept), else the copy of the last time it was. `None`
/// without either.
fn readable_text(path: &std::path::Path) -> Option<String> {
    use fades_formats::files;

    let whole = |text: &String| {
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(text).is_ok()
    };
    let copy = last_whole(path);
    match std::fs::read_to_string(path) {
        Ok(text) if whole(&text) => {
            if std::fs::read_to_string(&copy).ok().as_ref() != Some(&text)
                && let Err(e) = files::replace_on_disk(&copy, text.as_bytes())
            {
                log::warn!("settings: cannot keep a copy: {e}");
            }
            return Some(text);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Ok(_) => log::warn!("settings: the file is damaged"),
        Err(e) => log::warn!("settings: the file cannot be read: {e}"),
    }
    keep_backup(path);
    let text = std::fs::read_to_string(&copy).ok().filter(whole)?;
    log::warn!("settings: taken from the copy of the last start");
    Some(text)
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
    /// The effects' send, left and right; twice the same input is mono.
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
    pub main: MainOutput,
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
pub enum Monitor {
    #[default]
    Auto,
    None,
    Channels(u16, u16),
}

/// Where the main mix leaves the device: `Auto` is the first pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MainOutput {
    #[default]
    Auto,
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
    /// The main output (an earlier file has none: Auto).
    pub main_output: MainOutput,
    pub master_mono: bool,
    pub monitor_mono: bool,
    pub eq_model: EqModel,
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
    /// Each deck's pad mode, for the next launch (kept apart from the
    /// layouts).
    pub pad_modes: [fades_control::pad_modes::PadMode; DECKS],
    pub screen_layout: crate::screen::Layout,
    /// The layout of the 480 × 272 screens.
    pub screen_layout_wide: crate::screen::Layout,
    pub screen_idle_logo: bool,
    pub screen_quit_logo: bool,
    pub screen_logo: Option<PathBuf>,
    pub input_routing: InputRouting,
    pub external_mixer: ExternalMixer,
    pub status: crate::status::Status,
    pub bend_sensitivity: f64,
    pub bend_progressive: bool,
    pub keylock_scratch_range: bool,
    /// No longer used (slip on pause is gone): read from earlier files,
    /// never written.
    #[serde(alias = "flux_pause", skip_serializing)]
    pub slip_pause: bool,
    pub auto_master: bool,
    /// When Link starts: true keeps Fades' tempo and sets it on the
    /// session; false takes the session's tempo.
    pub link_lead: bool,
    /// Wi-Fi sync with another Fades on the network: the switch (off until
    /// turned on) and this device's name. Keys and pairings are kept apart,
    /// in `wifi-sync.json`.
    pub wifi_sync: crate::wifi_sync::WifiSyncSettings,
    /// Fades Sync: this person's own devices, what travels, the network
    /// switches. The identity is kept apart, in the `fades-sync` folder.
    pub fades_sync: crate::sync_host::SyncSettings,
    pub clock_source_link: bool,
    pub on_air_master: bool,
    pub sample_decks_master: bool,
    /// With the auto master: a deck started while nothing plays runs at its
    /// track's own tempo, and the master tempo takes it.
    pub own_tempo_start: bool,
    pub end_warning_s: f64,
    /// The bars to the next cue (or the track's end) from which the deck's
    /// readout of them shows red; 0 is off.
    pub section_warning_bars: u32,
    pub jog_seconds_per_turn: f64,
    pub jog_sensitivity: f64,
    pub jog_nudge_sensitivity: f64,
    pub jog_tension: u8,
    pub mixer_fx_slots: [MixerFx; 4],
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
    /// The compact hub for small and touch screens: the mixer in the middle,
    /// the decks and the library in panels beside it (`crate::hub`).
    pub compact_hub: bool,
    /// The hub's performance screen (stacked decks and waves) is the one
    /// shown, not the mixer: the screen last used.
    pub hub_main: bool,
    /// The performance screen shows four decks, not two.
    pub main_four: bool,
    /// Whether the library's Next area shows its matching cards and the
    /// buttons above the list: not chosen yet (`None`) they are shown,
    /// except on a phone, where they are hidden. (Called `track_cards` in
    /// files of the first phone builds, which read the same.)
    #[serde(alias = "track_cards")]
    pub match_cards: Option<bool>,
    /// A phone's main screen shows decks C and D, not A and B.
    pub main_cd: bool,
    pub filter_model: FilterModel,
    pub filter_resonance: f32,
    pub fx_units: usize,
    pub fx_routing: [FxRouting; FX_UNITS],
    /// Each FX unit's mode as the User last set it (the unit's right-click
    /// panel, a mapped control): kept across restarts, untouched by
    /// layouts and controller profiles.
    pub fx_panel_mode: [FxMode; FX_UNITS],
    pub fx_pattern_kits: [String; FX_UNITS],
    /// The one folder Fades keeps its files in (`storage::layout`); `None`:
    /// not chosen, every folder below stays where it is.
    pub storage_root: Option<PathBuf>,
    pub storage_root_kind: crate::storage::root::RootKind,
    /// The music folders chosen before, whose files may still be there.
    pub storage_before: Vec<(PathBuf, crate::storage::root::RootKind)>,
    pub storage_move: crate::storage::root::MoveState,
    /// What of the setup was gone through (`setup`).
    pub setup: crate::setup::SetupState,
    pub recordings_dir: PathBuf,
    pub recording_prefix: String,
    pub recording_split_mb: u32,
    /// REC asks before it starts and before it stops a recording (the
    /// button and the keyboard; controllers act at once).
    pub confirm_recording: bool,
    pub recording_gain: f32,
    pub recording_format: crate::recorder::Format,
    pub midi_clock_send: bool,
    /// The outputs the clock goes to. Earlier versions kept one, or none.
    #[serde(alias = "midi_clock_output", deserialize_with = "one_or_many")]
    pub midi_clock_outputs: Vec<String>,
    /// The clock goes to every MIDI output instead of the chosen ones.
    pub midi_clock_all_ports: bool,
    /// Seconds the clock keeps going after the last deck stopped.
    pub midi_clock_stop_after_s: u32,
    /// A phone or tablet reaches controllers through the bridge box only,
    /// never by a controller's own link to it.
    pub bridge_box_only: bool,
    pub audio_switch: std::collections::BTreeMap<String, bool>,
    pub inactive_devices: std::collections::BTreeMap<String, DeviceAudio>,
    /// The MIDI clock offset (positive sends earlier) of the outputs
    /// without one of their own; the one offset earlier versions kept for
    /// every output.
    pub midi_clock_offset_ms: i32,
    /// Each MIDI clock output's own offset, by the output's name: kept
    /// while the output is unplugged, used again when it comes back.
    pub midi_clock_offsets: std::collections::BTreeMap<String, i32>,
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
    /// What the device test limits: the decks shown, the decks with live
    /// stems and the stem model, each Automatic (follows the test) or set by
    /// hand (`device_test`). The stem model is the one place that decides
    /// which separation model runs (computers always use the long one).
    pub limits: fades_capability::LimitChoices,
    /// The decks the person chose while the device's limit shows fewer: the
    /// count comes back to it when the limit allows (`deck_count` then is
    /// the count shown).
    pub deck_count_wanted: Option<usize>,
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
    /// The saved layout loaded last, as the screen showed it then; none
    /// before any is loaded.
    pub loaded_layout: Option<crate::layouts::Loaded>,
    pub browser_columns: ColumnLayout,
    /// The browser's left pane width, dragged on its edge.
    pub browser_left_width: f32,
    /// How tall each row's waveforms above the decks are (A/B, C/D), to
    /// their usual height: dragged on their bottom edge.
    pub strip_scales: [f32; crate::app::STRIP_ROWS],
    /// The left pane is folded away (a touch device's library).
    pub browser_sources_hidden: bool,
    /// The cards and rules of "Next".
    pub matching: crate::matching::MatchSettings,
    pub snap: bool,
    pub quantize: bool,
    pub load_only_stopped: bool,
    pub duplicate_same_track: bool,
    pub cue_to_marker: bool,
    pub auto_cue: [bool; DECKS],
    pub auto_cue_level_db: i32,
    /// The collections (named sets of music folders) and those in use.
    /// Saved with `music_folders` beside it, the active ones' folders, for
    /// earlier versions (`Settings::to_json`).
    pub collections: crate::collections::Collections,
    /// When each music folder (of every collection) was last scanned, in
    /// seconds since 1970.
    pub folder_scans: std::collections::BTreeMap<PathBuf, u64>,
    pub tags_serialization: u8,
    /// How lookups fill the library (the keys are not here: `retag::secrets`).
    pub retag: crate::retag::RetagSettings,
    pub auto_analyze_import: bool,
    pub auto_analyze_on_load: bool,
    /// The Diagnose recorder (`spikes`) writes a file around each audio
    /// spike. Off until turned on (earlier files have none: off).
    pub diagnose: bool,
    pub bpm_range_mode: u8,
    pub key_notation: u8,
    pub key_notation_exported: u8,
    pub key_highlight: crate::key_view::Highlight,
    pub key_reference_focus: bool,
    pub row_height: f32,
    pub list_inplace_edit: bool,
    /// How far back a play dims a track in the list (earlier files have
    /// none: this session).
    pub played_window: crate::played_lately::PlayedWindow,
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
    /// The Track Editor is offered: its entry in the left pane and in the
    /// tracks' menu. Off unless ticked, while it is not finished.
    pub show_track_editor: bool,
    /// The order of the left pane's top-level items, as moved by the
    /// person (empty: the default order; an item missing from it takes its
    /// default place).
    #[serde(deserialize_with = "crate::browser::TreeNode::read_list")]
    pub tree_order: Vec<crate::browser::TreeNode>,
    /// Drives that never open as guests, by volume name.
    pub not_guest_drives: Vec<String>,
    /// The guest drives whose tracks join the Collection list, by volume
    /// name (kept while the drive is away).
    pub guest_collections: Vec<String>,
    pub favorites: Vec<String>,
    pub show_favorites: bool,
    pub show_preview_player: bool,
    /// The maximized browser keeps the decks above it, as Micro decks.
    pub micro_decks_with_browser: bool,
    pub show_tooltips: bool,
    pub dismissed_version: Option<String>,
    /// What the person said about the add-ons' files.
    pub addon_answers: Vec<crate::addon::files::Answer>,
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
    /// Empty hotcue slots 1–8 filled with the starts of the track's
    /// sections on their own, after each analysis, on load and when its
    /// section map is found again (`crate::section_cues`).
    pub fill_hotcues: bool,
    /// Each deck card takes a wash of its deck colour.
    pub deck_tint: bool,
    /// The wash takes the colour of the loaded track's cover instead.
    pub deck_tint_cover: bool,
    /// The DVS log: what the timecode decks go through, written to a file
    /// of its own (`timecode::dvs_log`).
    pub dvs_log: bool,
    /// With the DVS log on, the decks' raw input around each problem is
    /// saved beside it.
    pub dvs_clips: bool,
    /// Each live input deck's trim and what its view shows.
    pub live_input: crate::live_input::LiveInputSettings,
    /// The Launchpad pages' settings (layout, octave, track pads…), as
    /// `launchpad::prefs::Prefs` stores them; empty: the defaults.
    pub launchpad: Vec<u8>,
    /// Each deck's timecode control (records on turntables).
    pub timecode: crate::timecode::TimecodeSettings,
    /// Each Overbridge box's settings (latency, starts, shift, routes), by
    /// `dn2::box_settings::key`.
    pub overbridge: std::collections::BTreeMap<String, crate::dn2::box_settings::BoxSettings>,
}

impl Default for Settings {
    #[allow(clippy::too_many_lines)]
    fn default() -> Self {
        Self {
            device: None,
            buffer_frames: None,
            sample_rate: None,
            monitor: Monitor::Auto,
            main_output: MainOutput::Auto,
            master_mono: false,
            monitor_mono: false,
            eq_model: EqModel::WideIsolator,
            limiter_model: LimiterModel::Transparent,
            tempo_range: 0.08,
            deck_tempo_ranges: [0.08; DECKS],
            deck_sizes: [crate::deck_view::DeckSize::Full; DECKS],
            deck_parts: [crate::deck_view::DeckParts::default(); DECKS],
            beat_jump_pages: [fades_control::pads::BEAT_JUMP_PAGE_START; DECKS],
            pad_modes: [crate::deck_pad_mode::DeckPadMode::default().mode(); DECKS],
            screen_layout: crate::screen::Layout::Standard,
            screen_layout_wide: crate::screen::Layout::WideDeck,
            screen_idle_logo: true,
            screen_quit_logo: true,
            screen_logo: None,
            input_routing: InputRouting::default(),
            external_mixer: ExternalMixer::default(),
            status: crate::status::Status::default(),
            bend_sensitivity: 100.0,
            bend_progressive: false,
            keylock_scratch_range: true,
            slip_pause: false,
            auto_master: true,
            link_lead: false,
            wifi_sync: crate::wifi_sync::WifiSyncSettings::default(),
            fades_sync: crate::sync_host::SyncSettings::default(),
            clock_source_link: true,
            on_air_master: true,
            sample_decks_master: true,
            own_tempo_start: true,
            end_warning_s: crate::track_end::DEFAULT_WARNING_S,
            section_warning_bars: crate::next_cue::DEFAULT_WARNING_BARS,
            jog_seconds_per_turn: 1.8,
            jog_sensitivity: 0.5,
            jog_nudge_sensitivity: 0.5,
            jog_tension: 50,
            mixer_fx_slots: MIXER_FX_SLOTS,
            jog_turntable: false,
            tempo_fader_relative: true,
            s4: fades_control::s4_options::S4Options::default(),
            platter_45: false,
            played_state_delay: 10.0,
            // Four on a touch device: the hub keeps them behind buttons.
            deck_count: if cfg!(target_os = "ios") { 4 } else { 2 },
            show_fx: true,
            global_left_loop_recorder: false,
            loop_recorder_decay: 0.0,
            loop_recorder_latency_ms: 0.0,
            xfader_curve: 0.0,
            show_crossfader: true,
            // Touch devices start in it; elsewhere it is a choice.
            compact_hub: cfg!(target_os = "ios"),
            hub_main: false,
            main_four: true,
            match_cards: None,
            main_cd: false,
            filter_model: FilterModel::Ladder,
            filter_resonance: 0.5,
            fx_units: 2,
            fx_routing: [FxRouting::Insert; FX_UNITS],
            fx_panel_mode: [FxMode::Group; FX_UNITS],
            fx_pattern_kits: std::array::from_fn(|_| String::new()),
            storage_root: None,
            storage_root_kind: crate::storage::root::RootKind::default(),
            storage_before: Vec::new(),
            storage_move: crate::storage::root::MoveState::default(),
            setup: crate::setup::SetupState::default(),
            recordings_dir: default_recordings_dir(),
            recording_prefix: String::new(),
            recording_split_mb: 650,
            confirm_recording: true,
            recording_gain: 0.5,
            recording_format: crate::recorder::Format::default(),
            midi_clock_send: false,
            midi_clock_outputs: Vec::new(),
            midi_clock_all_ports: false,
            midi_clock_stop_after_s: 10,
            bridge_box_only: false,
            audio_switch: std::collections::BTreeMap::new(),
            inactive_devices: std::collections::BTreeMap::new(),
            midi_clock_offset_ms: 0,
            midi_clock_offsets: std::collections::BTreeMap::new(),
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
            limits: fades_capability::LimitChoices::default(),
            deck_count_wanted: None,
            features: crate::features::Features::default(),
            foreign_stems_dir: None,
            fx_restore_params: false,
            fx_snapshots: std::collections::HashMap::new(),
            fx_selection: default_fx_selection(),
            fx_catalogue: default_fx_selection(),
            layouts: Vec::new(),
            auto_save_layouts: false,
            loaded_layout: None,
            browser_columns: ColumnLayout::default(),
            browser_left_width: crate::browser::LEFT_PANE_WIDTH,
            strip_scales: [1.0; crate::app::STRIP_ROWS],
            browser_sources_hidden: false,
            matching: crate::matching::MatchSettings::default(),
            snap: true,
            quantize: true,
            load_only_stopped: true,
            duplicate_same_track: true,
            cue_to_marker: true,
            auto_cue: [true; DECKS],
            auto_cue_level_db: crate::auto_cue::DEFAULT_LEVEL_DB,
            collections: crate::collections::Collections::default(),
            folder_scans: std::collections::BTreeMap::new(),
            tags_serialization: 0,
            retag: crate::retag::RetagSettings::default(),
            auto_analyze_import: true,
            auto_analyze_on_load: true,
            diagnose: false,
            bpm_range_mode: 9,
            key_notation: 2,
            key_notation_exported: 2,
            key_highlight: crate::key_view::Highlight::default(),
            key_reference_focus: false,
            row_height: 24.0,
            list_inplace_edit: true,
            played_window: crate::played_lately::PlayedWindow::Session,
            library_xml: None,
            music_use_xml: false,
            music_xml: None,
            import_folders_at_startup: true,
            factory_kits_installed: false,
            factory_kits: 0,
            hidden_tree_nodes: Vec::new(),
            show_track_editor: false,
            tree_order: Vec::new(),
            not_guest_drives: Vec::new(),
            guest_collections: Vec::new(),
            favorites: crate::favorites::defaults(),
            show_favorites: true,
            show_preview_player: true,
            micro_decks_with_browser: true,
            show_tooltips: true,
            dismissed_version: None,
            addon_answers: Vec::new(),
            wave_mode: WaveMode::default(),
            overview_wave_mode: WaveMode::default(),
            wave_palette: WavePalette::default(),
            wave_custom: [[0x2D, 0x6C, 0xFF], [0xFF, 0x9A, 0x2E], [0xF4, 0xF4, 0xF4]],
            track_editor_wave: crate::waveform::WaveLook::default(),
            wave_zoom_s: crate::deck_view::DEFAULT_ZOOM_S,
            strip_zoom_s: crate::deck_view::DEFAULT_ZOOM_S,
            automation: crate::automation::AutomationSettings::default(),
            date_lists: None,
            fill_hotcues: true,
            deck_tint: true,
            deck_tint_cover: true,
            dvs_log: false,
            dvs_clips: false,
            live_input: crate::live_input::LiveInputSettings::default(),
            launchpad: Vec::new(),
            timecode: crate::timecode::TimecodeSettings::default(),
            overbridge: std::collections::BTreeMap::new(),
        }
    }
}

/// The effects the first versions offered that are still kept.
fn first_catalogue() -> Vec<EffectKind> {
    use EffectKind::{Delay, Flanger, Gater, LoFi, Phaser, Reverb};
    vec![Delay, Reverb, Flanger, Phaser, Gater, LoFi]
}

/// `list` with each offered effect once, in its order, without empty slots
/// (what removed effects load as) or anything an FX unit does not offer.
fn kept_effects(list: &[EffectKind]) -> Vec<EffectKind> {
    let mut kept = Vec::with_capacity(list.len());
    for &kind in list {
        if kind != EffectKind::None && EffectKind::ALL.contains(&kind) && !kept.contains(&kind) {
            kept.push(kind);
        }
    }
    kept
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

    /// The left pane's items that do not show: the person's, those of
    /// switched-off features, and the Track Editor unless it is ticked.
    pub fn hidden_nodes(&self) -> Vec<crate::browser::TreeNode> {
        let editor = crate::browser::TreeNode::TrackEditor;
        let mut hidden = self.hidden_tree_nodes.clone();
        hidden.retain(|n| *n != editor);
        if !self.show_track_editor {
            hidden.push(editor);
        }
        self.features.tree_nodes(&hidden)
    }

    /// The Track Editor's own waveform style.
    pub fn track_editor_style(&self, theme: &crate::theme::Theme) -> WaveStyle {
        self.track_editor_wave.style(theme, self.wave_custom)
    }

    /// Whether the Next area's cards and buttons show: the choice, else
    /// everywhere but a phone.
    pub fn cards_shown(&self, phone: bool) -> bool {
        self.match_cards.unwrap_or(!phone)
    }

    /// The library's border tab for the Next area's cards (a desktop's:
    /// shown unless chosen otherwise).
    pub(crate) fn toggle_cards(&mut self) {
        self.match_cards = Some(!self.cards_shown(false));
    }

    pub fn exists() -> bool {
        settings_path().exists()
    }

    pub fn load() -> Self {
        Self::load_from(&settings_path())
    }

    fn load_from(path: &std::path::Path) -> Self {
        let Some(text) = readable_text(path) else {
            return Self::default();
        };
        let text = if cfg!(target_os = "ios") {
            let home = crate::dirs::home().to_string_lossy().into_owned();
            let text = crate::dirs::rebase_container(&text, &home);
            crate::dirs::move_music_folders(&text, &home, &crate::dirs::music().to_string_lossy())
        } else {
            text
        };
        let (mut settings, rejected) = Self::from_json(&text);
        if !rejected.is_empty() {
            log::warn!("settings: ignoring unreadable values of {rejected:?}");
            keep_backup(path);
        }
        settings.fx_catalogue = add_new_effects(&mut settings.fx_selection, &settings.fx_catalogue);
        settings
    }

    /// The values every load gives, whatever was saved: what is no longer a
    /// setting, and choices brought to the ones offered now.
    fn settle(&mut self) {
        // No longer settings: who can lead the tempo is fixed.
        self.on_air_master = true;
        self.sample_decks_master = true;
        self.own_tempo_start = true;
        // Nor how a track loads.
        self.load_only_stopped = true;
        self.duplicate_same_track = true;
        self.cue_to_marker = true;
        self.auto_cue = [true; DECKS];
        self.auto_cue_level_db = crate::auto_cue::DEFAULT_LEVEL_DB;
        // Nor importing and analysing, or where else stems and music come from.
        self.import_folders_at_startup = true;
        self.auto_analyze_import = true;
        self.auto_analyze_on_load = true;
        self.foreign_stems_dir = None;
        self.music_use_xml = false;
        // The track end warning is one of a few choices now.
        self.end_warning_s = crate::track_end::snap_warning_s(self.end_warning_s);
        self.section_warning_bars = crate::next_cue::snap_warning_bars(self.section_warning_bars);
        // Removed effects load as an empty slot or as the kept effect that
        // took their place: lists keep each effect once, and no empty one.
        self.fx_selection = kept_effects(&self.fx_selection);
        self.fx_catalogue = kept_effects(&self.fx_catalogue);
        self.fx_snapshots.remove(&EffectKind::None);
    }

    /// The settings as they read back after a restart, with the effects this
    /// version adds: what arrives from another device is kept in this form
    /// at once, so that no restart changes it.
    pub(crate) fn into_loaded(mut self) -> Self {
        self.settle();
        self.fx_catalogue = add_new_effects(&mut self.fx_selection, &self.fx_catalogue);
        self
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
        settings.settle();
        // Files from before the stem quality moved to the Performance page:
        // their own choice of Fast or Best becomes that page's choice.
        settings.limits = migrated_limits(settings.limits, saved_stems_quality(text));
        settings.limits = migrated_keylock(settings.limits, saved_keylock_fine(text));
        // Files from before collections: their music folders become the
        // first collection, on. An unreadable list of collections falls back
        // to the same, so the folders in use are never lost.
        if !text.contains("\"collections\"") || rejected.iter().any(|r| r == "collections") {
            settings.collections =
                crate::collections::Collections::from_folders(saved_music_folders(text));
        }
        (settings, rejected)
    }

    /// The settings as saved: `music_folders` repeats the active
    /// collections' folders, for earlier versions reading the same file.
    pub fn to_json(&self) -> serde_json::Result<String> {
        let mut value = serde_json::to_value(self)?;
        if let serde_json::Value::Object(fields) = &mut value {
            let folders = serde_json::to_value(self.collections.folders())?;
            fields.insert("music_folders".to_owned(), folders);
        }
        serde_json::to_string_pretty(&value)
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
        self.save_to(&settings_path())
    }

    fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = self.to_json().map_err(std::io::Error::other)?;
        fades_formats::files::replace(path, text.as_bytes())
    }

    /// The master headroom of the mixing mode in use (no longer a setting).
    pub fn headroom_db(&self) -> f32 {
        if self.external_mixer.on {
            EXTERNAL_HEADROOM_DB
        } else {
            HEADROOM_DB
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
            main: match self.main_output {
                MainOutput::Auto => None,
                MainOutput::Channels(l, r) => Some((l, r)),
            },
            inputs: false,
            input_session: input_session(),
            session_buffer: session_buffer(),
        }
    }
}

/// The iPad's buffer is set on its audio session, which goes below the
/// 256 frames the audio library holds it to.
#[cfg(target_os = "ios")]
fn session_buffer() -> Option<fn(u32, u32) -> u32> {
    Some(crate::ios_audio::set_buffer)
}

#[cfg(not(target_os = "ios"))]
fn session_buffer() -> Option<fn(u32, u32) -> u32> {
    None
}

/// The iPad's audio session plays only, or plays and records while the
/// inputs are open.
#[cfg(target_os = "ios")]
fn input_session() -> Option<fn(bool)> {
    Some(crate::ios_audio::set_inputs)
}

#[cfg(not(target_os = "ios"))]
fn input_session() -> Option<fn(bool)> {
    None
}

#[cfg(test)]
mod tests {
    use super::{Settings, last_whole};

    fn settings_file(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("fades-settings-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).expect("folder");
        dir.join("settings.json")
    }

    fn with_decks(deck_count: usize) -> Settings {
        Settings {
            deck_count,
            ..Settings::default()
        }
    }

    #[test]
    fn a_damaged_settings_file_gives_the_ones_of_the_last_start() {
        for damaged in ["", "null", "{\"deck_count\": 4, \"dev", "\u{0}\u{0}\u{0}"] {
            let path = settings_file("damaged");
            with_decks(4).save_to(&path).expect("save");
            assert_eq!(Settings::load_from(&path).deck_count, 4);
            std::fs::write(&path, damaged).expect("damage");
            assert_eq!(Settings::load_from(&path).deck_count, 4, "{damaged:?}");
            assert_eq!(Settings::load_from(&path).deck_count, 4, "and again");
            std::fs::remove_dir_all(path.parent().expect("folder")).expect("clean");
        }
    }

    #[test]
    fn settings_reset_by_hand_stay_reset() {
        let path = settings_file("reset");
        with_decks(4).save_to(&path).expect("save");
        Settings::load_from(&path);
        assert!(last_whole(&path).exists());
        std::fs::remove_file(&path).expect("remove");
        assert_eq!(
            Settings::load_from(&path).deck_count,
            Settings::default().deck_count
        );
        std::fs::remove_dir_all(path.parent().expect("folder")).expect("clean");
    }

    #[test]
    fn a_save_that_fails_leaves_the_settings_whole() {
        let path = settings_file("fails");
        with_decks(4).save_to(&path).expect("save");
        std::fs::create_dir(path.with_file_name("settings.json.part")).expect("in the way");
        assert!(with_decks(2).save_to(&path).is_err());
        assert_eq!(Settings::load_from(&path).deck_count, 4);
        std::fs::remove_dir_all(path.parent().expect("folder")).expect("clean");
    }

    #[test]
    fn the_device_limits_read_tolerantly_and_default_to_automatic() {
        use fades_capability::Choice;
        let none = super::Settings::default();
        assert_eq!(none.limits, fades_capability::LimitChoices::default());
        let (s, rejected) = super::Settings::from_json(
            r#"{"deck_count": 4, "limits": {"max_decks": {"Manual": 2}, "stem_model": 7},
                "deck_count_wanted": 4}"#,
        );
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(s.limits.max_decks, Choice::Manual(2));
        assert_eq!(s.limits.stem_model, Choice::Auto, "unreadable: Automatic");
        assert_eq!(s.deck_count_wanted, Some(4));
        let (old, _) = super::Settings::from_json(r#"{"deck_count": 2}"#);
        assert_eq!(old.deck_count_wanted, None, "files from before");
        let (bad, rejected) =
            super::Settings::from_json(r#"{"deck_count_wanted": "x", "deck_count": 4}"#);
        assert_eq!(rejected, ["deck_count_wanted"]);
        assert_eq!((bad.deck_count, bad.deck_count_wanted), (4, None));
    }

    #[test]
    fn a_file_with_the_removed_microphone_still_loads() {
        let (s, rejected) = super::Settings::from_json(
            r#"{"deck_count": 4, "microphone_gain": 0.5,
                "input_routing": {"decks": [[2, 3], null, null, null],
                                  "microphone": [4, 5], "send": [6, 7]}}"#,
        );
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(s.deck_count, 4);
        assert_eq!(s.input_routing.decks[0], Some((2, 3)));
        assert_eq!(s.input_routing.send, Some((6, 7)));
        let saved = s.to_json().expect("written");
        assert!(!saved.contains("microphone"), "no longer written");
    }

    #[test]
    fn the_diagnose_switch_is_off_until_turned_on_and_reads_tolerantly() {
        assert!(!super::Settings::default().diagnose);
        let (old, rejected) = super::Settings::from_json(r#"{"deck_count": 2}"#);
        assert_eq!(rejected, Vec::<String>::new());
        assert!(!old.diagnose, "files from before");
        let (on, _) = super::Settings::from_json(r#"{"diagnose": true}"#);
        assert!(on.diagnose);
        let (bad, rejected) = super::Settings::from_json(r#"{"diagnose": 3, "deck_count": 2}"#);
        assert_eq!(rejected, ["diagnose"]);
        assert!(!bad.diagnose);
    }

    #[test]
    fn the_guests_in_the_collection_are_saved_and_older_files_have_none() {
        let s = super::Settings {
            guest_collections: vec!["KEY".into()],
            ..super::Settings::default()
        };
        let (back, rejected) = super::Settings::from_json(&s.to_json().expect("written"));
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(back.guest_collections, ["KEY"]);
        let (old, rejected) = super::Settings::from_json(r#"{"deck_count": 2}"#);
        assert!(rejected.is_empty(), "{rejected:?}");
        assert!(old.guest_collections.is_empty(), "files from before");
        let (bad, rejected) =
            super::Settings::from_json(r#"{"guest_collections": 3, "deck_count": 4}"#);
        assert_eq!(rejected, ["guest_collections"]);
        assert_eq!((bad.deck_count, bad.guest_collections.len()), (4, 0));
    }

    #[test]
    fn files_with_the_old_mixer_fx_fade_still_load() {
        let (s, rejected) = super::Settings::from_json(
            r#"{"mixer_fx_fade": true, "mixer_fx_fade_s": 2.5, "deck_count": 2}"#,
        );
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(s.deck_count, 2);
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
    fn the_stem_model_is_automatic_by_default_and_an_old_quality_moves_to_the_limits() {
        use fades_capability::{Choice, StemModel};
        assert_eq!(Settings::default().limits.stem_model, Choice::Auto);
        let (s, rejected) = Settings::from_json(r#"{"row_height": 30.0}"#);
        assert_eq!(s.limits.stem_model, Choice::Auto, "files from before");
        assert!(rejected.is_empty(), "{rejected:?}");
        let model = |json: &str| Settings::from_json(json).0.limits.stem_model;
        assert_eq!(
            model(r#"{"stems_quality": "Fast"}"#),
            Choice::Manual(StemModel::Short)
        );
        assert_eq!(
            model(r#"{"stems_quality": "Best"}"#),
            Choice::Manual(StemModel::Long)
        );
        assert_eq!(model(r#"{"stems_quality": "Auto"}"#), Choice::Auto);
        assert_eq!(model(r#"{"stems_quality": "Huge"}"#), Choice::Auto);
        assert_eq!(
            model(r#"{"stems_quality": "Fast", "limits": {"stem_model": {"Manual": "Long"}}}"#),
            Choice::Manual(StemModel::Long),
            "the Performance page's own choice wins"
        );
        let (s, _) = Settings::from_json(r#"{"stems_quality": "Huge", "row_height": 30.0}"#);
        assert!((s.row_height - 30.0).abs() < f32::EPSILON);
        let saved = Settings::from_json(r#"{"stems_quality": "Fast"}"#).0;
        let text = saved.to_json().unwrap();
        assert!(!text.contains("stems_quality"), "no longer saved");
        assert_eq!(model(&text), Choice::Manual(StemModel::Short), "kept once");
    }

    #[test]
    fn the_old_keylock_boolean_becomes_the_performance_pages_choice() {
        use fades_capability::{Choice, KeylockQuality};
        let keylock = |json: &str| Settings::from_json(json).0.limits.keylock;
        assert_eq!(Settings::default().limits.keylock, Choice::Auto);
        assert_eq!(
            keylock(r#"{"row_height": 30.0}"#),
            Choice::Auto,
            "from before"
        );
        // The old default was Light and always written: true was chosen.
        assert_eq!(
            keylock(r#"{"keylock_fine": true}"#),
            Choice::Manual(KeylockQuality::Fine)
        );
        assert_eq!(keylock(r#"{"keylock_fine": false}"#), Choice::Auto);
        assert_eq!(keylock(r#"{"keylock_fine": "yes"}"#), Choice::Auto);
        assert_eq!(
            keylock(r#"{"keylock_fine": true, "limits": {"keylock": {"Manual": "Light"}}}"#),
            Choice::Manual(KeylockQuality::Light),
            "the page's own choice wins"
        );
        let (s, rejected) = Settings::from_json(r#"{"keylock_fine": true}"#);
        assert!(rejected.is_empty(), "{rejected:?}");
        let text = s.to_json().unwrap();
        assert!(!text.contains("keylock_fine"), "no longer saved");
        assert_eq!(
            keylock(&text),
            Choice::Manual(KeylockQuality::Fine),
            "kept once"
        );
    }

    #[test]
    fn the_headroom_is_fixed_at_the_defaults_it_had() {
        assert_eq!(HEADROOM_DB.to_bits(), (-3.0f32).to_bits());
        assert_eq!(EXTERNAL_HEADROOM_DB.to_bits(), 0.0f32.to_bits());
        let mut s = Settings::default();
        assert_eq!(s.headroom_db().to_bits(), HEADROOM_DB.to_bits());
        s.external_mixer.on = true;
        assert_eq!(s.headroom_db().to_bits(), EXTERNAL_HEADROOM_DB.to_bits());
    }

    #[test]
    fn settings_of_removed_preferences_load_and_leave_the_rest() {
        let (s, rejected) = Settings::from_json(
            r#"{"deck_count": 4, "snap": false, "auto_fade_s": 9.0, "auto_gain": false,
                "headroom_db": -9.0, "headroom_on_meters": true, "show_automatic_cues": false,
                "external_mixer": {"on": true, "headroom_db": -6.0, "headroom_on_meters": true,
                                   "auto_gain": false, "fx_control": true}}"#,
        );
        assert_eq!(rejected, Vec::<String>::new());
        assert_eq!(s.deck_count, 4);
        assert!(!s.snap);
        assert!(s.external_mixer.on && s.external_mixer.fx_control);
        assert_eq!(s.headroom_db().to_bits(), EXTERNAL_HEADROOM_DB.to_bits());
        let saved = serde_json::to_string(&s).unwrap();
        for gone in [
            "auto_fade_s",
            "\"auto_gain\"",
            "headroom",
            "show_automatic_cues",
        ] {
            assert!(!saved.contains(gone), "{gone} written again");
        }
        let (on, _) = Settings::from_json(r#"{"show_automatic_cues": true}"#);
        assert_eq!(on, loaded_from_nothing(), "true is ignored as well");
    }

    #[test]
    fn the_fx_units_modes_load_as_earlier_versions_saved_them() {
        let (s, rejected) = Settings::from_json(
            r#"{"deck_count": 4, "fx_units": 4,
                "fx_panel_mode": ["Single", "DrumMachine", "Group", "Single"],
                "fx_routing": ["Send", "Insert", "PostFader", "Insert"]}"#,
        );
        assert_eq!(rejected, Vec::<String>::new());
        assert_eq!(
            s.fx_panel_mode,
            [
                FxMode::Single,
                FxMode::DrumMachine,
                FxMode::Group,
                FxMode::Single
            ]
        );
        assert_eq!((s.deck_count, s.fx_units), (4, 4));
        assert_eq!(s.fx_routing[2], FxRouting::PostFader);
        let (back, _) = Settings::from_json(&serde_json::to_string(&s).unwrap());
        assert_eq!(back.fx_panel_mode, s.fx_panel_mode, "written again");
        let (none, _) = Settings::from_json(r#"{"deck_count": 4}"#);
        assert_eq!(none.fx_panel_mode, [FxMode::Group; FX_UNITS], "never saved");
    }

    /// The settings an empty file loads.
    fn loaded_from_nothing() -> Settings {
        Settings::from_json("{}").0
    }

    #[test]
    fn the_waveforms_start_at_the_fixed_zoom() {
        assert_eq!(crate::deck_view::DEFAULT_ZOOM_S.to_bits(), 4.0f64.to_bits());
        let d = Settings::default();
        assert_eq!(
            d.wave_zoom_s.to_bits(),
            crate::deck_view::DEFAULT_ZOOM_S.to_bits()
        );
        assert_eq!(
            d.strip_zoom_s.to_bits(),
            crate::deck_view::DEFAULT_ZOOM_S.to_bits()
        );
    }

    #[test]
    fn external_mixer_outputs_follow_its_routing() {
        let mut s = Settings::default();
        assert_eq!(s.external_mixer.outputs(), fades_engine::Outputs::Internal);
        s.external_mixer.on = true;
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
        use EffectKind::{Delay, Reverb, ReverseDelay, SmoothGater};
        let (mut s, _) = Settings::from_json(r#"{"fx_selection": ["Reverb", "Delay"]}"#);
        s.fx_catalogue = add_new_effects(&mut s.fx_selection, &s.fx_catalogue);
        let new: Vec<EffectKind> = default_fx_selection()
            .into_iter()
            .filter(|k| !first_catalogue().contains(k))
            .collect();
        assert_eq!(s.fx_selection[..2], [Reverb, Delay]);
        assert_eq!(s.fx_selection[2..], new[..]);
        assert_eq!(new.first(), Some(&ReverseDelay));
        assert_eq!(new.last(), Some(&SmoothGater));
        s.fx_selection.truncate(2);
        let known = s.fx_catalogue.clone();
        add_new_effects(&mut s.fx_selection, &known);
        assert_eq!(s.fx_selection, [Reverb, Delay]);
    }

    #[test]
    fn the_removed_effect_modifiers_in_saved_settings_are_dropped() {
        use EffectKind::{Delay, Reverb};
        let (s, rejected) = Settings::from_json(
            r#"{"fx_selection": ["Delay", "ModFilter", "ModDecay", "Reverb"],
                "fx_catalogue": ["Delay", "ModFilter", "ModDecay"],
                "fx_snapshots": {"ModFilter": {}, "ModDecay": {}, "Reverb": {}}}"#,
        );
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(s.fx_selection, [Delay, Reverb]);
        assert_eq!(s.fx_catalogue, [Delay]);
        assert!(s.fx_snapshots.contains_key(&Reverb));
    }

    #[test]
    fn removed_effects_in_saved_lists_become_the_kept_ones_once() {
        use EffectKind::{Delay, Flanger, Reverb};
        let (s, rejected) = Settings::from_json(
            r#"{"fx_selection": ["Echo", "Filter", "Delay", "GlassReverb", "MacroZap",
                    "RisingEcho", "Flanger", "ReverseGrain", "MacroGrainSweep"],
                "fx_catalogue": ["Delay", "Ringmod", "PingPong", "MacroGrainPhase", "Reverb"],
                "fx_snapshots": {"BeatChopper": {}, "RisingEcho": {}, "Reverb": {}}}"#,
        );
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(s.fx_selection, [Delay, Reverb, Flanger]);
        assert_eq!(s.fx_catalogue, [Delay, Reverb]);
        assert!(!s.fx_snapshots.contains_key(&EffectKind::None));
        assert_eq!(kept_effects(&[EffectKind::None, Delay, Delay]), [Delay]);
        assert_eq!(kept_effects(&[EffectKind::PartEcho, Reverb]), [Reverb]);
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
    fn a_theme_key_of_an_older_file_is_ignored() {
        let s: Settings = serde_json::from_str(r#"{"theme": "Light", "deck_count": 3}"#).unwrap();
        assert_eq!(s.deck_count, 3);
    }

    #[test]
    fn the_render_one_thread_key_of_an_older_file_is_ignored() {
        let s: Settings =
            serde_json::from_str(r#"{"render_one_thread": true, "deck_count": 3}"#).unwrap();
        assert_eq!(s.deck_count, 3);
        let text = s.to_json().unwrap();
        assert!(
            !text.contains("render_one_thread"),
            "it is not written again"
        );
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
    fn the_track_editor_shows_only_once_it_is_ticked() {
        use crate::browser::TreeNode as N;
        let (mut s, _) = Settings::from_json(r#"{"hidden_tree_nodes": ["Music"]}"#);
        assert_eq!(s.hidden_nodes(), [N::Music, N::TrackEditor]);
        s.show_track_editor = true;
        assert_eq!(s.hidden_nodes(), [N::Music]);
        // Hidden by its tick in an earlier version: the new tick counts.
        s.hidden_tree_nodes.push(N::TrackEditor);
        assert_eq!(s.hidden_nodes(), [N::Music]);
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
    fn tree_order_round_trips_and_an_old_file_has_none() {
        use crate::browser::TreeNode;
        let old: Settings = serde_json::from_str(r#"{"deck_count": 2}"#).unwrap();
        assert!(old.tree_order.is_empty(), "the default order");
        let s = Settings {
            tree_order: vec![TreeNode::Playlists, TreeNode::Next, TreeNode::Collections],
            ..Settings::default()
        };
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        let (later, rejected) =
            Settings::from_json(r#"{"tree_order": ["Loops", "Somewhere", "Next"]}"#);
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(
            later.tree_order,
            [TreeNode::Loops, TreeNode::Next],
            "an item of a later version is skipped, the others kept"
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
    fn the_old_automatic_cues_switch_is_ignored_whatever_it_holds() {
        for saved in ["false", "true", "\"yes\""] {
            let text = format!(r#"{{"deck_count": 4, "show_automatic_cues": {saved}}}"#);
            let (s, rejected) = Settings::from_json(&text);
            assert_eq!(rejected, Vec::<String>::new(), "{saved}");
            assert_eq!(s.deck_count, 4, "{saved}: the rest is kept");
        }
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
        assert_eq!(
            old.collections.folders(),
            [PathBuf::from("/Volumes/USB/Music")]
        );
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
    fn earlier_music_folders_become_the_first_collection() {
        use crate::collections::{Collections, FIRST};
        let (old, rejected) =
            Settings::from_json(r#"{"deck_count": 4, "music_folders": ["/m", "/Volumes/USB"]}"#);
        assert_eq!(rejected, Vec::<String>::new());
        assert_eq!(old.collections.list().len(), 1);
        assert_eq!(old.collections.active_names(), [FIRST]);
        assert_eq!(
            old.collections.folders(),
            [PathBuf::from("/m"), PathBuf::from("/Volumes/USB")]
        );
        assert_eq!(old.deck_count, 4, "the rest loads as before");
        let (none, _) = Settings::from_json("{}");
        assert_eq!(none.collections, Collections::default());
    }

    #[test]
    fn collections_round_trip_with_the_active_folders_for_earlier_versions() {
        let collections = crate::collections::Collections::from_folders(vec![PathBuf::from("/m")])
            .created("Gig")
            .unwrap()
            .with_folder(1, PathBuf::from("/Volumes/USB/Gig"))
            .unwrap();
        let s = Settings {
            collections,
            ..Settings::default()
        };
        let text = s.to_json().unwrap();
        let (back, rejected) = Settings::from_json(&text);
        assert_eq!(rejected, Vec::<String>::new());
        assert_eq!(back.collections, s.collections, "the active ones restored");
        assert_eq!(back.collections.active(), [0, 1]);
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            value["music_folders"],
            serde_json::json!(["/m", "/Volumes/USB/Gig"]),
            "what an earlier version scans: every active collection's folders"
        );
    }

    #[test]
    fn collections_of_the_first_version_and_odd_files_still_read() {
        use crate::collections::FIRST;
        let first_version = r#"{"collections": {"list": [
            {"name": "Collection", "folders": ["/m"]},
            {"name": "Gig", "folders": ["/Volumes/USB/Gig"]}], "active": 1},
            "music_folders": ["/Volumes/USB/Gig"]}"#;
        let (s, rejected) = Settings::from_json(first_version);
        assert_eq!(rejected, Vec::<String>::new());
        assert_eq!(s.collections.active_names(), ["Gig"], "one index, as saved");
        let value: serde_json::Value = serde_json::from_str(&s.to_json().unwrap()).unwrap();
        assert_eq!(value["collections"]["active"], serde_json::json!([1]));
        assert_eq!(
            value["music_folders"],
            serde_json::json!(["/Volumes/USB/Gig"]),
            "a collection off is not scanned by an earlier version"
        );

        let (empty, rejected) =
            Settings::from_json(r#"{"collections": {"list": []}, "music_folders": ["/m"]}"#);
        assert_eq!(rejected, Vec::<String>::new());
        assert_eq!(empty.collections.active_names(), [FIRST]);
        assert_eq!(
            empty.collections.list().len(),
            1,
            "never without a collection"
        );

        // An earlier build saved the file again: it dropped `collections`
        // and kept the folders in use.
        let (again, _) = Settings::from_json(r#"{"music_folders": ["/Volumes/USB/Gig"]}"#);
        assert_eq!(again.collections.active_names(), [FIRST]);
        assert_eq!(
            again.collections.folders(),
            [PathBuf::from("/Volumes/USB/Gig")]
        );
    }

    #[test]
    fn unreadable_collections_keep_the_active_folders() {
        let (s, rejected) = Settings::from_json(
            r#"{"collections": {"list": "broken"}, "music_folders": ["/Volumes/USB/Gig"]}"#,
        );
        assert_eq!(rejected, ["collections"]);
        assert_eq!(s.collections.folders(), [PathBuf::from("/Volumes/USB/Gig")]);
    }

    #[test]
    fn the_overviews_keep_the_mode_they_showed_before_they_had_their_own() {
        use crate::waveform::WaveMode;
        let mode = |json: &str| Settings::from_json(json).0.overview_wave_mode;
        assert_eq!(
            mode(r#"{"wave_mode": "Mono"}"#),
            WaveMode::ThreeBand,
            "Mono is not a choice any more"
        );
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
        assert_eq!(s.wave_mode, WaveMode::ThreeBand);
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
