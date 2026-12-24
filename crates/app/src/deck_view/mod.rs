use crate::toolkit::Type;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, Align, Layout, Rect, Ui, vec2};
use fades_analysis::{Analysis, Options as AnalysisOptions};
use fades_control::{MoveMode, MoveSize};
use fades_engine::{Command, DeckCommand, DeckState, Grid, Material, StemCommand, SyncState};
use fades_formats::nml::{KeyNotation, MusicalKey};
use fades_formats::tempo::TempoMap;
use fades_library::CuePoint;

use crate::browser::TrackDrag;
use crate::covers;
use crate::cue_list::CueList;
use crate::deck_informer::{DeckInformer, Key, Notice};
use crate::grid_edit::GridEdit;
use crate::theme;
use crate::waveform::{self, Peaks};

mod big_view;
mod bottom;
mod cue_menu;
mod cue_panel;
pub(crate) mod dn2;
mod dn2_panels;
mod dn2_snapshot;
mod dvs;
mod dvs_calibration;
mod dvs_meter;
mod dvs_rows;
mod feed;
mod grid_panel;
mod header;
pub mod heights;
mod held_popup;
mod interleave;
pub use interleave::Shared;
mod keep;
pub(crate) mod layout_menu;
#[cfg(test)]
mod load_footprint;
mod mix_marks;
mod move_panel;
mod pad_drag;
mod pad_panel;
mod parts;
mod prepare;
mod readouts;
mod scrub;
mod sections;
mod stem_row;
pub(crate) mod stream_load;
pub(crate) mod strip;
mod tap_onsets;
mod tempo_smooth;
mod wave_scale;
mod waveforms;

pub use big_view::{
    BigView, StemPlace, big_view_deck, position_toggled, split_all, with_own_lanes,
};
pub use pad_panel::{PadLabel, PadModeView};
use parts::Area;
pub use parts::{DeckParts, LayoutEdit, by_row, row_lead};
#[cfg(test)]
pub use readouts::Readout;
pub use readouts::Warnings;
pub use tap_onsets::Tapped;

#[cfg(test)]
pub(crate) use bottom::{PAD_HEIGHT, PAD_MODE_WIDTH, SLICE_SIZE_WIDTH};
pub(crate) use dvs::DvsSetup;
#[cfg(test)]
pub(crate) use dvs::{
    PANEL_SCOPE as DVS_PANEL_SCOPE, PANEL_WIDTH as DVS_PANEL_WIDTH, setup_panel as dvs_setup_panel,
};
pub(crate) use dvs_calibration::{correction_grid as dvs_correction_grid, slider as dvs_slider};
#[cfg(test)]
pub(crate) use dvs_rows::COLUMN_GAP as DVS_COLUMN_GAP;
pub(crate) use dvs_rows::{
    RowsView as DvsRowsView, deck_rows as dvs_deck_rows, label_width as dvs_label_width,
    needle_rows as dvs_needle_rows, top_rows as dvs_top_rows,
};
pub(crate) use header::{clock, sync_press};
pub(crate) use scrub::bend_seconds;
pub(crate) use stem_row::{stem_colour, stem_name};
use waveforms::OverviewKey;

pub const DEFAULT_ZOOM_S: f64 = 4.0;
pub const MIN_ZOOM_S: f64 = 0.5;
pub const MAX_ZOOM_S: f64 = 32.0;

const COVER: f32 = 58.0;
/// The tempo fader's column: as wide as the fader, so nothing in it
/// reaches into the gap beside the body.
const TEMPO_COLUMN: f32 = crate::toolkit::FADER_WIDTH;
const PLAYHEAD_AT: f64 = 0.35;
const JUMP_BUTTON: f32 = 34.0;
const SIZE_BUTTON: f32 = 34.0;
const ARROW: f32 = 20.0;
const OVERVIEW: f32 = 40.0;

const ZOOM_STEP: f64 = 1.5;

/// What a − / + button zooms: each kind has one value shared by every deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomKind {
    /// The close-up inside the deck: its zoomed waveform, or its stem lanes.
    Deck,
    /// The long waveform strips above the decks (parallel sizes).
    Strip,
}

/// The factor of one − (`zoom_in` false) or + step.
pub fn zoom_factor(zoom_in: bool) -> f64 {
    if zoom_in { 1.0 / ZOOM_STEP } else { ZOOM_STEP }
}

/// The half window (seconds) after a − / + step, kept within the limits.
pub fn zoom_step(half_window_s: f64, factor: f64) -> f64 {
    let zoomed = half_window_s * factor;
    if zoomed.is_finite() {
        zoomed.clamp(MIN_ZOOM_S, MAX_ZOOM_S)
    } else {
        half_window_s
    }
}
pub(crate) const SIZES: [(f64, &str); 12] = [
    (1.0 / 32.0, "1/32"),
    (0.0625, "1/16"),
    (0.125, "1/8"),
    (0.25, "1/4"),
    (0.5, "1/2"),
    (1.0, "1"),
    (2.0, "2"),
    (4.0, "4"),
    (8.0, "8"),
    (16.0, "16"),
    (32.0, "32"),
    (64.0, "64"),
];
const TEMPO_LOCK_EPSILON: f64 = 0.0005;
/// A tempo this close to 1 is the track's own (set on purpose, exactly).
const OWN_TEMPO_EPSILON: f64 = 1e-9;
/// How close (on -1..1) a fader counts as at the on-screen position.
const FADER_AT_ZERO: f32 = 0.02;

#[derive(Debug, Clone, Copy, Default)]
struct TempoLock {
    fader: Option<f32>,
    settled: bool,
}

pub const TEMPO_RANGES: [f32; 14] = [
    0.02, 0.04, 0.06, 0.08, 0.10, 0.12, 0.14, 0.16, 0.18, 0.20, 0.25, 0.35, 0.50, 1.0,
];

enum LoadEvent {
    Step(prepare::Step),
    Analyzed(Box<Analysis>),
    Failed(String),
}

struct Loading {
    request: LoadRequest,
    events: Receiver<LoadEvent>,
    decoded: bool,
    analysing: bool,
    /// The id and layers of the track the deck plays while it decodes.
    growing: Option<(u64, usize)>,
}

/// One waveform per stem, for the stem lanes.
type StemPeaks = [Peaks; fades_engine::STEMS];

impl Loaded {
    /// The name of the track's file, without its extension.
    fn file_name(&self) -> String {
        self.path
            .file_stem()
            .map_or_else(|| self.name.clone(), |s| s.to_string_lossy().into_owned())
    }

    /// The cover's texture, made from the decoded picture the first time.
    fn cover_handle(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        if self.cover_texture.is_none()
            && let Some(image) = self.cover.take()
        {
            self.cover_texture =
                Some(ctx.load_texture("cover", image, egui::TextureOptions::LINEAR));
        }
        self.cover_texture.clone()
    }
}

struct Loaded {
    name: String,
    title: String,
    artist: String,
    comment: String,
    cover: Option<egui::ColorImage>,
    cover_colour: Option<egui::Color32>,
    cover_texture: Option<egui::TextureHandle>,
    peaks: Peaks,
    track_id: Option<i64>,
    key_text: Option<String>,
    lufs: Option<f64>,
    cues: CueList,
    locked: bool,
    /// The track's grid is its stored map (`LoadRequest::grid_stored`).
    grid_stored: bool,
    stems: Option<Vec<fades_formats::stem::StemInfo>>,
    stem_peaks: Option<Box<StemPeaks>>,
    /// Stems still being separated (realtime stems).
    growing: Option<Box<stem_row::GrowingLanes>>,
    /// The whole decoded track (`None` while it still decodes).
    audio: Option<Arc<fades_decode::Track>>,
    /// The spectrogram, worked out once the track is decoded.
    spectrogram: Option<waveform::spectro::SpectroJob>,
    /// Tap tempo's onsets, from the first tap on.
    tap_onsets: tap_onsets::TapOnsets,
    path: PathBuf,
    /// A guest's track: how it was loaded, for a copy on another deck.
    guest: Option<Box<LoadRequest>>,
    /// The decoded stems and what masters them, kept so that an audio
    /// restart can hand them to the new engine (`keep`).
    stem_audio: Option<Arc<fades_engine::Stems>>,
    stem_settings: Option<fades_engine::StemMasterSettings>,
    /// The deck plays from flash: what it plays and its mix. The whole
    /// track (`audio`) and stems (`stem_audio`) are then not kept.
    streamed: Option<stream_load::StreamedAudio>,
}

impl Loaded {
    /// What the panel shows of `request`, before its audio, cover, stems
    /// and waveforms arrive.
    fn shown(request: LoadRequest, cues: CueList, peaks: Peaks) -> Self {
        let guest = request.guest.is_some().then(|| Box::new(request.clone()));
        Self {
            name: request.name,
            title: request.title,
            artist: request.artist,
            comment: request.comment,
            cover: None,
            cover_colour: None,
            cover_texture: None,
            peaks,
            track_id: request.track_id,
            key_text: request.key_text,
            lufs: request.lufs,
            locked: request.locked,
            grid_stored: request.grid_stored,
            cues,
            stems: None,
            stem_peaks: None,
            growing: None,
            audio: None,
            spectrogram: None,
            tap_onsets: tap_onsets::TapOnsets::default(),
            path: request.path,
            guest,
            stem_audio: None,
            stem_settings: None,
            streamed: None,
        }
    }
}

/// A phone's performance deck: the height of its finger-sized row
/// (`phone::Metrics::row`), and whether its stem controls are left out
/// (the four decks of a phone's main screen).
#[derive(Clone, Copy)]
struct PhoneRow {
    height: f32,
    stems_hidden: bool,
}

impl PhoneRow {
    const FINGER: Self = Self {
        height: 44.0,
        stems_hidden: false,
    };
}

/// How a deck draws on the hub's main screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Perform {
    /// Not a performance deck.
    Off,
    /// The one-line header: four decks on the screen.
    Compact,
    /// The full header: two decks on the screen.
    Full,
}

/// The deck's size. Where its big view goes is a choice of its own, in the
/// deck's parts (`DeckParts::position`): a size never moves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum DeckSize {
    Micro,
    Essential,
    #[default]
    Full,
    Advanced,
    /// The parallel values joined a size and a position above the decks,
    /// before the position was a choice of its own. They stay so saved
    /// settings and layouts still read: `big_view::split` turns them into
    /// a size and a position.
    ParallelSlim,
    ParallelFull,
    ParallelSlimAdvanced,
    ParallelFullAdvanced,
}

impl DeckSize {
    /// The sizes to pick from. Full and Advanced are one size to pick:
    /// Full, whose Move/Cue/Grid panel the deck's tabs open and close
    /// (Advanced is Full with it open, and stays so saved settings read).
    pub const ALL: [Self; 3] = [Self::Micro, Self::Essential, Self::Full];

    /// The size as the lists show it: Advanced reads as Full.
    pub fn picked(self) -> Self {
        match self.base() {
            Self::Advanced => Self::Full,
            size => size,
        }
    }

    /// `self` changed to the listed `size`: picking Full keeps an open
    /// panel open.
    #[must_use]
    pub fn pick(self, size: Self) -> Self {
        if size == Self::Full && self.base() == Self::Advanced {
            Self::Advanced
        } else {
            size
        }
    }

    /// The size alone, without the position an earlier parallel value
    /// joined to it.
    pub fn base(self) -> Self {
        match self {
            Self::ParallelSlim | Self::ParallelFull => Self::Full,
            Self::ParallelSlimAdvanced | Self::ParallelFullAdvanced => Self::Advanced,
            size => size,
        }
    }

    /// The position an earlier parallel value joined to its size (`None`
    /// for a size alone).
    pub fn saved_position(self) -> Option<WaveAbove> {
        match self {
            Self::ParallelSlim | Self::ParallelSlimAdvanced => Some(WaveAbove::Small),
            Self::ParallelFull | Self::ParallelFullAdvanced => Some(WaveAbove::Big),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Micro => "Micro",
            Self::Essential => "Essential",
            Self::Full => "Full",
            Self::Advanced => "Advanced",
            Self::ParallelSlim => "Parallel Slim",
            Self::ParallelFull => "Parallel Full",
            Self::ParallelSlimAdvanced => "Parallel Slim Advanced",
            Self::ParallelFullAdvanced => "Parallel Full Advanced",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Micro => Self::Essential,
            Self::Essential => Self::Full,
            _ => Self::Micro,
        }
    }

    /// Sizes that show the Move/Cue/Grid panel under the deck.
    pub fn advanced(self) -> bool {
        self.base() == Self::Advanced
    }
}

/// Where the decks' big view is: in the deck, or in a strip above the
/// decks, small or big. One choice for the four decks, whatever their size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum WaveAbove {
    #[default]
    Off,
    Small,
    Big,
}

impl WaveAbove {
    pub const ALL: [Self; 3] = [Self::Off, Self::Small, Self::Big];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "In the deck",
            Self::Small => "Above, small",
            Self::Big => "Above, big",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum PanelTab {
    Move,
    #[default]
    Cue,
    Grid,
}

impl PanelTab {
    /// In the order of their tabs (and of `Action::DeckPanel`'s panel).
    pub const ALL: [Self; 3] = [Self::Move, Self::Cue, Self::Grid];

    /// Its place in [`Self::ALL`].
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&t| t == self).unwrap_or(0)
    }

    /// The panel's name in the deck's layout menu.
    pub fn name(self) -> &'static str {
        match self {
            Self::Move => "Beat jump and move panel",
            Self::Cue => "Cue panel",
            Self::Grid => "Grid panel",
        }
    }
}

/// Where a load's names, comment and key come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// The request has them.
    Given,
    /// The file's tags, read as it loads.
    InTags,
}

#[derive(Debug, Clone)]
pub struct LoadRequest {
    pub path: PathBuf,
    pub name: String,
    pub title: String,
    pub artist: String,
    pub comment: String,
    pub track_id: Option<i64>,
    /// The track's tempo map (`fades_library::grid::track_map`).
    pub tempo: Option<TempoMap>,
    /// The map is the library's stored one: the grid-marker cues are not
    /// read into it any more.
    pub grid_stored: bool,
    pub cue_s: Option<f64>,
    pub cues: Vec<CuePoint>,
    pub key_text: Option<String>,
    pub lufs: Option<f64>,
    pub locked: bool,
    pub duplicate_of: Option<usize>,
    pub analysis: Option<AnalysisOptions>,
    pub cover: covers::Source,
    pub names: Names,
    pub stems: Option<PathBuf>,
    pub output_rate: u32,
    /// A guest's track (`track_id` is then `None`).
    pub guest: Option<crate::guests::GuestTrack>,
    /// What decides whether the load plays from flash (`streaming`); `None`
    /// (the default): it does not.
    pub stream: Option<crate::streaming::Setup>,
    /// The panel only shows the track: the engine already plays it (a
    /// set's playback loaded it), so nothing is sent to the deck.
    pub shows_only: bool,
}

impl LoadRequest {
    pub fn file(path: PathBuf) -> Self {
        let name = path.file_stem().map_or_else(
            || path.display().to_string(),
            |s| s.to_string_lossy().into_owned(),
        );
        Self {
            cover: covers::Source::File(path.clone()),
            names: Names::Given,
            path,
            title: name.clone(),
            name,
            artist: String::new(),
            comment: String::new(),
            track_id: None,
            tempo: None,
            grid_stored: false,
            cue_s: None,
            cues: Vec::new(),
            key_text: None,
            lufs: None,
            locked: false,
            duplicate_of: None,
            analysis: Some(AnalysisOptions::default()),
            stems: None,
            output_rate: 44_100,
            guest: None,
            stream: None,
            shows_only: false,
        }
    }
}

/// Where the deck stands, as the app sets it each frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Standing {
    /// The deck has the focus.
    pub focused: bool,
    /// How the deck stands while a set plays.
    pub set_play: DeckPlay,
}

/// How a deck stands while a set plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeckPlay {
    /// No set plays.
    #[default]
    Own,
    /// The set plays it: the User may take it.
    Played,
    /// The User took it: back to the set at its next load on it.
    Taken,
}

pub enum DeckEvent {
    /// Taps on the beat, with the onsets their grid is fitted to.
    TapGrid {
        deck: usize,
        tapped: Tapped,
        onsets: Arc<[fades_analysis::Transient]>,
    },
    Analyzed {
        track_id: i64,
        analysis: Box<Analysis>,
        keep_grid: bool,
    },
    /// The analysis of a dropped file reached this deck.
    DroppedAnalyzed(usize),
    Overview {
        track_id: i64,
        overview: Vec<u8>,
    },
    ShowInBrowser(i64),
    /// The cover was tapped on the compact hub: the library opens.
    OpenLibrary(usize),
    /// Another deck's header was dropped on `deck`: its track loads there.
    LoadFrom {
        deck: usize,
        from: usize,
    },
    /// The deck's letter was tapped on the compact hub: its full screen opens.
    OpenDeck(usize),
    /// TAKE while a set plays the deck: the User plays it from here.
    TakeDeck(usize),
    Duplicate {
        deck: usize,
        from: usize,
    },
    Bend {
        deck: usize,
        direction: f64,
        down: bool,
    },
    Action(fades_control::Action),
    Grid {
        deck: usize,
        edit: GridEdit,
    },
    Lock {
        deck: usize,
        locked: bool,
    },
    Reanalyse {
        deck: usize,
        grid: bool,
    },
    CuePick {
        deck: usize,
        index: usize,
    },
    CueRename {
        deck: usize,
        name: String,
    },
    /// A layout change from the deck's right-click menu.
    Layout(LayoutEdit),
    /// An Overbridge deck's box picked in its panel.
    OverbridgeBox {
        deck: usize,
        id: fades_dn2::usb::BoxId,
    },
    /// Save the deck's box's project as a snapshot named so.
    OverbridgeSnapshotSave {
        deck: usize,
        name: String,
    },
    /// A snapshot dropped on the deck: load it onto the box (asked first).
    OverbridgeSnapshotLoad {
        deck: usize,
        path: std::path::PathBuf,
    },
    /// The deck's snapshot note was clicked away.
    OverbridgeSnapshotDismiss(usize),
    /// Open the editor of the deck's box (a Digitone II).
    OverbridgeEditor(usize),
    /// An Overbridge deck's settings or routes changed in its panels.
    OverbridgeSettings {
        deck: usize,
        settings: crate::dn2::box_settings::BoxSettings,
    },
    /// A DVS deck's setup changed in its own panel: its timecode settings
    /// and input pair.
    Dvs {
        deck: usize,
        setup: Box<(crate::timecode::DeckTimecode, Option<(u16, u16)>)>,
    },
    /// A DVS deck's input calibration asked for in its panel.
    DvsCalibrate {
        deck: usize,
        action: crate::timecode::calibration::Calibrate,
    },
}

#[derive(Default)]
pub struct Hold {
    down: bool,
}

impl Hold {
    pub fn update(&mut self, down: bool) -> Option<bool> {
        (down != self.down).then(|| {
            self.down = down;
            down
        })
    }

    pub fn button(&mut self, response: &egui::Response) -> Option<bool> {
        let held = self.down && response.ctx.input(|i| i.pointer.primary_down());
        self.update(response.is_pointer_button_down_on() || held)
    }

    pub fn down(&self) -> bool {
        self.down
    }
}

/// CUE, CUP and reverse, each held or not.
#[derive(Default)]
struct TransportHolds {
    cue: Hold,
    cup: Hold,
    rev: Hold,
}

/// What a deck asks of the app, taken at its next frame.
#[derive(Debug, Default)]
pub struct Pending {
    /// A file to load.
    pub open: Option<PathBuf>,
    /// A library track to load.
    pub track: Option<i64>,
    /// The loop to save.
    pub save_loop: bool,
}

#[allow(clippy::struct_excessive_bools)]
pub struct DeckView {
    pub index: usize,
    pub stem_controls: [fades_engine::StemControls; fades_engine::STEMS],
    /// Each stem's FX send as the User last set it on screen: every load
    /// and every start goes back to it. A controller's knob moves the send
    /// (`stem_controls`) and leaves this alone.
    pub(crate) stem_sends: [f32; fades_engine::STEMS],
    /// The stems' levels now, before their volumes.
    pub stem_peaks: [f32; fades_engine::STEMS],
    loading: Option<Loading>,
    loaded: Option<Loaded>,
    informer: DeckInformer,
    /// The transport's buttons that act while held.
    held: TransportHolds,
    tempo_fader: f32,
    /// Where the controller's tempo fader last was (0..1).
    hardware_fader: Option<f32>,
    /// The deck went back to its own tempo without the controller's fader
    /// (started alone, reset): in absolute mode the fader takes the tempo
    /// again only once it passes the on-screen position.
    fader_detached: bool,
    /// The deck's tempo on the last frame, to see it change.
    seen_tempo: f64,
    tempo_lock: Option<TempoLock>,
    tempo_range: f32,
    key_notation: KeyNotation,
    bend: [Hold; 2],
    slice_buttons: [Hold; fades_engine::SLICES],
    events: Vec<DeckEvent>,
    loop_beats: f64,
    size_offset: usize,
    shown_size: Option<(f64, usize)>,
    /// The parts shown; the settings keep a copy, like the size.
    parts: DeckParts,
    /// How many decks the screen shows (the layout menu offers 2 or 4).
    pub deck_count: usize,
    /// The features on: the types the layout menu offers, and where the
    /// deck's loop can be dragged or saved.
    pub features: crate::features::Features,
    /// The pads of the controller playing this deck, while it has pad modes.
    pub pad_modes: Option<PadModeView>,
    /// The pad mode picked on screen, shown instead of the controller's.
    pub pad_mode_pick: Option<usize>,
    /// The controller's pad mode when last seen.
    pub pad_mode_seen: Option<usize>,
    /// What the pads of a controller with pad modes of its own show on this
    /// deck (the S4 MK2: hot cues 1–4 or 5–8, beat jump, loops, freeze,
    /// move).
    pub controller_pads: Option<fades_control::pad_modes::ControllerPads>,
    /// The deck's pad mode: what its pad row (and the S4 MK2's pads) play.
    pub pad_mode: crate::deck_pad_mode::DeckPadMode,
    pub panel: Option<PanelTab>,
    cue_map: bool,
    cue_name: Option<String>,
    /// The menu of one cue point, while it is open.
    cue_menu: Option<cue_menu::CueMenu>,
    /// Edits from the cue menu, for the app to make: the cue's id in the
    /// deck's list and the edit.
    cue_edits: Vec<(u32, crate::cue_list::CueEdit)>,
    /// How many hotcue sets the app has sent this deck.
    hotcue_sets: u64,
    /// The grid last given to the deck (`set_grid`): the one the engine
    /// counts beats with, drawn while the engine holds a grid.
    grid: Option<Grid>,
    /// How many grids the view gave the deck: the engine's count
    /// (`GridSummary::generation`) once it has taken them all.
    grids_sent: u64,
    confirm_autogrid: bool,
    /// The grid panel's tools go on a second row (from the plan).
    split: heights::Split,
    pub tick: bool,
    /// The phase against the master once it holds still: what the grid
    /// panel's FIX moves the grid by.
    pub phase_fix: Option<f64>,
    pub standing: Standing,
    move_mode: MoveMode,
    move_size: MoveSize,
    move_held: Option<(i32, std::time::Instant, u32)>,
    zoom_texture: Option<egui::TextureHandle>,
    /// The playhead the scrolling waveforms are drawn at, moved on every
    /// frame between the engine's reports.
    scroll: crate::scroll_clock::ScrollClock,
    /// How much of its track the zoomed waveforms show, against the
    /// master's (see `wave_scale`).
    wave_scale: wave_scale::WaveScale,
    overview_texture: Option<(egui::TextureHandle, OverviewKey)>,
    rect: Option<Rect>,
    wave_rect: Option<Rect>,
    /// The strip above the decks the layout gives this deck, whatever its
    /// own size (`strip::shared`); the stored size stays as it is.
    strip_given: WaveAbove,
    pub(crate) zoom_height: f32,
    /// The deck's height, card included (from the plan).
    pub height: f32,
    /// How far the last frame's contents went past their bands (or the
    /// grid panel's row past the deck): a check for the tests, never fed
    /// back into the layout.
    pub(crate) overflow: f32,
    /// Where the last frame drew the card's bands, top to bottom (tests).
    pub(crate) bands: Vec<Rect>,
    /// A Micro deck's play button and whole-track strip as drawn (a phone's
    /// main-screen deck: its play button, no strip).
    pub(crate) micro_drawn: (Option<Rect>, Option<Rect>),
    /// The body's right edge as given and the tempo column as drawn, in a
    /// deck with a body (tests).
    pub(crate) sides: Option<(f32, Rect)>,
    /// The transport row and the hotcue row as drawn (tests).
    pub(crate) rows_drawn: (Option<Rect>, Option<Rect>),
    /// The pad row's pad mode picker and slice size list as drawn (tests).
    pub(crate) pickers_drawn: (Option<Rect>, Option<Rect>),
    /// The zoomed waveform in the deck as drawn (tests).
    pub(crate) wave_drawn: Option<Rect>,
    /// The stem lanes in the deck as drawn, top to bottom, each with the x
    /// ranges its stem's waveform is drawn over (tests).
    pub(crate) lanes_drawn: Vec<(Rect, Vec<(f32, f32)>)>,
    /// The block of the stems' controls in the strip above the decks, on
    /// the deck's colour, as drawn (tests).
    pub(crate) stem_block: Option<Rect>,
    /// The tempo a DVS deck shows (see `tempo_smooth`).
    shown_tempo: Option<f64>,
    /// The tempo the fader shows while a record drives it, or the DVS
    /// master it follows does (see `tempo_smooth`).
    shown_fader_tempo: Option<f64>,
    /// The sync master is a DVS deck (`App::update`): its tempo wobbles
    /// with the record.
    pub(crate) master_dvs: bool,
    /// What a drag on a big waveform does (`scrub`).
    grab: scrub::Grab,
    pub zoom_s: f64,
    /// The strips' zoom, shown here; the value lives in the settings.
    strip_zoom_s: f64,
    /// A − / + click waiting for the app to apply it to every deck.
    zoom_click: Option<(ZoomKind, f64)>,
    pub warnings: readouts::Warnings,
    pub auto_cue_db: Option<i32>,
    end_warning_since: Option<std::time::Instant>,
    pub compact: bool,
    /// Whether the stems feature is on.
    pub show_stems: bool,
    /// Whether stems will come for the track the deck loads or plays
    /// (`realtime_stems::stems_coming`, from the app): their controls have
    /// their place before the stems are there.
    pub stems_coming: bool,
    /// Every track this deck loads gets stems (live separation on, tracks
    /// load as stems): it keeps the room for them, loaded or not, so a
    /// load never changes its height.
    pub stems_always: bool,
    size: DeckSize,
    /// What the deck asks of the app at its next frame.
    pub pending: Pending,
    pub sample_deck: Option<Box<crate::sample_view::SampleView>>,
    pub sample_state: Option<fades_engine::SampleState>,
    /// Drawn as a performance deck (`heights::PERFORM`) on the hub's main screen.
    perform: Perform,
    /// A tap on the cover opens the library (the compact hub), instead of
    /// asking for a file.
    touch_hub: bool,
    /// The card's bottom margin when the screen sets it (the last deck of
    /// a phone's main screen, so its controls come near the screen's edge).
    bottom_margin: Option<i8>,
    /// A phone's performance deck: its strip row is a finger tall and has
    /// the PLAY button (`set_phone_main`).
    phone_main: bool,
    /// What a phone's performance deck is drawn with.
    phone_row: PhoneRow,
    /// The height asked for the strip above the deck (the hub's main screen
    /// stretches it to fill the screen); none: the size's own.
    strip_height: Option<f32>,
    /// How tall the card drew last as a performance deck, and as which.
    perform_drawn: Option<(Perform, f32)>,
    /// The tint behind the card (a preference).
    pub(crate) tint: crate::deck_tint::Tint,
    pub live: bool,
    /// The deck's DN2 and whether one is offered (`App::poll_dn2`).
    pub(crate) dn2: crate::dn2::DeckDn2,
    /// The Overbridge deck's popup open over the app, if any.
    pub(crate) dn2_popup: Dn2Popup,
    /// The live input's meter, trim, spectrum and scope, while `live`
    /// (`App::feed_live_views`).
    pub(crate) live_view: Option<Box<crate::live_input::LiveView>>,
    /// The deck's timecode, while a record drives it (`App::poll_timecode`).
    pub(crate) timecode: Option<crate::timecode::HeaderTimecode>,
    /// The deck's DVS setup, while it is a DVS deck (`App::feed_dvs_views`).
    pub(crate) dvs: Option<Box<DvsSetup>>,
    /// Whether the last load asked for stems ("Load as Track" does not):
    /// realtime separation starts only when it did.
    pub stems_wanted: bool,
    /// The analysis's automatic cues of the loaded track, kept by the app.
    pub automatic: crate::automatic_cues::Marks,
}

/// The popup an Overbridge deck has open: one at a time.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Dn2Popup {
    #[default]
    Closed,
    /// The box's settings (and a Digitone II's routes).
    Settings,
    /// A new snapshot's name, as typed so far.
    SnapshotName(String),
}

impl DeckView {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            stem_controls: [fades_engine::StemControls::default(); fades_engine::STEMS],
            stem_sends: fades_engine::StemControls::default_sends(),
            stem_peaks: [0.0; fades_engine::STEMS],
            loading: None,
            loaded: None,
            informer: DeckInformer::default(),
            held: TransportHolds::default(),
            tempo_fader: 0.0,
            hardware_fader: None,
            fader_detached: false,
            seen_tempo: 1.0,
            tempo_lock: None,
            tempo_range: 0.08,
            key_notation: KeyNotation::default(),
            compact: false,
            show_stems: true,
            stems_coming: false,
            stems_always: false,
            size: DeckSize::Full,
            bend: [Hold::default(), Hold::default()],
            slice_buttons: std::array::from_fn(|_| Hold::default()),
            events: Vec::new(),
            loop_beats: crate::status::DeckStatus::default().loop_beats,
            size_offset: 0,
            shown_size: None,
            parts: DeckParts::default(),
            deck_count: 2,
            features: crate::features::Features::default(),
            pad_modes: None,
            pad_mode_pick: None,
            controller_pads: None,
            pad_mode_seen: None,
            pad_mode: crate::deck_pad_mode::DeckPadMode::default(),
            panel: None,
            cue_map: false,
            cue_name: None,
            cue_menu: None,
            cue_edits: Vec::new(),
            hotcue_sets: 0,
            grid: None,
            grids_sent: 0,
            confirm_autogrid: false,
            split: heights::Split::default(),
            tick: false,
            phase_fix: None,
            standing: Standing::default(),
            move_mode: crate::status::DeckStatus::default().move_mode,
            move_size: crate::status::DeckStatus::default().move_size,
            move_held: None,
            zoom_texture: None,
            scroll: crate::scroll_clock::ScrollClock::default(),
            wave_scale: wave_scale::WaveScale::default(),
            overview_texture: None,
            rect: None,
            wave_rect: None,
            strip_given: WaveAbove::Off,
            zoom_height: 80.0,
            height: 300.0,
            overflow: 0.0,
            bands: Vec::new(),
            micro_drawn: (None, None),
            sides: None,
            rows_drawn: (None, None),
            pickers_drawn: (None, None),
            wave_drawn: None,
            lanes_drawn: Vec::new(),
            stem_block: None,
            shown_tempo: None,
            shown_fader_tempo: None,
            master_dvs: false,
            grab: scrub::Grab::default(),
            zoom_s: DEFAULT_ZOOM_S,
            strip_zoom_s: DEFAULT_ZOOM_S,
            zoom_click: None,
            warnings: readouts::Warnings::default(),
            auto_cue_db: None,
            end_warning_since: None,
            pending: Pending::default(),
            sample_deck: None,
            live: false,
            live_view: None,
            dn2: crate::dn2::DeckDn2::default(),
            dn2_popup: Dn2Popup::Closed,
            timecode: None,
            dvs: None,
            stems_wanted: true,
            sample_state: None,
            perform: Perform::Off,
            touch_hub: false,
            bottom_margin: None,
            phone_main: false,
            phone_row: PhoneRow::FINGER,
            strip_height: None,
            perform_drawn: None,
            tint: crate::deck_tint::Tint::Deck,
            automatic: crate::automatic_cues::Marks::default(),
        }
    }

    /// The stem controls back at rest, each FX send where the User left it.
    pub(crate) fn rest_stem_controls(&mut self) {
        self.stem_controls = self.stem_sends.map(|fx_send| fades_engine::StemControls {
            fx_send,
            ..fades_engine::StemControls::default()
        });
    }

    /// The stem's FX knob turned on screen: its send, remembered.
    pub(crate) fn set_stem_send(&mut self, stem: usize, send: f32, out: &mut Vec<Command>) {
        if let Some(kept) = self.stem_sends.get_mut(stem) {
            *kept = send;
        }
        let part = fades_control::StemPart::FxAmount;
        self.apply_stem(stem, part, fades_control::Trigger::Set(send), out);
    }

    pub fn resend_stem_controls(&self, out: &mut Vec<Command>) {
        for (stem, controls) in self.stem_controls.iter().enumerate() {
            out.push(Command::Stem(
                self.index,
                StemCommand::Controls(stem, *controls),
            ));
        }
    }

    pub fn apply_stem(
        &mut self,
        stem: usize,
        part: fades_control::StemPart,
        trigger: fades_control::Trigger,
        out: &mut Vec<Command>,
    ) {
        if let Some(controls) = self.stem_controls.get_mut(stem)
            && crate::stems::apply(controls, part, trigger)
        {
            out.push(Command::Stem(
                self.index,
                StemCommand::Controls(stem, *controls),
            ));
        }
    }

    pub fn loop_beats(&self) -> f64 {
        self.loop_beats
    }

    pub fn set_loop_beats(&mut self, beats: f64) {
        self.loop_beats = beats;
    }

    pub fn move_mode(&self) -> MoveMode {
        self.move_mode
    }

    pub fn set_move_mode(&mut self, mode: MoveMode) {
        self.move_mode = mode;
    }

    pub fn move_size(&self) -> MoveSize {
        self.move_size
    }

    pub fn set_move_size(&mut self, size: MoveSize) {
        self.move_size = size;
    }

    pub fn move_command(&self, steps: i32) -> Option<DeckCommand> {
        crate::moves::command(self.move_mode, self.move_size, steps, self.loop_beats)
    }

    /// What to call the loaded track: its title, or its file name when it has
    /// none; empty with nothing loaded.
    pub fn track_label(&self) -> &str {
        self.loaded.as_ref().map_or("", |l| {
            if l.title.is_empty() {
                &l.name
            } else {
                &l.title
            }
        })
    }

    pub fn letter(&self) -> char {
        fades_control::deck_letter(self.index)
    }

    fn deck(&self, command: DeckCommand) -> Command {
        Command::Deck(self.index, command)
    }

    /// The command giving the deck `grid`, which the view keeps to draw:
    /// the view and the engine count beats on the same map.
    pub fn set_grid(&mut self, grid: Option<Grid>) -> Command {
        self.grid.clone_from(&grid);
        self.grids_sent += 1;
        self.deck(DeckCommand::SetGrid(grid))
    }

    /// The engine has taken the last grid the view gave the deck.
    #[cfg(test)]
    pub fn grid_applied(&self, state: &DeckState) -> bool {
        state.grid.is_some_and(|g| g.generation == self.grids_sent)
    }

    /// The deck's grid, while the engine holds one (`state`): the one
    /// last given to it.
    pub fn grid<'a>(&'a self, state: &DeckState) -> Option<&'a Grid> {
        state.grid.and(self.grid.as_ref())
    }

    pub fn load(&mut self, request: LoadRequest) {
        self.stems_wanted = true;
        let (tx, rx) = mpsc::channel();
        let missing =
            request.tempo.is_none() || request.key_text.is_none() || request.lufs.is_none();
        // A panel that only shows sends no grid the analysis would find.
        let options = request.analysis.filter(|_| missing && !request.shows_only);
        let analysing = options.is_some();
        let sources = prepare::Sources {
            path: request.path.clone(),
            cover: request.cover.clone(),
            read_tags: request.names == Names::InTags,
            stems: request.stems.clone(),
            output_rate: request.output_rate,
            auto_cue_db: self
                .auto_cue_db
                .filter(|_| request.cue_s.is_none() && request.duplicate_of.is_none()),
            stream: request.stream.clone(),
        };
        std::thread::spawn(move || {
            let sent = |step| tx.send(LoadEvent::Step(step)).is_ok();
            match prepare::prepare(&sources, &sent) {
                Ok(Some(track)) => {
                    if let Some(options) = options {
                        let phase = crate::memory::phase();
                        let analysis = fades_analysis::analyze(&track, &options);
                        phase.end("load: analyze");
                        drop(tx.send(LoadEvent::Analyzed(Box::new(analysis))));
                    }
                }
                Ok(None) => {}
                Err(e) => drop(tx.send(LoadEvent::Failed(e))),
            }
        });
        for key in [Key::DeckLocked, Key::DeckType, Key::Unplayable] {
            self.informer.remove(key);
        }
        self.loading = Some(Loading {
            request,
            events: rx,
            decoded: false,
            analysing,
            growing: None,
        });
    }

    /// Fits a grid to `tapped` once the track's onsets are there: a
    /// `DeckEvent::TapGrid` from `poll`.
    pub fn tap_grid(&mut self, tapped: Tapped) {
        if let Some(loaded) = &mut self.loaded {
            loaded.tap_onsets.ask(tapped);
        }
    }

    fn tapped_grid(&mut self) -> Option<DeckEvent> {
        let decoding = self.loading.is_some();
        let loaded = self.loaded.as_mut()?;
        let (audio, streamed, path) = (&loaded.audio, &loaded.streamed, &loaded.path);
        let (tapped, onsets) = loaded.tap_onsets.take(|| {
            if let Some(audio) = audio {
                Some(tap_onsets::Source::Held(Arc::clone(audio)))
            } else if let Some(mix) = streamed.as_ref().and_then(|s| s.mix.as_ref()) {
                Some(tap_onsets::Source::Flash(Arc::clone(mix)))
            } else {
                (!decoding).then(|| tap_onsets::Source::File(path.clone()))
            }
        })?;
        Some(DeckEvent::TapGrid {
            deck: self.index,
            tapped,
            onsets,
        })
    }

    /// A tempo fader on a controller moved. `relative`: the tempo changes by
    /// as much as the fader moved, wherever the fader is.
    pub fn apply_tempo(
        &mut self,
        trigger: fades_control::Trigger,
        relative: bool,
        out: &mut Vec<Command>,
    ) {
        if let fades_control::Trigger::Set(v) = trigger
            && !relative
            && self.fader_detached
        {
            let before = self.hardware_fader.replace(v);
            if !takes_over(before, v, self.tempo_fader) {
                return;
            }
            self.fader_detached = false;
        }
        let Some(trigger) = fader_trigger(&mut self.hardware_fader, trigger, relative) else {
            return;
        };
        let range = self.tempo_range;
        self.move_tempo_fader(trigger, out, |f| 1.0 + f64::from(f * range));
    }

    /// The controller's tempo fader moved without changing the tempo.
    pub fn move_tempo_fader_only(&mut self, trigger: fades_control::Trigger) {
        if let fades_control::Trigger::Set(v) = trigger {
            self.hardware_fader = Some(v);
        }
    }

    pub fn apply_platter_tempo(&mut self, trigger: fades_control::Trigger, out: &mut Vec<Command>) {
        self.move_tempo_fader(trigger, out, crate::platter::tempo_ratio);
    }

    pub fn apply_relative_tempo(&mut self, steps: f32, out: &mut Vec<Command>) {
        if self.tempo_lock.is_some() {
            return;
        }
        self.tempo_fader = relative_tempo_fader(self.tempo_fader, steps, self.tempo_range);
        let ratio = 1.0 + f64::from(self.tempo_fader * self.tempo_range);
        out.push(self.deck(DeckCommand::SetTempo(ratio)));
    }

    fn move_tempo_fader(
        &mut self,
        trigger: fades_control::Trigger,
        out: &mut Vec<Command>,
        ratio: impl Fn(f32) -> f64,
    ) {
        if let Some(lock) = &mut self.tempo_lock {
            if let fades_control::Trigger::Set(v) = trigger {
                lock.fader = Some(v);
            }
            return;
        }
        let fader = match trigger {
            fades_control::Trigger::Set(v) => v * 2.0 - 1.0,
            fades_control::Trigger::Delta(d) => self.tempo_fader + d / 100.0,
            _ => return,
        };
        self.tempo_fader = fader.clamp(-1.0, 1.0);
        out.push(self.deck(DeckCommand::SetTempo(ratio(self.tempo_fader))));
    }

    pub fn toggle_tempo_lock(&mut self, absolute: bool, out: &mut Vec<Command>) {
        if let Some(lock) = self.tempo_lock.take() {
            if let (true, Some(v)) = (absolute, lock.fader) {
                self.apply_tempo(fades_control::Trigger::Set(v), false, out);
            }
        } else {
            self.tempo_lock = Some(TempoLock::default());
            self.tempo_fader = 0.0;
            out.push(self.deck(DeckCommand::SetTempo(1.0)));
        }
    }

    /// Each frame, with the deck's tempo: when it went back to its own
    /// tempo while the fader stood elsewhere (the deck started alone at its
    /// own tempo, or was reset), the fader shows 0 % and the controller's
    /// fader is detached until it passes there.
    pub fn watch_own_tempo(&mut self, tempo: f64) {
        let before = std::mem::replace(&mut self.seen_tempo, tempo);
        let changed = (before - tempo).abs() > OWN_TEMPO_EPSILON;
        let own = (tempo - 1.0).abs() <= OWN_TEMPO_EPSILON;
        if changed && own && self.tempo_fader.abs() > FADER_AT_ZERO {
            self.tempo_fader = 0.0;
            self.fader_detached = true;
        }
    }

    pub fn tempo_locked(&self) -> bool {
        self.tempo_lock.is_some()
    }

    pub fn watch_tempo_lock(&mut self, tempo: f64) {
        let Some(lock) = &mut self.tempo_lock else {
            return;
        };
        let at_one = (tempo - 1.0).abs() <= TEMPO_LOCK_EPSILON;
        if lock.settled && !at_one {
            self.tempo_lock = None;
        } else if at_one {
            lock.settled = true;
        }
    }

    pub fn tempo_fader_position(&self) -> f32 {
        self.tempo_fader
    }

    pub fn notify(&mut self, notice: Notice) {
        self.informer
            .post(notice, None, None, crate::deck_informer::now());
    }

    pub fn notify_for(&mut self, notice: Notice, key: Key) {
        let now = crate::deck_informer::now();
        let until = now + crate::deck_informer::LOADING_WARNING_S;
        self.informer.post(notice, Some(key), Some(until), now);
    }

    /// The short text of the deck's notice under `key`, while it waits.
    #[cfg(test)]
    pub fn notice_of(&self, key: Key) -> Option<&str> {
        self.informer.short_of(key)
    }

    pub fn clear_notice(&mut self, key: Key) {
        self.informer.remove(key);
    }

    pub fn tempo_range(&self) -> f32 {
        self.tempo_range
    }

    pub fn tempo_range_index(&self) -> u8 {
        let at = TEMPO_RANGES
            .iter()
            .position(|r| (r - self.tempo_range).abs() < 1e-6)
            .unwrap_or(0);
        u8::try_from(at).unwrap_or(0)
    }

    pub fn set_tempo_range(&mut self, range: f32) {
        self.tempo_range = range;
    }

    pub fn apply_tempo_range(&mut self, trigger: fades_control::Trigger) {
        if let Some(i) = tempo_range_after(self.tempo_range_index(), trigger) {
            self.tempo_range = TEMPO_RANGES[i];
        }
    }

    pub fn key_label(&self, state: &DeckState) -> Option<String> {
        header::key_label(
            self.key_text(),
            self.key_notation,
            state.keylock,
            state.key_adjust,
        )
    }

    pub fn screen_info(&self) -> Option<(&str, &Peaks)> {
        self.loaded.as_ref().map(|l| (l.name.as_str(), &l.peaks))
    }

    pub fn apply_key_adjust(
        &self,
        state: &DeckState,
        trigger: fades_control::Trigger,
        out: &mut Vec<Command>,
    ) {
        if let Some(semitones) = key_adjust(state.key_adjust, trigger) {
            out.push(self.deck(DeckCommand::SetKeyAdjust(semitones)));
        }
    }

    pub fn set_key_notation(&mut self, notation: KeyNotation) {
        self.key_notation = notation;
    }

    pub fn key_text(&self) -> Option<&str> {
        self.loaded.as_ref().and_then(|l| l.key_text.as_deref())
    }

    /// The loudness the panel knows of its track (tests).
    #[cfg(test)]
    pub fn lufs(&self) -> Option<f64> {
        self.loaded.as_ref().and_then(|l| l.lufs)
    }

    pub fn track_end_warning(&mut self, state: &DeckState) {
        let on = crate::track_end::warning(state, self.warnings.end_s);
        match (on, self.end_warning_since) {
            (true, None) => self.end_warning_since = Some(std::time::Instant::now()),
            (false, Some(_)) => self.end_warning_since = None,
            _ => {}
        }
    }

    pub fn locked(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| l.locked)
    }

    /// The track's key and loudness changed in the library: the panel shows
    /// them. A value given as `None` stays as it is. Only what the deck
    /// shows: its sound, gain and trim are left alone.
    pub fn set_facts(&mut self, key_text: Option<String>, lufs: Option<f64>) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        if key_text.is_some() {
            loaded.key_text = key_text;
        }
        if lufs.is_some() {
            loaded.lufs = lufs;
        }
    }

    pub fn set_locked(&mut self, locked: bool) {
        if let Some(l) = &mut self.loaded {
            l.locked = locked;
        }
    }

    /// The track's grid is now its stored map.
    pub fn set_grid_stored(&mut self) {
        if let Some(l) = &mut self.loaded {
            l.grid_stored = true;
        }
    }

    pub fn cues(&self) -> Option<&CueList> {
        self.loaded.as_ref().map(|l| &l.cues)
    }

    pub fn cues_mut(&mut self) -> Option<&mut CueList> {
        self.loaded.as_mut().map(|l| &mut l.cues)
    }

    pub fn track_id(&self) -> Option<i64> {
        self.loaded.as_ref().and_then(|l| l.track_id)
    }

    /// The loaded track's title, artist and file, wherever it comes from.
    pub fn loaded_names(&self) -> Option<(&str, &str, &std::path::Path)> {
        let loaded = self.loaded.as_ref()?;
        Some((&loaded.title, &loaded.artist, &loaded.path))
    }

    /// The loaded track's length, once it is decoded.
    pub fn loaded_length_s(&self) -> Option<f64> {
        let track = self.loaded.as_ref()?.audio.as_ref()?;
        Some(track.frames() as f64 / f64::from(track.sample_rate()))
    }

    /// The files the deck has loaded or is loading, whatever they are.
    pub fn loaded_paths(&self) -> impl Iterator<Item = &std::path::Path> + Clone {
        let loaded = self.loaded.as_ref().map(|l| l.path.as_path());
        let loading = self.loading.as_ref().map(|l| l.request.path.as_path());
        loaded.into_iter().chain(loading)
    }

    /// The file of a loaded track that is neither in the library nor a
    /// guest's: the only way to copy it to another deck.
    pub fn plain_file(&self) -> Option<PathBuf> {
        let loaded = self.loaded.as_ref()?;
        (loaded.track_id.is_none() && loaded.guest.is_none()).then(|| loaded.path.clone())
    }

    /// The guest's track the deck plays, if it plays one.
    pub fn guest(&self) -> Option<&crate::guests::GuestTrack> {
        self.loaded.as_ref()?.guest.as_ref()?.guest.as_ref()
    }

    /// The guest's track the deck loads, or else plays, and its file.
    pub fn coming_guest(&self) -> Option<(&crate::guests::GuestTrack, &std::path::Path)> {
        let request = match &self.loading {
            Some(loading) => &loading.request,
            None => self.loaded.as_ref()?.guest.as_deref()?,
        };
        Some((request.guest.as_ref()?, &request.path))
    }

    /// The guest's track the deck plays, to load it on another deck: as it
    /// was loaded, with the cues, the grid and what the analysis found as
    /// they are now (edits stay in memory).
    pub fn guest_copy(&self) -> Option<LoadRequest> {
        let loaded = self.loaded.as_ref()?;
        let mut request = LoadRequest::clone(loaded.guest.as_ref()?);
        request.cues = loaded.cues.cues().cloned().collect();
        if let Some(map) = self.grid.as_ref().and_then(Grid::to_map) {
            request.tempo = Some(map);
        }
        request.key_text.clone_from(&loaded.key_text);
        request.lufs = loaded.lufs;
        request.cue_s = None;
        request.duplicate_of = None;
        Some(request)
    }

    /// The library track the deck loads, else the one it plays.
    pub fn coming_track(&self) -> Option<i64> {
        match &self.loading {
            Some(loading) => loading.request.track_id,
            None => self.track_id(),
        }
    }

    /// Whether the deck loads a track from a stem file.
    pub fn loads_stem_file(&self) -> bool {
        self.loading
            .as_ref()
            .is_some_and(|l| l.request.stems.is_some())
    }

    pub fn audio(&self) -> Option<(Arc<fades_decode::Track>, String)> {
        let l = self.loaded.as_ref()?;
        Some((Arc::clone(l.audio.as_ref()?), l.file_name()))
    }

    /// The deck's track from `start_s` to `end_s` (a sample, a loop), and
    /// its file's name: cut from memory, or read from flash when the deck
    /// streams. `None` while it is not there.
    pub fn audio_between(&self, start_s: f64, end_s: f64) -> Option<(fades_decode::Track, String)> {
        let l = self.loaded.as_ref()?;
        if let Some(audio) = &l.audio {
            return Some((
                crate::sample_capture::cut(audio, start_s, end_s),
                l.file_name(),
            ));
        }
        let mix = l.streamed.as_ref()?.mix.as_ref()?;
        let layout = mix.layout();
        // The frames `sample_capture::cut` takes, silence past the end.
        let rate = f64::from(layout.rate);
        let first = (start_s.max(0.0) * rate) as usize;
        let last = (end_s.max(start_s) * rate) as usize;
        let within = first.min(layout.frames)..last.min(layout.frames);
        let mut samples = mix
            .read_layer(0, within)
            .map_err(|e| log::warn!("streaming: cannot read the mix of {}: {e}", l.name))
            .ok()?;
        samples.resize(2 * (last - first), 0.0);
        Some((
            fades_decode::Track::from_stereo(layout.rate, samples),
            l.file_name(),
        ))
    }

    /// Whether `audio_between` has the deck's track to cut from.
    pub fn has_audio(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| {
            l.audio.is_some() || l.streamed.as_ref().is_some_and(|s| s.mix.is_some())
        })
    }

    /// The deck plays from flash: the bytes its pool holds.
    pub fn streamed_bytes(&self) -> Option<usize> {
        let streamed = self.loaded.as_ref()?.streamed.as_ref()?;
        Some(streamed.pool_bytes())
    }

    pub fn is_decoding(&self) -> bool {
        self.loading.as_ref().is_some_and(|l| !l.decoded)
    }

    /// The track is playable and its analysis on load is still running.
    pub fn is_analysing(&self) -> bool {
        self.loading
            .as_ref()
            .is_some_and(|l| l.decoded && l.analysing)
    }

    pub fn is_busy(&self) -> bool {
        self.loading.is_some()
    }

    fn send_load(
        &mut self,
        audio: prepare::Audio,
        stems: Option<crate::stems::StemHead>,
        out: &mut Vec<Command>,
    ) -> Option<Vec<fades_formats::stem::StemInfo>> {
        // A new track starts without a grid.
        self.grid = None;
        out.push(self.deck(match audio {
            prepare::Audio::Partial(p) => DeckCommand::LoadPartial(p),
            prepare::Audio::Track(t) => DeckCommand::Load(t),
            prepare::Audio::Stems(s) => DeckCommand::LoadStems(s),
            prepare::Audio::Streamed(s) => DeckCommand::LoadStreamed(s.play),
            prepare::Audio::Raw(raw) => {
                let layers = raw.layout().layers;
                let play = Arc::new(fades_engine::Streamed::new(
                    raw,
                    0..layers,
                    fades_engine::streamed::SLOTS,
                ));
                fades_engine::streamed::watch(&play);
                DeckCommand::LoadStreamed(play)
            }
        }));
        let Some(head) = stems else {
            out.push(Command::Stem(self.index, StemCommand::Mastering(None)));
            return None;
        };
        out.push(Command::Stem(
            self.index,
            StemCommand::Mastering(Some(head.master)),
        ));
        self.send_stem_controls(out);
        Some(head.info)
    }

    /// The track can play: the deck gets it (still decoding, or whole),
    /// with its grid and cues.
    fn start_playing(
        &mut self,
        playable: prepare::Playable,
        request: LoadRequest,
        out: &mut Vec<Command>,
        events: &mut Vec<DeckEvent>,
    ) {
        let prepare::Playable {
            audio,
            frames,
            rate,
            cover,
            stems,
            auto_cue_s,
            tags,
        } = playable;
        let request = match &tags {
            Some(tags) => crate::track_store::with_tags(request, tags),
            None => request,
        };
        let cues = CueList::new(&request.cues);
        let stem_settings = stems.as_ref().map(|head| head.settings);
        let streamed = match &audio {
            prepare::Audio::Streamed(s) => Some(s.clone()),
            _ => None,
        };
        let stem_info = if request.shows_only {
            // The engine has the track (or its stems) and its grid already:
            // the panel draws on the same map, and the stems' lanes.
            self.grid = request.tempo.clone().map(Grid::shared);
            stems.map(|head| head.info)
        } else {
            let stem_info = self.send_load(audio, stems, out);
            if let Some(map) = &request.tempo {
                let command = self.set_grid(Some(Grid::shared(map.clone())));
                out.push(command);
            }
            out.push(self.deck(DeckCommand::RestoreCues {
                cue_s: request.cue_s.or(auto_cue_s),
                hotcues: cues.hotcues(),
            }));
            stem_info
        };
        if let Some(from) = request.duplicate_of {
            events.push(DeckEvent::Duplicate {
                deck: self.index,
                from,
            });
        }
        // The waveforms follow (`prepare::Step::Waveforms`).
        let mut loaded = Loaded::shown(request, cues, Peaks::silent(frames, rate));
        if let Some(cover) = cover {
            loaded.cover = Some(cover.image);
            loaded.cover_colour = cover.colour;
        }
        loaded.stems = stem_info;
        loaded.stem_settings = stem_settings;
        loaded.streamed = streamed;
        self.loaded = Some(loaded);
    }

    /// Shows a move of this deck the panel did not make itself (a set
    /// playing back), as if it had made it; sends nothing: the tempo
    /// fader, the loop size and the stems' controls.
    pub fn reflect(&mut self, command: &Command) {
        match command {
            Command::Deck(d, c) if *d == self.index => match *c {
                DeckCommand::SetTempo(ratio) if self.tempo_lock.is_none() => {
                    let fader = (ratio - 1.0) / f64::from(self.tempo_range);
                    self.tempo_fader = (fader as f32).clamp(-1.0, 1.0);
                }
                DeckCommand::AutoLoop { beats } | DeckCommand::FastLoop { beats } => {
                    self.loop_beats = beats;
                }
                _ => {}
            },
            Command::Stem(d, StemCommand::Controls(stem, controls)) if *d == self.index => {
                if let Some(c) = self.stem_controls.get_mut(*stem) {
                    *c = *controls;
                }
            }
            _ => {}
        }
    }

    /// The panel shows a track the engine plays but whose file is not
    /// here (a set's track missing from the library): its name, an empty
    /// waveform `length_s` long, and nothing more.
    pub fn show_absent(&mut self, request: LoadRequest, length_s: f64) {
        const RATE: u32 = 44_100;
        self.show_empty();
        let frames = (length_s.max(0.0) * f64::from(RATE)) as usize;
        let cues = CueList::new(&request.cues);
        self.loaded = Some(Loaded::shown(request, cues, Peaks::silent(frames, RATE)));
    }

    /// The panel shows no track (the engine's deck went empty without the
    /// panel sending it: a set's playback).
    pub fn show_empty(&mut self) {
        self.loading = None;
        self.loaded = None;
        self.grid = None;
        self.overview_texture = None;
    }

    /// The track is decoded: the deck plays the whole track from where it
    /// is (`growing`: the id and layers of what it played while decoding).
    fn complete(
        &mut self,
        whole: prepare::Whole,
        growing: Option<(u64, usize)>,
        out: &mut Vec<Command>,
    ) {
        let index = self.index;
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        loaded.spectrogram = Some(waveform::spectro::SpectroJob::start(Arc::clone(
            &whole.track,
        )));
        if let Some(streamed) = &loaded.streamed {
            // The deck plays from flash: the whole track goes once the
            // spectrogram and the analysis are done with it.
            if streamed.play.layers() > 1 && whole.stems.is_none() {
                Self::stems_broke_off(index, loaded, out);
            }
            return;
        }
        loaded.audio = Some(Arc::clone(&whole.track));
        loaded.stem_audio.clone_from(&whole.stems);
        let Some((id, layers)) = growing else {
            return;
        };
        let material = match (layers > 1, whole.stems) {
            (true, Some(stems)) => Material::Stems(stems),
            (true, None) => {
                log::warn!("the stems of {} broke off: the track plays", loaded.name);
                loaded.stems = None;
                out.push(Command::Deck(index, DeckCommand::Load(whole.track)));
                out.push(Command::Stem(index, StemCommand::Mastering(None)));
                return;
            }
            (false, _) => Material::Track(whole.track),
        };
        out.push(Command::Deck(index, DeckCommand::Complete { id, material }));
    }

    /// A streamed deck's stems could not be decoded to the end: it plays
    /// its mix from flash instead (from the start, as a deck in memory
    /// does then).
    fn stems_broke_off(index: usize, loaded: &mut Loaded, out: &mut Vec<Command>) {
        log::warn!("the stems of {} broke off: the track plays", loaded.name);
        loaded.stems = None;
        let mix = loaded.streamed.as_ref().and_then(|s| s.mix.clone());
        let Some(mix) = mix else {
            out.push(Command::Deck(index, DeckCommand::Unload));
            loaded.streamed = None;
            return;
        };
        let play = Arc::new(fades_engine::Streamed::new(
            Arc::clone(&mix),
            0..1,
            fades_engine::streamed::SLOTS,
        ));
        fades_engine::streamed::watch(&play);
        loaded.streamed = Some(stream_load::StreamedAudio {
            play: Arc::clone(&play),
            mix: Some(mix),
        });
        out.push(Command::Deck(index, DeckCommand::LoadStreamed(play)));
        out.push(Command::Stem(index, StemCommand::Mastering(None)));
    }

    /// The waveforms of the track that is playing arrived.
    fn show_waveforms(&mut self, waveforms: prepare::Waveforms, events: &mut Vec<DeckEvent>) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        if let Some(track_id) = loaded.track_id {
            events.push(DeckEvent::Overview {
                track_id,
                overview: waveforms.peaks.overview(waveform::OVERVIEW_COLUMNS),
            });
        }
        loaded.peaks = waveforms.peaks;
        loaded.stem_peaks = waveforms.stem_peaks;
        self.overview_texture = None;
    }

    #[allow(clippy::too_many_lines)]
    pub fn poll(&mut self, out: &mut Vec<Command>) -> Vec<DeckEvent> {
        let mut events = std::mem::take(&mut self.events);
        events.extend(self.tapped_grid());
        while let Some(loading) = &mut self.loading {
            let event = match loading.events.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => return events,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    return events;
                }
            };
            match event {
                LoadEvent::Step(prepare::Step::Playable(playable)) => {
                    loading.decoded = true;
                    loading.growing = match &playable.audio {
                        prepare::Audio::Partial(p) if !loading.request.shows_only => {
                            Some((p.id(), p.layers()))
                        }
                        _ => None,
                    };
                    let request = loading.request.clone();
                    self.start_playing(*playable, request, out, &mut events);
                }
                LoadEvent::Step(prepare::Step::Whole(whole)) => {
                    let growing = loading.growing;
                    self.complete(*whole, growing, out);
                }
                LoadEvent::Step(prepare::Step::Waveforms(waveforms)) => {
                    let done = !loading.analysing;
                    self.show_waveforms(*waveforms, &mut events);
                    if done {
                        self.loading = None;
                    }
                }
                LoadEvent::Analyzed(analysis) => {
                    let known_grid = loading.request.tempo.is_some();
                    let guest = loading.request.guest.as_ref();
                    let dropped = guest.is_some_and(crate::guests::GuestTrack::dropped);
                    if !known_grid {
                        // (A library track's changing tempo comes with its
                        // stored map: `App::save_analysis`.)
                        let changing = analysis.tempo_map.clone().filter(|_| dropped);
                        let steady = || {
                            let g = analysis.beatgrid?;
                            TempoMap::constant(g.bpm, g.anchor_s)
                        };
                        let grid = changing.or_else(steady).map(Grid::shared);
                        let command = self.set_grid(grid);
                        out.push(command);
                    }
                    if let Some(loaded) = &mut self.loaded {
                        if loaded.key_text.is_none() {
                            loaded.key_text = analysis
                                .key
                                .and_then(|k| MusicalKey::from_value(k.nml_value()))
                                .map(MusicalKey::open_key);
                        }
                        if loaded.lufs.is_none() {
                            loaded.lufs = analysis
                                .loudness
                                .map(|l| l.integrated_lufs)
                                .filter(|l| l.is_finite());
                        }
                        if let Some(track_id) = loaded.track_id {
                            events.push(DeckEvent::Analyzed {
                                track_id,
                                analysis,
                                keep_grid: known_grid,
                            });
                        } else if dropped {
                            events.push(DeckEvent::DroppedAnalyzed(self.index));
                        }
                    }
                    self.loading = None;
                }
                LoadEvent::Failed(e) => {
                    log::warn!("cannot load {}: {e}", loading.request.name);
                    if loading.decoded {
                        // It started while decoding and cannot finish.
                        if !loading.request.shows_only {
                            out.push(self.deck(DeckCommand::Unload));
                        }
                        self.loaded = None;
                    }
                    self.notify_for(Notice::unplayable(), Key::Unplayable);
                    self.loading = None;
                }
            }
        }
        events
    }

    pub fn ui(&mut self, ui: &mut Ui, state: &DeckState, sync: &SyncState, out: &mut Vec<Command>) {
        let t = theme::get(ui.ctx());
        let frame = theme::card(&t);
        let compact = self.perform == Perform::Compact;
        let frame = if compact {
            let (top, bottom) = heights::PERFORM_MARGIN;
            frame.inner_margin(egui::Margin {
                left: 10,
                right: 10,
                top,
                bottom,
            })
        } else {
            frame
        };
        let was = frame.inner_margin.bottom;
        let frame = match self.bottom_margin {
            Some(bottom) => {
                let margin = egui::Margin {
                    bottom,
                    ..frame.inner_margin
                };
                frame.inner_margin(margin)
            }
            None => frame,
        };
        // (What the margin gives or takes goes to the inside.)
        let inner = self.height + f32::from(was)
            - f32::from(frame.inner_margin.bottom)
            - if compact {
                heights::PERFORM_CARD
            } else {
                heights::CARD
            };
        self.update_growing();
        self.end_lost_scrub(ui.ctx(), state, out);
        self.overflow = 0.0;
        self.bands.clear();
        self.micro_drawn = (None, None);
        self.sides = None;
        self.rows_drawn = (None, None);
        self.pickers_drawn = (None, None);
        self.wave_drawn = None;
        self.lanes_drawn.clear();
        self.clear_stem_squares(ui.ctx());
        let response = frame.show(ui, |ui| {
            // The tint, like the block behind the stems' controls: painted
            // over the whole card, once it is known.
            let wash = ui.painter().add(egui::Shape::Noop);
            ui.set_width(ui.available_width());
            ui.set_min_height(inner);
            ui.spacing_mut().item_spacing.y = match self.perform {
                Perform::Off => heights::GAP,
                Perform::Compact => heights::perform_gap(false),
                Perform::Full => heights::perform_gap(true),
            };
            self.area(ui, Area::Deck, |this, ui| {
                this.card(ui, state, sync, inner, out);
            });
            wash
        });
        let card = &response.response;
        let body = card.rect.shrink(theme::BORDER);
        let tint = self.tint.shape(&t, self.index, body);
        ui.painter().set(response.inner, tint);
        if self.perform != Perform::Off {
            self.perform_drawn = Some((self.perform, card.rect.height()));
        }
        self.track_drop(ui, card);
        self.snapshot_drop(ui, card);
        self.rect = Some(card.rect);
        self.cue_menu(ui);
    }

    /// Where the deck's strip above the decks was drawn last.
    #[cfg(test)]
    pub(crate) fn strip_rect(&self) -> Option<Rect> {
        self.wave_rect.filter(|_| self.parallel_strip().is_some())
    }

    /// Where the deck's card was drawn last.
    pub(crate) fn card_rect(&self) -> Option<Rect> {
        self.rect
    }

    /// Where the plan puts the deck: its height, its waveform's, and
    /// whether it shares the screen with a second row.
    pub fn place(&mut self, placed: heights::Placed) {
        self.height = placed.height;
        self.zoom_height = placed.zoom;
        self.split = placed.split;
        self.compact = placed.compact;
    }

    /// The deck's menu, for the place that stands for the deck while it
    /// shows as a mixer strip only (a live input on C or D).
    pub(crate) fn deck_menu(&mut self, ui: &mut Ui) {
        self.layout_menu(ui, Area::Deck);
    }

    /// What decides the deck's height, with the strip the layout gives it.
    pub fn shape(&self) -> heights::DeckShape {
        heights::DeckShape {
            kind: strip::kind(self.own_kind(), self.strip_given),
            ..self.own_shape()
        }
    }

    /// On the touch hub the deck is always the full deck whatever size the
    /// desktop layout keeps (the stored size is never touched).
    fn own_kind(&self) -> heights::Kind {
        let size = if self.touch_hub {
            DeckSize::Full
        } else {
            self.size
        };
        heights::Kind::of(size, self.own_position(), self.sample_deck.is_some())
    }

    /// Where the deck shows its big view: the decks' position (a Micro
    /// deck shows it only above the decks: `big_view::position_shows`).
    fn own_position(&self) -> WaveAbove {
        if self.touch_hub {
            // The hub gives every deck its strip (`give_strip`).
            return WaveAbove::Off;
        }
        self.parts.position
    }

    /// The deck's shape from its own size alone.
    fn own_shape(&self) -> heights::DeckShape {
        heights::DeckShape {
            kind: self.own_kind(),
            // The hub always shows the big view, even when the desktop's
            // layout hides it.
            big_view: if self.touch_hub {
                self.parts.big_view.unhidden(self.show_stems)
            } else {
                self.parts.big_view
            },
            // A Digitone II's track groups are its Overbridge deck's stems.
            stems: self.show_stems
                && (self.loaded.as_ref().is_some_and(|l| l.stems.is_some())
                    || self.stems_coming
                    || (self.stems_always && !self.live)
                    || self.dn2.look.as_ref().is_some_and(crate::dn2::Look::groups)),
            // On the touch hub the stem controls live in the decks only,
            // never on the big waveform.
            stem_place: if self.touch_hub {
                StemPlace::InDeck
            } else {
                self.parts.stem_place(self.own_position())
            },
            pad_modes: self.pad_modes.is_some(),
            panel: self.panel,
            confirm_autogrid: self.confirm_autogrid,
        }
    }

    /// Draws `add` in a band exactly `height` tall: what the band holds
    /// never changes the deck's height.
    fn band<R>(
        &mut self,
        ui: &mut Ui,
        height: f32,
        add: impl FnOnce(&mut Self, &mut Ui) -> R,
    ) -> R {
        let size = vec2(ui.available_width(), height);
        let shown = ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
            // Before the contents: egui counts a least height from the
            // cursor.
            ui.set_min_height(height);
            let inner = add(self, ui);
            self.overflow = self.overflow.max(ui.min_rect().height() - height);
            inner
        });
        self.bands.push(shown.response.rect);
        shown.inner
    }

    /// Draws `add` in a part of the deck whose background opens the layout
    /// menu on a right-click, with that part's column under the pointer.
    /// The widgets inside keep their own clicks.
    fn area<R>(&mut self, ui: &mut Ui, area: Area, add: impl FnOnce(&mut Self, &mut Ui) -> R) -> R {
        let builder = egui::UiBuilder::new()
            .id_salt(("deck area", area))
            .sense(egui::Sense::click());
        let shown = ui.scope_builder(builder, |ui| add(self, ui));
        self.layout_popup(&shown.response, area);
        shown.inner
    }

    /// The card's contents, part by part in bands of the heights the plan
    /// counts with (`heights`).
    fn card(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        sync: &SyncState,
        inner: f32,
        out: &mut Vec<Command>,
    ) {
        // What the plan counted with: a click while drawing shows next frame.
        let shape = self.shape();
        match shape.kind {
            _ if self.perform != Perform::Off && !self.live => {
                self.perform_card(ui, state, sync, out);
            }
            // A live input: its header, then its panel in all the rest
            // (no tempo fader, no transport, loops, pads or panels: none
            // of them acts on an input).
            // An Overbridge deck: its header and its panel, with the tempo
            // fader on the right when the deck is large enough for one and
            // its box follows the clock (a Digitone II, the box with groups).
            heights::Kind::Standard { .. }
                if self.dn2.look.as_ref().is_some_and(crate::dn2::Look::groups) =>
            {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = heights::GAP;
                    let width = heights::body_width(ui.available_width() + heights::CARD);
                    let body_right = ui.cursor().left() + width;
                    ui.allocate_ui_with_layout(
                        vec2(width, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| self.dn2_body(ui, (state, sync, inner), out),
                    );
                    let tempo = ui.allocate_ui_with_layout(
                        vec2(TEMPO_COLUMN, inner),
                        Layout::top_down(Align::Center),
                        |ui| self.tempo_fader(ui, state, sync, inner, out),
                    );
                    self.sides = Some((body_right, tempo.response.rect));
                });
            }
            heights::Kind::Micro { .. } | heights::Kind::Standard { .. }
                if self.dn2.look.is_some() =>
            {
                self.dn2_body(ui, (state, sync, inner), out);
            }
            heights::Kind::Micro { .. } | heights::Kind::Standard { .. } if self.live => {
                let top = ui.cursor().top();
                self.header_band(ui, state, sync, out);
                let rest = (inner - (ui.cursor().top() - top)).max(0.0);
                self.band(ui, rest, |this, ui| this.live_input_view(ui, rest));
            }
            heights::Kind::Micro { .. } => {
                self.header_band(ui, state, sync, out);
                self.band(ui, heights::micro_strip(inner), |this, ui| {
                    this.overview_row(ui, state, true, out);
                });
            }
            heights::Kind::Sample => {
                self.header_band(ui, state, sync, out);
                self.band(ui, heights::SAMPLE_VIEW, |this, ui| {
                    if let Some(sample_deck) = &mut this.sample_deck {
                        sample_deck.ui(
                            ui,
                            this.sample_state.as_ref(),
                            &mut this.stem_controls,
                            out,
                        );
                    }
                });
            }
            heights::Kind::Standard { .. } => {
                // The header and the body on the left; the tempo fader on
                // the right over the deck's whole height.
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = heights::GAP;
                    let width = heights::body_width(ui.available_width() + heights::CARD);
                    let body_right = ui.cursor().left() + width;
                    ui.allocate_ui_with_layout(
                        vec2(width, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            let small = self.small_header();
                            let gap = ui.spacing().item_spacing.y;
                            if !small {
                                ui.spacing_mut().item_spacing.y = heights::UNDER_HEADER;
                            }
                            self.header_band(ui, state, sync, out);
                            ui.spacing_mut().item_spacing.y = gap;
                            self.body(ui, state, (sync, shape, small), out);
                        },
                    );
                    let tempo = ui.allocate_ui_with_layout(
                        vec2(TEMPO_COLUMN, inner),
                        Layout::top_down(Align::Center),
                        |ui| self.tempo_fader(ui, state, sync, inner, out),
                    );
                    self.sides = Some((body_right, tempo.response.rect));
                });
            }
        }
    }

    /// An Overbridge deck's header, then its panel in all the rest of
    /// `inner` (no transport, loops, pads or panels: none of them acts on
    /// a box).
    fn dn2_body(
        &mut self,
        ui: &mut Ui,
        (state, sync, inner): (&DeckState, &SyncState, f32),
        out: &mut Vec<Command>,
    ) {
        let top = ui.cursor().top();
        self.header_band(ui, state, sync, out);
        let rest = (inner - (ui.cursor().top() - top)).max(0.0);
        self.band(ui, rest, |this, ui| {
            let there = !this.box_absent();
            ui.add_enabled_ui(there, |ui| this.dn2_view(ui, (state, rest), out));
        });
    }

    /// The performance deck: the header, the sync row, the whole-track
    /// strip and the pads.
    fn perform_card(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        sync: &SyncState,
        out: &mut Vec<Command>,
    ) {
        self.header_band(ui, state, sync, out);
        // A compact deck's sync row is on its header's line.
        if self.perform == Perform::Full {
            self.band(ui, heights::PERFORM_CONTROL, |this, ui| {
                this.control_row(ui, state, sync, (out, false));
            });
        }
        let overview = self.perform_overview(self.perform == Perform::Full);
        self.band(ui, overview, |this, ui| {
            this.area(ui, Area::Overview, |this, ui| {
                this.overview_row(ui, state, false, out);
            });
        });
        self.rows_drawn.0 = self.bands.last().copied();
        if self.perform_stems() {
            let two_rows = self.split.stems;
            self.band(ui, stem_row::controls_height(two_rows), |this, ui| {
                this.stem_controls_row(ui, two_rows, out);
            });
        }
        let pads = if self.perform == Perform::Compact {
            heights::PERFORM_PADS
        } else {
            heights::HOTCUE_ROW
        };
        self.band(ui, pads, |this, ui| {
            this.hotcue_row(ui, state, out);
        });
        self.rows_drawn.1 = self.bands.last().copied();
    }

    /// The pads' height: low in a compact performance deck.
    pub(super) fn pad_height(&self) -> f32 {
        if self.perform == Perform::Compact {
            heights::PERFORM_PADS
        } else {
            bottom::PAD_HEIGHT
        }
    }

    /// Whether the header is the one line of the small sizes, not the one
    /// with the cover.
    fn small_header(&self) -> bool {
        match self.perform {
            Perform::Compact => true,
            Perform::Full => false,
            Perform::Off => !matches!(
                self.shape().kind,
                heights::Kind::Standard { small: false, .. }
            ),
        }
    }

    /// The header, in its band: one line in the small sizes.
    fn header_band(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        sync: &SyncState,
        out: &mut Vec<Command>,
    ) {
        let small = self.small_header();
        let height = match (small, self.perform) {
            (_, Perform::Compact) => heights::PERFORM_HEADER,
            (true, _) => heights::HEADER_SMALL,
            (false, _) => heights::HEADER,
        };
        self.band(ui, height, |this, ui| {
            this.area(ui, Area::Header, |this, ui| {
                this.header(ui, state, sync, out);
            });
        });
    }

    /// The big view that shows, above the decks (`above`) or in the deck:
    /// the lanes need a track with stems and the stems feature; above the
    /// decks the big strip too (the small strip shows the waveform). In
    /// the deck they show with one row of decks and two alike.
    fn big_shown(&self, above: bool) -> BigView {
        if above {
            self.shape().big_above()
        } else {
            self.shape().big_in_deck()
        }
    }

    /// Everything under the header, left of the tempo fader.
    fn body(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        (sync, shape, small): (&SyncState, heights::DeckShape, bool),
        out: &mut Vec<Command>,
    ) {
        use heights::{CONTROL_ROW, HOTCUE_ROW, PAD_MODES, TRANSPORT, UNDER_ZOOM};
        self.band(ui, CONTROL_ROW, |this, ui| {
            this.control_row(ui, state, sync, (out, false));
        });
        // The big view, unless it is above the decks: right under the sync
        // row, above the whole-track strip.
        match shape.big_in_deck() {
            BigView::Off => {}
            view if shape.stem_column() => {
                // The lanes, or the waveform, with the stems' controls in
                // a column at their left: as tall as the waveform with a
                // row of the controls.
                let height = heights::lanes_band(self.zoom_height, self.split);
                let lane = stem_row::lane_in(height);
                let lanes = view == BigView::StemLanes;
                self.band(ui, height, |this, ui| {
                    this.area(ui, Area::BigView, |this, ui| {
                        let lanes = (lanes, true);
                        this.stem_row(ui, state, (lane, ZoomKind::Deck), lanes, out);
                    });
                });
            }
            // The lanes without their controls: these have their row
            // under them.
            BigView::StemLanes => {
                let zoom = self.zoom_height;
                self.band(ui, zoom + UNDER_ZOOM, |this, ui| {
                    this.area(ui, Area::BigView, |this, ui| {
                        let lane = stem_row::lane_in(zoom);
                        let lanes = (true, false);
                        this.stem_row(ui, state, (lane, ZoomKind::Deck), lanes, out);
                    });
                });
            }
            BigView::Waveform => {
                let zoom = self.zoom_height;
                self.band(ui, zoom + UNDER_ZOOM, |this, ui| {
                    this.zoom_view(ui, state, zoom, out);
                });
            }
        }
        // The stems' controls where the big view would be, when the deck
        // shows none of its own (the parts under it stay where they are),
        // or under it when they are asked in the deck.
        if shape.stem_controls(self.split) {
            let two_rows = self.split.stems;
            self.band(ui, stem_row::controls_height(two_rows), |this, ui| {
                this.stem_controls_row(ui, two_rows, out);
            });
        }
        self.band(ui, heights::overview_row(small), |this, ui| {
            this.area(ui, Area::Overview, |this, ui| {
                this.overview_row(ui, state, false, out);
            });
        });
        self.band(ui, TRANSPORT, |this, ui| {
            this.area(ui, Area::Transport, |this, ui| {
                this.bottom_bar(ui, state, out);
            });
        });
        self.rows_drawn.0 = self.bands.last().copied();
        // The hotcue pads, always, and on their right the MOVE / CUE / GRID
        // tabs, which open and close the panel under the deck.
        self.band(ui, HOTCUE_ROW, |this, ui| this.hotcue_row(ui, state, out));
        self.rows_drawn.1 = self.bands.last().copied();
        // The controller's pad modes, with one row of decks and two.
        if shape.pad_modes {
            self.band(ui, PAD_MODES, |this, ui| this.pad_mode_panel(ui, state));
        }
        if let Some(tab) = shape.panel {
            let height = shape.panel_height(tab, self.split);
            self.band(ui, height, |this, ui| {
                this.advanced_panel(ui, state, tab, out);
            });
        }
    }

    pub fn wave_drop(&mut self, ui: &Ui, response: &egui::Response) {
        self.track_drop(ui, response);
        self.wave_rect = Some(response.rect);
    }

    fn track_drop(&mut self, ui: &Ui, response: &egui::Response) {
        let from_deck = response
            .dnd_hover_payload::<crate::sample_view::DeckDrag>()
            .is_some_and(|d| d.0 != self.index);
        let carried = from_deck || response.dnd_hover_payload::<TrackDrag>().is_some();
        if let Some(why) = self.deck_type().refuses_tracks() {
            self.refuse_track_drop(ui, response, carried, why);
            return;
        }
        if carried {
            let t = theme::get(ui.ctx());
            let color = t.deck(self.index);
            let painter = ui.painter();
            painter.rect_filled(response.rect, 0.0, color.gamma_multiply(0.12));
            painter.rect_stroke(
                response.rect,
                0.0,
                egui::Stroke::new(2.0, color),
                egui::StrokeKind::Inside,
            );
            painter.text(
                response.rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("Load to deck {}", self.letter()),
                egui::FontId::proportional(Type::DISPLAY),
                color,
            );
        }
        if let Some(drag) = crate::widgets::released::<TrackDrag>(response) {
            self.pending.track = Some(drag.id);
        }
        if let Some(from) = crate::widgets::released::<crate::sample_view::DeckDrag>(response)
            && from.0 != self.index
        {
            self.events.push(DeckEvent::LoadFrom {
                deck: self.index,
                from: from.0,
            });
        }
    }

    /// A track or a deck carried over a deck whose type takes no track:
    /// the forbidden sign and `why` (a sample deck's cells take tracks as
    /// samples: over one, the cell shows where it lands), and a drop there
    /// loads nothing onto the deck.
    fn refuse_track_drop(&mut self, ui: &Ui, card: &egui::Response, carried: bool, why: &str) {
        let over_cell = self.sample_deck.as_ref().is_some_and(|s| s.drop_over_cell);
        if carried && !over_cell {
            crate::toolkit::drop_zone::refuses(ui, card.rect, crate::i18n::tr(why));
        }
        // Taken and dropped: the carry ends here, with nothing loaded.
        let _ = crate::widgets::released::<TrackDrag>(card);
        let _ = crate::widgets::released::<crate::sample_view::DeckDrag>(card);
    }

    pub fn contains(&self, pos: egui::Pos2) -> bool {
        let parallel = self.wave_rect.filter(|_| self.parallel_strip().is_some());
        [self.rect, parallel]
            .into_iter()
            .flatten()
            .any(|r| r.contains(pos))
    }

    /// The height of the strip this deck shows above the decks (its big
    /// view there), unless the big view is hidden: the same for the
    /// waveform and the stem lanes, which shrink to fit it, and the same
    /// with or without a track (`strip::height`).
    pub fn parallel_strip(&self) -> Option<f32> {
        let wave = strip::wave_height(self.strip_wave());
        strip::height(wave, self.big_shown(true)).map(|h| self.strip_height.unwrap_or(h))
    }

    /// The strip above the decks the deck shows its big view in: its own
    /// size's or the one the layout gives it, `Off` for none.
    pub(crate) fn strip_wave(&self) -> WaveAbove {
        self.shape().kind.above()
    }

    /// The strip the deck's own size asks for and shows, for the layout
    /// to share (`strip::shared`): `Off` when its big view is hidden.
    pub fn strip_asked(&self) -> WaveAbove {
        let own = strip::wave_height(self.own_position());
        if strip::height(own, self.own_shape().big_above()).is_some() {
            self.own_position()
        } else {
            WaveAbove::Off
        }
    }

    /// Whether a tap on the cover opens the library.
    pub fn set_touch_hub(&mut self, on: bool) {
        self.touch_hub = on;
    }

    /// Sets the card's bottom margin (`None`: the usual one).
    pub fn set_bottom_margin(&mut self, margin: Option<i8>) {
        self.bottom_margin = margin;
    }

    /// The loaded track's cover as a texture (None with no track or no
    /// picture): what the phone shows in its island's strip.
    pub fn cover_handle(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        self.loaded.as_mut().and_then(|l| l.cover_handle(ctx))
    }

    /// Gives the loaded track a cover of `colour`.
    #[cfg(test)]
    pub(crate) fn give_cover_colour(&mut self, colour: egui::Color32) {
        if let Some(loaded) = &mut self.loaded {
            loaded.cover_colour = Some(colour);
        }
    }

    /// The colour of the loaded track's cover.
    pub fn cover_colour(&self) -> Option<egui::Color32> {
        self.loaded.as_ref().and_then(|l| l.cover_colour)
    }

    /// Whether the deck is drawn on a phone's main screen: its whole-track
    /// strip row is as tall as a finger needs (`phone::Metrics::row`) and starts with
    /// the PLAY button.
    pub fn set_phone_main(&mut self, on: bool, row: f32) {
        self.phone_main = on;
        self.phone_row.height = row;
    }

    /// Leaves the stem controls out of the performance deck (a phone's
    /// four decks have no room for them).
    pub fn set_stems_hidden(&mut self, hidden: bool) {
        self.phone_row.stems_hidden = hidden;
    }

    /// Whether the performance deck has its stem controls row.
    fn perform_stems(&self) -> bool {
        self.own_shape().stems && !self.phone_row.stems_hidden
    }

    /// The height of the performance deck's whole-track strip row, with the
    /// `full` header or the one line.
    pub(super) fn perform_overview(&self, full: bool) -> f32 {
        if self.phone_main {
            self.phone_row.height
        } else {
            heights::perform_overview(full)
        }
    }

    /// How the deck draws on the hub's main screen (`Perform`).
    pub fn set_perform(&mut self, perform: Perform) {
        self.perform = perform;
    }

    /// The strip above the deck `height` tall, or its size's own for `None`.
    pub fn set_strip_height(&mut self, height: Option<f32>) {
        self.strip_height = height;
    }

    /// How tall the card last drew as a performance deck of this kind: what
    /// the screen must count with when its contents are taller than planned.
    pub fn perform_drawn(&self, perform: Perform) -> Option<f32> {
        self.perform_drawn
            .filter(|&(was, _)| was == perform)
            .map(|(_, height)| height)
    }

    /// The performance deck's height at `width`: with the full header or
    /// the one line, the stems' controls when it has stems.
    pub fn perform_height(&self, full: bool, width: f32) -> f32 {
        let stems = if self.perform_stems() {
            stem_row::controls_height(heights::split(width).stems)
        } else {
            0.0
        };
        heights::perform(full, stems) - heights::perform_overview(full)
            + self.perform_overview(full)
    }

    /// The strip the layout gives the deck (`strip::shared`).
    pub fn give_strip(&mut self, wave: WaveAbove) {
        self.strip_given = wave;
    }

    /// The strip above the decks: the big waveform or the stem lanes, with
    /// the deck's letter over them just left of the playhead.
    pub fn strip_above(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        height: f32,
        out: &mut Vec<Command>,
    ) {
        let whole = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height));
        let view = egui::UiBuilder::new()
            .max_rect(whole)
            .layout(Layout::top_down(Align::Min));
        self.stem_block = None;
        let waves = ui
            .scope_builder(view, |ui| self.strip_view(ui, state, height, out))
            .inner
            .unwrap_or(whole);
        // Over the waveform, no background: just left of the playhead (of
        // the lanes', after the stems' controls in front of them).
        let t = theme::get(ui.ctx());
        let playhead = crate::waveform::x_of(waves, (0.0, 1.0), PLAYHEAD_AT);
        ui.painter().text(
            strip::letter_end(waves, playhead),
            egui::Align2::RIGHT_CENTER,
            self.letter(),
            egui::FontId::proportional(strip::letter_size(height)),
            t.deck_ink(self.index),
        );
    }

    /// The big view in the strip above the decks, with the stems' controls
    /// when they are asked there; where its waveforms are, when the
    /// controls or the lanes take part of it.
    fn strip_view(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        height: f32,
        out: &mut Vec<Command>,
    ) -> Option<Rect> {
        let shape = self.shape();
        let controls = shape.stem_on_strip(self.split);
        let lanes = shape.big_above() == BigView::StemLanes;
        if controls && self.strip_wave() == WaveAbove::Small {
            // Too short for lanes: the controls on a row over the waveform.
            let row = vec2(ui.available_width(), stem_row::controls_height(false));
            ui.allocate_ui_with_layout(row, Layout::top_down(Align::Min), |ui| {
                self.stem_controls_row(ui, false, out);
            });
            let rest = stem_row::under_controls(height);
            let wave = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), rest));
            self.zoom_view(ui, state, rest, out);
            Some(wave)
        } else if lanes || controls {
            let mut waves = None;
            self.area(ui, Area::BigView, |this, ui| {
                ui.set_min_size(vec2(ui.available_width(), height));
                let lane = stem_row::lane_in(height);
                let kind = (lane, ZoomKind::Strip);
                waves = this.stem_row(ui, state, kind, (lanes, controls), out);
            });
            waves
        } else {
            self.zoom_view(ui, state, height, out);
            None
        }
    }

    /// The parts the deck shows, with the panel it has open.
    pub fn parts(&self) -> DeckParts {
        DeckParts {
            panel: self.panel.unwrap_or(self.parts.panel),
            ..self.parts
        }
    }

    pub fn set_parts(&mut self, parts: DeckParts) {
        self.parts = parts;
        if self.panel.is_some() {
            self.panel = Some(parts.panel);
        }
    }

    /// The size and parts the settings keep for this deck (an earlier
    /// parallel size read as its size and position: `big_view::split`).
    pub fn set_layout(&mut self, size: DeckSize, parts: DeckParts) {
        let (size, parts) = big_view::split(size, parts);
        self.set_size(size);
        self.set_parts(parts);
    }

    /// Whether the stems' lanes are drawn: their names and waveforms.
    #[cfg(test)]
    pub fn stem_lanes_drawn(&self) -> bool {
        self.loaded
            .as_ref()
            .is_some_and(|l| l.stems.is_some() && l.stem_peaks.is_some())
    }

    /// Whether the stems' controls are on a row of the deck's own.
    #[cfg(test)]
    pub fn stems_on_own_row(&self) -> bool {
        self.shape().stem_controls(self.split)
    }

    /// Whether the stems' controls are on the big view above the decks.
    #[cfg(test)]
    pub fn stems_on_strip(&self) -> bool {
        self.shape().stem_on_strip(self.split)
    }

    /// The deck's least height, card included, where it is placed now.
    #[cfg(test)]
    pub fn min_height(&self) -> f32 {
        self.shape().least(self.compact, self.split)
    }

    /// The deck's grid with the grid markers among its cues, as earlier
    /// versions kept them: a stored map has them as pins, so it stays.
    pub fn flex(&self, grid: &Grid) -> Grid {
        if self.loaded.as_ref().is_some_and(|l| l.grid_stored) {
            return grid.clone();
        }
        let markers: Vec<f64> = self
            .cues()
            .into_iter()
            .flat_map(CueList::cues)
            .filter(|c| c.kind == CuePoint::GRID)
            .map(|c| c.start_s)
            .collect();
        Grid::new(grid.bpm(), grid.anchor_s()).with_markers(&markers)
    }

    pub fn size(&self) -> DeckSize {
        self.size
    }

    /// The deck's size (an earlier parallel size read as its size and
    /// position: `big_view::split`).
    pub fn set_size(&mut self, size: DeckSize) {
        if let Some(tab) = self.panel {
            self.parts.panel = tab;
        }
        let (size, parts) = big_view::split(size, self.parts);
        self.parts = parts;
        self.size = size;
        self.panel = size.advanced().then_some(self.parts.panel);
    }

    pub fn set_zoom(&mut self, half_window_s: f64) {
        if half_window_s.is_finite() {
            self.zoom_s = zoom_step(half_window_s, 1.0);
        }
    }

    pub fn set_strip_zoom(&mut self, half_window_s: f64) {
        if half_window_s.is_finite() {
            self.strip_zoom_s = zoom_step(half_window_s, 1.0);
        }
    }

    /// A − / + click: widens (factor > 1) or narrows the zoom of that
    /// kind on every deck, once the app takes it.
    pub fn zoom(&mut self, kind: ZoomKind, factor: f64) {
        self.zoom_click = Some((kind, factor));
    }

    /// The − / + click of the last frame, if any: the app applies it to
    /// the shared value of its kind.
    pub fn take_zoom_click(&mut self) -> Option<(ZoomKind, f64)> {
        self.zoom_click.take()
    }

    /// The half window (seconds) of that kind this deck shows.
    pub fn zoom_of(&self, kind: ZoomKind) -> f64 {
        match kind {
            ZoomKind::Deck => self.zoom_s,
            ZoomKind::Strip => self.strip_zoom_s,
        }
    }

    /// The frame at `now` draws the deck in `state`: its scrolling
    /// waveforms' playhead moves on (once per frame).
    pub fn follow_playhead(&mut self, state: &DeckState, now: std::time::Instant) {
        self.scroll.follow(state, now);
    }

    /// When this frame drew the deck: the recording's playhead moves on at
    /// that instant once the frame read its sound (`App::feed_live_views`),
    /// so it follows the sound read in the same frame as the track decks'
    /// reports.
    pub(crate) fn frame_at(&self) -> Option<std::time::Instant> {
        self.scroll.at()
    }

    /// The frame at `now` scales the zoomed waveforms against the master
    /// deck's speed (`None`: no master), moving gently when it changes.
    /// Returns whether the scale is still on its way.
    pub fn follow_master(
        &mut self,
        state: &DeckState,
        master: Option<f64>,
        now: std::time::Instant,
    ) -> bool {
        // A recording (a live input's, an Overbridge deck's) is in seconds
        // as they play: its speed is 1 whatever its tempo fader says, so a
        // beat in it lines up under the master's beat at any distance.
        let tempo = if self.recorded_head().is_some() && !state.loaded {
            1.0
        } else {
            state.tempo
        };
        let target = wave_scale::target(tempo, master);
        self.wave_scale.follow(target, now);
        self.wave_scale.settling(target)
    }

    /// Where the scrolling waveforms draw a live input's or an Overbridge
    /// deck's recording now, when it has one.
    fn recorded_head(&self) -> Option<f64> {
        self.live_view
            .as_deref()
            .and_then(crate::live_input::LiveView::recorded_head)
    }

    /// `state` with the playhead where the scrolling waveforms draw it
    /// this frame.
    /// A live input's or an Overbridge deck's: near the end of its
    /// recording, what comes in now, moving evenly.
    pub(crate) fn scrolled(&self, state: &DeckState) -> DeckState {
        let head = self.recorded_head();
        let position_s = match head {
            Some(head) if !state.loaded => head,
            _ => self.scroll.position(state),
        };
        DeckState {
            position_s,
            ..*state
        }
    }
}

fn tempo_range_after(at: u8, trigger: fades_control::Trigger) -> Option<usize> {
    let n = TEMPO_RANGES.len();
    match trigger {
        fades_control::Trigger::Delta(d) if d.round() != 0.0 => {
            let step = d.round() as i64;
            Some((i64::from(at) + step).rem_euclid(n as i64) as usize)
        }
        fades_control::Trigger::Set(v) => {
            Some(((v.clamp(0.0, 1.0) * (n - 1) as f32).round() as usize).min(n - 1))
        }
        _ => None,
    }
}

/// Turns a fader position into the move it makes: in relative mode, the step
/// from where the fader last was (nothing the first time it is seen).
fn fader_trigger(
    last: &mut Option<f32>,
    trigger: fades_control::Trigger,
    relative: bool,
) -> Option<fades_control::Trigger> {
    use fades_control::Trigger;
    match trigger {
        Trigger::Set(v) => {
            let before = last.replace(v);
            if !relative {
                return Some(trigger);
            }
            // The fader runs 0..1; the tempo fader -1..1 in steps of 1/100.
            before.map(|b| Trigger::Delta((v - b) * 200.0))
        }
        t => Some(t),
    }
}

/// Whether a detached controller fader (0..1), moved from `before` to `now`,
/// reaches the on-screen fader `at` (-1..1) and takes the tempo again.
fn takes_over(before: Option<f32>, now: f32, at: f32) -> bool {
    let now = now * 2.0 - 1.0;
    if (now - at).abs() <= FADER_AT_ZERO {
        return true;
    }
    before.is_some_and(|b| ((b * 2.0 - 1.0) - at).signum() != (now - at).signum())
}

fn relative_tempo_fader(fader: f32, steps: f32, range: f32) -> f32 {
    let lowest = ((fades_engine::MIN_TEMPO - 1.0) as f32) / range;
    let highest = ((fades_engine::MAX_TEMPO - 1.0) as f32) / range;
    (fader + steps / 100.0).clamp(lowest, highest)
}

fn key_adjust(current: f32, trigger: fades_control::Trigger) -> Option<f32> {
    let max = fades_engine::MAX_KEY_ADJUST;
    let semitones = match trigger {
        fades_control::Trigger::Set(v) => (v * 2.0 - 1.0) * max,
        fades_control::Trigger::Delta(d) => current + d,
        _ => return None,
    };
    Some(semitones.clamp(-max, max))
}

/// Status text while decks analyse the track they just loaded.
pub fn analysing_text(decks: &[char]) -> Option<String> {
    let letters = decks
        .iter()
        .map(char::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    match decks.len() {
        0 => None,
        1 => Some(format!("{} {letters}", crate::i18n::tr("Analyzing deck"))),
        _ => Some(format!("{} {letters}", crate::i18n::tr("Analyzing decks"))),
    }
}

#[cfg(test)]
mod tests {
    use super::header::{clock, key_label};
    use super::*;

    #[test]
    fn a_tempo_change_does_not_zoom_the_waveform() {
        let deck = DeckView::new(0);
        let at = |tempo: f64| {
            let state = DeckState {
                position_s: 60.0,
                tempo,
                ..DeckState::default()
            };
            deck.zoom_window(&state, ZoomKind::Deck)
        };
        let (a, b) = (at(1.0), at(1.08));
        assert!(
            ((a.1 - a.0) - (b.1 - b.0)).abs() < 1e-9,
            "same span: {a:?} {b:?}"
        );
        assert_eq!(a, b, "and the same place");
    }

    #[test]
    fn a_zoom_step_scales_the_window_within_the_limits() {
        assert!((zoom_step(4.0, ZOOM_STEP) - 6.0).abs() < 1e-9, "− widens");
        assert!(
            (zoom_step(6.0, 1.0 / ZOOM_STEP) - 4.0).abs() < 1e-9,
            "+ narrows"
        );
        assert!((zoom_step(MAX_ZOOM_S, ZOOM_STEP) - MAX_ZOOM_S).abs() < 1e-9);
        assert!((zoom_step(MIN_ZOOM_S, 1.0 / ZOOM_STEP) - MIN_ZOOM_S).abs() < 1e-9);
        assert!(
            (zoom_step(4.0, f64::NAN) - 4.0).abs() < 1e-9,
            "ignores nonsense"
        );
    }

    #[test]
    fn the_deck_and_the_strip_zoom_their_own_windows() {
        let mut v = DeckView::new(0);
        v.set_zoom(2.0);
        v.set_strip_zoom(16.0);
        assert!((v.zoom_of(ZoomKind::Deck) - 2.0).abs() < 1e-9);
        assert!((v.zoom_of(ZoomKind::Strip) - 16.0).abs() < 1e-9);
        v.set_strip_zoom(f64::INFINITY);
        assert!((v.zoom_of(ZoomKind::Strip) - 16.0).abs() < 1e-9, "kept");
    }

    #[test]
    fn a_performance_deck_without_stem_controls_is_as_tall_as_one_with_no_stems() {
        let mut v = DeckView::new(0);
        v.stems_always = true;
        v.set_perform(Perform::Compact);
        let with = v.perform_height(false, 800.0);
        v.set_stems_hidden(true);
        let without = v.perform_height(false, 800.0);
        assert!(with > without, "{with} is not over {without}");
        v.stems_always = false;
        assert_eq!(v.perform_height(false, 800.0), without);
        v.set_stems_hidden(false);
        assert_eq!(v.perform_height(false, 800.0), without, "no stems, no row");
    }

    #[test]
    fn tempo_lock_holds_the_original_tempo_until_released() {
        use fades_control::Trigger;
        let mut v = DeckView::new(0);
        let mut out = Vec::new();
        v.apply_tempo(Trigger::Set(0.75), false, &mut out);
        v.toggle_tempo_lock(true, &mut out);
        assert!(v.tempo_locked());
        assert_eq!(v.tempo_fader_position(), 0.0);
        out.clear();
        v.apply_tempo(Trigger::Set(0.9), false, &mut out);
        assert!(out.is_empty());
        v.watch_tempo_lock(1.06);
        assert!(v.tempo_locked());
        v.watch_tempo_lock(1.0);
        v.watch_tempo_lock(1.0004);
        assert!(v.tempo_locked(), "within 0.0005");
        v.toggle_tempo_lock(true, &mut out);
        assert!(!v.tempo_locked());
        assert!((v.tempo_fader_position() - 0.8).abs() < 1e-6);
        v.toggle_tempo_lock(true, &mut out);
        v.watch_tempo_lock(1.0);
        v.watch_tempo_lock(1.05);
        assert!(!v.tempo_locked());
    }

    #[test]
    fn with_stems_for_every_track_an_empty_deck_keeps_their_room() {
        let mut v = DeckView::new(0);
        assert!(!v.shape().stems, "nothing loaded, no stems coming");
        v.stems_always = true;
        assert!(v.shape().stems, "the room is kept before any load");
        v.live = true;
        assert!(!v.shape().stems, "a live input has no stems");
        v.live = false;
        v.show_stems = false;
        assert!(!v.shape().stems, "the stems feature is off");
    }

    #[test]
    fn a_deck_back_at_its_own_tempo_waits_for_the_absolute_fader_to_pass_zero() {
        use fades_control::Trigger;
        let mut v = DeckView::new(0);
        let mut out = Vec::new();
        v.apply_tempo(Trigger::Set(0.99), false, &mut out);
        v.watch_own_tempo(1.0 + f64::from(v.tempo_fader * v.tempo_range));
        v.watch_own_tempo(1.0);
        assert_eq!(v.tempo_fader_position(), 0.0, "started alone: 0 %");
        out.clear();
        v.apply_tempo(Trigger::Set(0.995), false, &mut out);
        v.apply_tempo(Trigger::Set(0.7), false, &mut out);
        assert!(out.is_empty(), "the fader has not passed 0 %");
        v.apply_tempo(Trigger::Set(0.45), false, &mut out);
        assert_eq!(out.len(), 1, "passed 0 %: it takes the tempo again");
        assert!((v.tempo_fader_position() + 0.1).abs() < 1e-5);
    }

    #[test]
    fn a_controller_fader_moves_the_tempo_from_where_it_is() {
        use fades_control::Trigger;
        let mut deck = DeckView::new(0);
        let mut out = Vec::new();
        deck.apply_tempo(Trigger::Set(0.5), true, &mut out);
        assert!(out.is_empty(), "first seen: nothing moves");
        deck.apply_tempo(Trigger::Set(0.6), true, &mut out);
        assert!(
            (deck.tempo_fader - 0.2).abs() < 1e-4,
            "{}",
            deck.tempo_fader
        );
        deck.move_tempo_fader_only(Trigger::Set(0.1));
        assert!(
            (deck.tempo_fader - 0.2).abs() < 1e-4,
            "SHIFT: the tempo stays"
        );
        deck.apply_tempo(Trigger::Set(0.15), true, &mut out);
        assert!(
            (deck.tempo_fader - 0.3).abs() < 1e-4,
            "and carries on from there"
        );
        deck.apply_tempo(Trigger::Set(0.75), false, &mut out);
        assert!(
            (deck.tempo_fader - 0.5).abs() < 1e-4,
            "absolute: the position"
        );
    }

    #[test]
    fn a_relative_tempo_fader_goes_past_its_range() {
        let mut v = DeckView::new(0);
        let mut out = Vec::new();
        v.apply_relative_tempo(100.0, &mut out);
        v.apply_relative_tempo(50.0, &mut out);
        match out.last() {
            Some(Command::Deck(0, DeckCommand::SetTempo(t))) => {
                assert!((t - 1.12).abs() < 1e-5, "{t}");
            }
            other => panic!("{other:?}"),
        }
        assert!((relative_tempo_fader(0.0, -1e6, 0.08) - (-0.95 / 0.08)).abs() < 1e-3);
        assert!((relative_tempo_fader(0.0, 1e6, 0.08) - (3.0 / 0.08)).abs() < 1e-3);
        v.apply_tempo(fades_control::Trigger::Delta(1.0), false, &mut out);
        assert!((v.tempo_fader_position() - 1.0).abs() < 1e-6);
        v.toggle_tempo_lock(false, &mut out);
        out.clear();
        v.apply_relative_tempo(10.0, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn tempo_range_steps_wrap_round() {
        use fades_control::Trigger;
        assert_eq!(tempo_range_after(3, Trigger::Delta(1.0)), Some(4));
        assert_eq!(tempo_range_after(13, Trigger::Delta(1.0)), Some(0));
        assert_eq!(tempo_range_after(0, Trigger::Delta(-1.0)), Some(13));
        assert_eq!(tempo_range_after(3, Trigger::Set(1.0)), Some(13));
        assert_eq!(tempo_range_after(3, Trigger::Set(3.0 / 13.0)), Some(3));
        assert_eq!(tempo_range_after(3, Trigger::Press), None);
    }

    #[test]
    fn key_adjust_from_knob_and_encoder() {
        use fades_control::Trigger;
        assert_eq!(key_adjust(0.0, Trigger::Set(1.0)), Some(12.0));
        assert_eq!(key_adjust(0.0, Trigger::Set(0.5)), Some(0.0));
        assert_eq!(key_adjust(0.0, Trigger::Set(0.0)), Some(-12.0));
        assert_eq!(key_adjust(0.3, Trigger::Delta(1.0)), Some(1.3));
        assert_eq!(key_adjust(11.5, Trigger::Delta(2.0)), Some(12.0));
        assert_eq!(key_adjust(0.0, Trigger::Press), None);
    }

    #[test]
    fn key_label_shows_the_shifted_key() {
        let n = KeyNotation::Sharps;
        assert_eq!(key_label(Some("1m"), n, false, 2.0).as_deref(), Some("Am"));
        assert_eq!(key_label(Some("1m"), n, true, 0.0).as_deref(), Some("Am"));
        assert_eq!(
            key_label(Some("1m"), n, true, 2.0).as_deref(),
            Some("Bm +2")
        );
        assert_eq!(
            key_label(Some("1m"), n, true, -1.0).as_deref(),
            Some("G#m -1")
        );
        assert_eq!(
            key_label(Some("1m"), n, true, 0.3).as_deref(),
            Some("+0.30")
        );
        assert_eq!(key_label(None, n, true, 0.0), None);
        assert_eq!(key_label(None, n, true, -2.0).as_deref(), Some("-2.00"));
    }

    #[test]
    fn the_key_box_puts_the_transpose_on_a_second_line() {
        use super::header::key_lines;
        assert_eq!(key_lines("Bm +2"), ("Bm", Some("+2")));
        assert_eq!(key_lines("G#m -1"), ("G#m", Some("-1")));
        assert_eq!(key_lines("2m"), ("2m", None), "no transpose: the key alone");
        assert_eq!(key_lines("+0.30"), ("+0.30", None));
    }

    #[test]
    fn the_key_control_colours_the_key_heard() {
        let am = MusicalKey::parse("1m");
        assert_eq!(header::resulting_key(Some("1m"), false, 2.0), am);
        assert_eq!(
            header::resulting_key(Some("1m"), true, 2.0),
            am.and_then(|k| k.shifted(2.0))
        );
        assert_eq!(header::resulting_key(Some("1m"), true, 0.3), None);
        assert_eq!(header::resulting_key(None, true, 0.0), None);
    }

    #[test]
    fn analysing_text_names_the_decks() {
        assert_eq!(analysing_text(&[]), None);
        assert_eq!(analysing_text(&['B']).as_deref(), Some("Analyzing deck B"));
        assert_eq!(
            analysing_text(&['A', 'C']).as_deref(),
            Some("Analyzing decks A, C")
        );
    }

    #[test]
    fn header_clock() {
        assert_eq!(clock(0.0), "00:00");
        assert_eq!(clock(316.9), "05:16");
        assert_eq!(clock(-3.0), "00:00");
    }

    #[test]
    fn sizes_cycle_and_advanced_shows_the_panel() {
        let mut deck = DeckView::new(0);
        assert_eq!(deck.size(), DeckSize::Full);
        deck.set_size(DeckSize::Advanced);
        assert_eq!(deck.panel, Some(PanelTab::Cue));
        deck.panel = Some(PanelTab::Grid);
        deck.set_size(deck.size().next());
        assert_eq!((deck.size(), deck.panel), (DeckSize::Micro, None));
        deck.set_size(deck.size().next().next());
        assert_eq!(deck.size(), DeckSize::Full, "Micro, Essential, Full");
        deck.set_size(DeckSize::Advanced);
        assert_eq!(deck.panel, Some(PanelTab::Grid), "remembers the tab");
    }

    #[test]
    fn full_and_advanced_are_one_size_in_the_lists() {
        assert!(!DeckSize::ALL.contains(&DeckSize::Advanced));
        assert_eq!(DeckSize::Advanced.picked(), DeckSize::Full);
        assert_eq!(DeckSize::ParallelFullAdvanced.picked(), DeckSize::Full);
        assert_eq!(
            DeckSize::Advanced.pick(DeckSize::Full),
            DeckSize::Advanced,
            "the panel stays open"
        );
        assert_eq!(DeckSize::Full.pick(DeckSize::Full), DeckSize::Full);
        assert_eq!(DeckSize::Advanced.pick(DeckSize::Micro), DeckSize::Micro);
    }

    #[test]
    fn the_position_is_not_a_size() {
        let mut deck = DeckView::new(0);
        deck.set_layout(
            DeckSize::Advanced,
            DeckParts::default().with_position(WaveAbove::Big),
        );
        assert_eq!(deck.size(), DeckSize::Advanced);
        assert_eq!(deck.panel, Some(PanelTab::Cue));
        assert_eq!(deck.own_position(), WaveAbove::Big);
        deck.set_size(DeckSize::Micro);
        assert_eq!(deck.parts().position, WaveAbove::Big, "kept");
        // The User, 2026-12-21: Micro shows it above the decks too.
        assert_eq!(deck.own_position(), WaveAbove::Big, "Micro shows it");
        // An earlier parallel size reads as its size and position.
        deck.set_layout(DeckSize::ParallelSlimAdvanced, DeckParts::default());
        assert_eq!(deck.size(), DeckSize::Advanced);
        assert_eq!(deck.parts().position, WaveAbove::Small);
    }

    #[test]
    fn hold_reports_edges_only() {
        let mut hold = Hold::default();
        assert_eq!(hold.update(false), None);
        assert_eq!(hold.update(true), Some(true));
        assert_eq!(hold.update(true), None);
        assert_eq!(hold.update(false), Some(false));
    }

    #[test]
    fn the_waveforms_draw_the_playhead_the_frame_moved_on() {
        let mut view = DeckView::new(0);
        let start = std::time::Instant::now();
        let state = DeckState {
            loaded: true,
            playing: true,
            tempo: 1.0,
            position_s: 10.0,
            duration_s: 60.0,
            ..DeckState::default()
        };
        view.follow_playhead(&state, start);
        // No new report from the engine 8 ms later: the playhead moves on.
        view.follow_playhead(&state, start + std::time::Duration::from_millis(8));
        let drawn = view.scrolled(&state);
        assert!(
            drawn.position_s > 10.007 && drawn.position_s < 10.009,
            "{drawn:?}"
        );
        assert_eq!(drawn.cue_s, state.cue_s);
        // A report this frame did not follow draws as the engine has it.
        let other = DeckState {
            position_s: 10.5,
            ..state
        };
        assert_eq!(view.scrolled(&other).position_s, 10.5);
    }

    /// A recording is in seconds as they play: whatever its deck's tempo
    /// fader says (an Overbridge deck leading the clock), it shows the time
    /// the master's window shows, so its beats stay under the master's.
    #[test]
    fn a_recording_scales_as_real_time_against_the_master() {
        let mut view = DeckView::new(1);
        view.live_view = Some(Box::new(crate::live_input::LiveView::of_box(44_100)));
        let start = std::time::Instant::now();
        let state = DeckState {
            tempo: 1.05,
            ..DeckState::default()
        };
        for k in 0..500 {
            let now = start + std::time::Duration::from_millis(10 * k);
            view.follow_master(&state, Some(1.05), now);
        }
        let scale = view.wave_scale.get();
        assert!((scale - 1.0 / 1.05).abs() < 1e-9, "{scale}");
    }

    /// The panel's own controls: the panel that sent a command and a fresh
    /// one that reflects it show the same; another deck's commands change
    /// nothing.
    #[test]
    fn a_panel_that_reflects_a_command_shows_what_the_sender_shows() {
        use fades_control::{StemPart, Trigger};
        type Move = fn(&mut DeckView, &mut Vec<Command>);
        let moves: [(&str, Move); 5] = [
            ("tempo", |v, o| v.apply_relative_tempo(30.0, o)),
            ("tempo down", |v, o| {
                v.apply_tempo(Trigger::Delta(-40.0), false, o);
            }),
            ("loop size", |v, o| {
                v.set_loop_beats(2.0);
                o.push(Command::Deck(1, DeckCommand::AutoLoop { beats: 2.0 }));
            }),
            ("stem volume", |v, o| {
                v.apply_stem(2, StemPart::Volume, Trigger::Set(0.3), o);
            }),
            ("stem mute", |v, o| {
                v.apply_stem(1, StemPart::Mute, Trigger::Press, o);
            }),
        ];
        let shown = |v: &DeckView| {
            (
                v.tempo_fader_position(),
                v.loop_beats(),
                format!("{:?}", v.stem_controls),
            )
        };
        for (name, send) in moves {
            let mut sender = DeckView::new(1);
            let mut out = Vec::new();
            send(&mut sender, &mut out);
            assert!(!out.is_empty(), "{name}: something is sent");
            let mut reflecting = DeckView::new(1);
            let mut other = DeckView::new(0);
            for c in &out {
                reflecting.reflect(c);
                other.reflect(c);
            }
            let (fader, beats, stems) = shown(&sender);
            let (r_fader, r_beats, r_stems) = shown(&reflecting);
            assert!((fader - r_fader).abs() < 1e-5, "{name}: {fader} {r_fader}");
            assert!((beats - r_beats).abs() < 1e-12, "{name}");
            assert_eq!(stems, r_stems, "{name}");
            assert_eq!(shown(&other), shown(&DeckView::new(0)), "{name}: deck A");
        }
    }
}
