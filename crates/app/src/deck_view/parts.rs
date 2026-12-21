//! Which parts a deck shows, and the right-click panel that switches them:
//! the rules, without drawing.

use eframe::egui::{Pos2, Rangef, Rect, pos2};
use serde::{Deserialize, Serialize};

use super::big_view::{BigView, StemPlace};
use super::readouts::{Readout, Readouts};
use super::{DeckSize, PanelTab, WaveAbove};
use crate::prefs::Settings;
use crate::status::DeckType;
use crate::waveform::{WaveMode, WavePalette};

/// The parts the decks show, the same on every deck. A missing field
/// keeps its default, and parts saved with the earlier switches read as
/// before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedParts")]
pub struct DeckParts {
    pub big_view: BigView,
    /// The two decks of a row in one strip above the decks, interleaved:
    /// the first deck's waveform as a half wave above a line, the second
    /// deck's below; with both decks' stem lanes, a line per stem.
    pub paired_lanes: bool,
    /// Where the stems' controls go; none in parts saved before they had
    /// a place of their own ([`Self::stem_place`]).
    pub stem_controls: Option<StemPlace>,
    /// Where the big view is, whatever the deck's size: in the deck, or
    /// above the decks small or big (`big_view::position_shows`).
    pub position: WaveAbove,
    /// The strip above the decks last picked, small or big: where the Big
    /// View position action takes the big view out of the deck.
    pub above_size: WaveAbove,
    /// The panel the advanced sizes open under the deck.
    pub panel: PanelTab,
    /// The header's readouts.
    pub readouts: Readouts,
}

impl Default for DeckParts {
    fn default() -> Self {
        Self {
            big_view: BigView::default(),
            paired_lanes: true,
            stem_controls: None,
            position: WaveAbove::Big,
            above_size: WaveAbove::Big,
            panel: PanelTab::Cue,
            readouts: Readouts::default(),
        }
    }
}

/// The first deck of `deck`'s row (A for A and B, C for C and D): the two
/// decks of a row share one layout.
pub fn row_lead(deck: usize) -> usize {
    deck - deck % 2
}

/// Per-deck values with each row's second deck taking its first deck's,
/// as the decks of a row share their layout (settings saved when every
/// deck had its own read so).
pub fn by_row<T: Copy, const N: usize>(per_deck: [T; N]) -> [T; N] {
    std::array::from_fn(|d| per_deck[row_lead(d)])
}

/// The parts as saved, by this version or an earlier one (`close_up` and
/// `stem_lanes` were two switches before `big_view`; `loop_controls`, now
/// always shown, is read and left). Parts saved before `position` had it
/// in the size (`big_view::split` reads it from there). A part that was
/// not saved yet keeps the look it had then: the big view in the deck, the
/// two decks apart.
#[derive(Deserialize, Default)]
#[serde(default)]
struct SavedParts {
    big_view: Option<BigView>,
    paired_lanes: Option<bool>,
    stem_controls: Option<StemPlace>,
    position: Option<WaveAbove>,
    above_size: Option<WaveAbove>,
    close_up: Option<bool>,
    stem_lanes: Option<bool>,
    panel: Option<PanelTab>,
    readouts: Option<Readouts>,
}

impl From<SavedParts> for DeckParts {
    fn from(saved: SavedParts) -> Self {
        let d = Self::default();
        let earlier = (saved.close_up.is_some() || saved.stem_lanes.is_some()).then(|| {
            BigView::of_switches(
                saved.close_up.unwrap_or(true),
                saved.stem_lanes.unwrap_or(true),
            )
        });
        Self {
            big_view: saved.big_view.or(earlier).unwrap_or(d.big_view),
            paired_lanes: saved.paired_lanes.unwrap_or(false),
            stem_controls: saved.stem_controls.or(d.stem_controls),
            position: saved.position.unwrap_or(WaveAbove::Off),
            above_size: saved
                .above_size
                .filter(|&w| w != WaveAbove::Off)
                .unwrap_or(d.above_size),
            panel: saved.panel.unwrap_or(d.panel),
            readouts: saved.readouts.unwrap_or(d.readouts),
        }
    }
}

impl DeckParts {
    /// These parts with another big view.
    #[must_use]
    pub fn with_big_view(self, big_view: BigView) -> Self {
        Self { big_view, ..self }
    }

    /// These parts with the big view at `position`; a strip above the
    /// decks is also the one the Big View position action brings back.
    #[must_use]
    pub fn with_position(self, position: WaveAbove) -> Self {
        Self {
            position,
            above_size: match position {
                WaveAbove::Off => self.above_size,
                above => above,
            },
            ..self
        }
    }

    /// These parts with the two decks interleaved, or not.
    #[must_use]
    pub fn with_paired_lanes(self, paired_lanes: bool) -> Self {
        Self {
            paired_lanes,
            ..self
        }
    }

    /// These parts with the stems' controls in another place.
    #[must_use]
    pub fn with_stem_place(self, place: StemPlace) -> Self {
        Self {
            stem_controls: Some(place),
            ..self
        }
    }

    /// Where the stems' controls go for a deck whose big view is at
    /// `wave`: the place picked, or where they went before there was one.
    pub fn stem_place(self, wave: WaveAbove) -> StemPlace {
        self.stem_controls
            .unwrap_or_else(|| StemPlace::of_position(wave))
    }

    /// These parts with a readout of the header shown or hidden.
    #[must_use]
    pub fn with_readout(self, readout: Readout, on: bool) -> Self {
        Self {
            readouts: self.readouts.with(readout, on),
            ..self
        }
    }
}

/// The size that shows (or not) the panel under the deck, closest to
/// `size`: the advanced sizes have it.
pub fn with_panel(size: DeckSize, on: bool) -> DeckSize {
    match (size.base(), on) {
        (DeckSize::Micro | DeckSize::Essential | DeckSize::Full, true) => DeckSize::Advanced,
        (DeckSize::Advanced, false) => DeckSize::Full,
        (size, _) => size,
    }
}

/// Where on a deck the right-click was: the panel opens with that area's
/// own column under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Area {
    /// Anywhere else on the deck.
    Deck,
    Header,
    /// The big view: the waveform or the stem lanes, in the deck or above.
    BigView,
    Overview,
    Transport,
}

/// A group of the deck's layout panel, under its own caption. The panels
/// under the deck are not in it: the deck's MOVE / CUE / GRID tabs pick
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    /// The header's readouts, each switched on or off.
    Readouts,
    /// The big view's look: each waveform mode, or the stem lanes.
    BigView,
    /// The big view above the decks, in the deck, or hidden.
    Above,
    /// Where the stems' controls go.
    StemControls,
    /// The track overview's own waveform mode.
    Overview,
    /// The waveforms' palette: a few, and Custom.
    Palette,
    /// The waveform modes alone, for the Track Editor's look panel.
    Waveform,
    Size,
    DeckType,
    DeckCount,
}

impl Item {
    /// The group's caption.
    pub fn caption(self) -> &'static str {
        match self {
            Self::Readouts => "Readouts",
            Self::BigView => "Big view",
            Self::Above => "Position",
            Self::StemControls => "Stem controls",
            Self::Overview => "Overview",
            Self::Palette => "Palette",
            Self::Waveform => "Waveform colours",
            Self::Size => "Deck size",
            Self::DeckType => "Deck type",
            Self::DeckCount => "Decks",
        }
    }

    /// The group's buttons, top to bottom.
    pub fn entries(self) -> Vec<Entry> {
        match self {
            Self::Readouts => Readout::ALL.map(Entry::Readout).to_vec(),
            // The waveform's looks, then the lanes: a switch of their own
            // over them (a track without stems shows the look picked);
            // hiding the big view is a position, with the others.
            Self::BigView => WaveMode::ALL
                .map(Entry::WaveMode)
                .into_iter()
                .chain([Entry::BigView(BigView::StemLanes), Entry::PairedLanes])
                .collect(),
            Self::Above => WaveAbove::ALL
                .map(Entry::Above)
                .into_iter()
                .chain([Entry::BigView(BigView::Off)])
                .collect(),
            Self::StemControls => StemPlace::ALL.map(Entry::StemPlace).to_vec(),
            Self::Overview => WaveMode::ALL.map(Entry::Overview).to_vec(),
            Self::Palette => WavePalette::ALL.map(Entry::Palette).to_vec(),
            Self::Waveform => WaveMode::ALL.map(Entry::WaveMode).to_vec(),
            Self::Size => DeckSize::ALL.map(Entry::Size).to_vec(),
            Self::DeckType => DeckType::ALL.map(Entry::DeckType).to_vec(),
            Self::DeckCount => vec![Entry::DeckCount, Entry::OpenInLibrary],
        }
    }
}

/// A button of the deck's layout panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// Shows or hides a readout of the header.
    Readout(Readout),
    /// The stem lanes as the big view's look, or the big view hidden.
    BigView(BigView),
    /// The two decks of a row interleaved in one strip, or each in its
    /// own.
    PairedLanes,
    Above(WaveAbove),
    StemPlace(StemPlace),
    /// The big view's waveform in this mode.
    WaveMode(WaveMode),
    /// The track overview in this mode.
    Overview(WaveMode),
    /// The waveforms in this palette; Custom also opens its editor.
    Palette(WavePalette),
    Size(DeckSize),
    DeckType(DeckType),
    /// Shows or hides decks C and D.
    DeckCount,
    /// Shows the deck's track in the library's list.
    OpenInLibrary,
}

impl Entry {
    /// The button's short text.
    pub fn label(self) -> &'static str {
        match self {
            Self::Readout(readout) => match readout {
                Readout::Tempo => "Tempo",
                Readout::Pitch => "Pitch %",
                Readout::TrackBpm => "Track BPM",
                Readout::TimeLeft => "Time left",
                Readout::TimeElapsed => "Elapsed",
                Readout::NextCue => "Next cue",
            },
            Self::BigView(view) => view.name(),
            Self::PairedLanes => "Interleave the two decks",
            Self::Above(WaveAbove::Off) => "In deck",
            Self::Above(WaveAbove::Small) => "Small",
            Self::Above(WaveAbove::Big) => "Big",
            Self::StemPlace(place) => place.name(),
            Self::WaveMode(mode) | Self::Overview(mode) => mode.name(),
            Self::Palette(palette) => palette.name(),
            Self::Size(size) => size.name(),
            Self::DeckType(deck_type) => deck_type.label(),
            Self::DeckCount => "Decks C and D",
            Self::OpenInLibrary => "Open in library",
        }
    }

    /// A readout switch leaves the panel open for the next one; any other
    /// entry changes the deck's layout and closes it.
    pub fn keeps_open(self) -> bool {
        matches!(self, Self::Readout(_))
    }

    /// An entry set apart from the ones above it in its group: the lanes'
    /// switch under the waveform's looks.
    pub fn set_apart(self) -> bool {
        self == Self::BigView(BigView::StemLanes)
    }
}

/// Whether the panel offers `deck_type` to a deck of type `current`, with
/// `(sample decks, DVS, a DN2 plugged in)` what is on: a type only while
/// it is (a deck that is of the type keeps its entry).
pub fn offers(deck_type: DeckType, current: DeckType, on: (bool, bool, bool)) -> bool {
    let (sample_decks, timecode, dn2) = on;
    let allowed = match deck_type {
        DeckType::Sample => sample_decks,
        DeckType::Timecode => timecode,
        DeckType::Overbridge => dn2,
        DeckType::Track | DeckType::LiveInput => true,
    };
    allowed || deck_type == current
}

/// A column of the deck's layout panel: its groups, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    /// The big view's look and where it is.
    BigView,
    /// The overview's look and the waveforms' palette.
    Overview,
    /// The deck's size, where the stems' controls go, the deck's type,
    /// and how many decks show.
    Deck,
    Readouts,
}

impl Column {
    /// The columns in their usual order, left to right.
    pub const ALL: [Self; 4] = [Self::BigView, Self::Overview, Self::Deck, Self::Readouts];

    pub fn items(self) -> &'static [Item] {
        match self {
            Self::BigView => &[Item::BigView, Item::Above],
            Self::Overview => &[Item::Overview, Item::Palette],
            Self::Deck => &[Item::Size, Item::StemControls, Item::DeckType],
            // The deck count under the readouts: the deck column is full
            // with the four deck types.
            Self::Readouts => &[Item::Readouts, Item::DeckCount],
        }
    }
}

/// The column the panel puts under the pointer for a right-click on
/// `area`; none for the deck at large, where the panel opens at the
/// pointer. The columns keep their order wherever the click was.
pub fn focus_column(area: Area) -> Option<Column> {
    match area {
        Area::Deck | Area::Transport => None,
        Area::Header => Some(Column::Readouts),
        Area::BigView => Some(Column::BigView),
        Area::Overview => Some(Column::Overview),
    }
}

/// Where a panel `width` wide opens for a right-click at `pointer`: with
/// `column` (its span from the panel's left edge) centred under the
/// pointer, and the whole panel inside `window`, so the column comes as
/// close to the pointer as the window lets. The point is the panel's
/// top-left corner when it opens downwards; up or down is the menu's own
/// rule.
pub fn panel_anchor(pointer: Pos2, column: Rangef, width: f32, window: Rect) -> Pos2 {
    let left = (pointer.x - column.center())
        .min(window.right() - width)
        .max(window.left());
    pos2(left, pointer.y)
}

/// A change the menu asks for that is not the deck's own: the app applies
/// it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LayoutEdit {
    WaveMode(WaveMode),
    OverviewMode(WaveMode),
    Palette(WavePalette),
    DeckCount(usize),
    DeckType { deck: usize, deck_type: DeckType },
}

impl LayoutEdit {
    /// Applies what the settings hold alone; true when it did. Deck types
    /// are the app's to change.
    pub fn apply_to(self, s: &mut Settings) -> bool {
        match self {
            Self::WaveMode(mode) => s.wave_mode = mode,
            Self::OverviewMode(mode) => s.overview_wave_mode = mode,
            Self::Palette(palette) => s.wave_palette = palette,
            Self::DeckCount(count @ (2 | 4)) => s.deck_count = count,
            Self::DeckCount(_) | Self::DeckType { .. } => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_decks_start_interleaved_in_the_big_strip_with_their_stem_lanes() {
        let start = DeckParts::default();
        assert_eq!(start.big_view, BigView::StemLanes);
        assert!(start.paired_lanes);
        assert_eq!(start.position, WaveAbove::Big);
    }

    #[test]
    fn interleaving_is_saved_and_off_in_earlier_parts() {
        for paired in [true, false] {
            let parts = DeckParts::default().with_paired_lanes(paired);
            let saved = serde_json::to_string(&parts).unwrap();
            assert_eq!(serde_json::from_str::<DeckParts>(&saved).unwrap(), parts);
        }
        let earlier: DeckParts = serde_json::from_str(r#"{"big_view":"StemLanes"}"#).unwrap();
        assert!(!earlier.paired_lanes);
    }

    #[test]
    fn another_big_view_keeps_the_rest() {
        let parts = DeckParts::default();
        let waveform = parts.with_big_view(BigView::Waveform);
        assert_eq!(
            waveform,
            DeckParts {
                big_view: BigView::Waveform,
                ..parts
            }
        );
    }

    #[test]
    fn the_big_view_s_looks_end_with_the_lanes_switch_set_apart() {
        let mut looks: Vec<Entry> = WaveMode::ALL.map(Entry::WaveMode).to_vec();
        looks.extend([Entry::BigView(BigView::StemLanes), Entry::PairedLanes]);
        assert_eq!(
            Item::BigView.entries(),
            looks,
            "the lanes after the looks, then their pairs"
        );
        let apart: Vec<Entry> = Item::BigView
            .entries()
            .into_iter()
            .filter(|e| e.set_apart())
            .collect();
        assert_eq!(apart, [Entry::BigView(BigView::StemLanes)]);
        assert_eq!(
            Item::Overview.entries(),
            WaveMode::ALL.map(Entry::Overview),
            "every look but the lanes"
        );
        assert_eq!(
            Item::Above.entries(),
            [
                Entry::Above(WaveAbove::Off),
                Entry::Above(WaveAbove::Small),
                Entry::Above(WaveAbove::Big),
                Entry::BigView(BigView::Off),
            ]
        );
    }

    #[test]
    fn parts_saved_by_earlier_versions_read_as_they_showed() {
        let read = |json: &str| serde_json::from_str::<DeckParts>(json).unwrap().big_view;
        // Both switches on: the lanes showed over the waveform.
        assert_eq!(
            read(r#"{"close_up": true, "stem_lanes": true}"#),
            BigView::StemLanes
        );
        assert_eq!(
            read(r#"{"close_up": false, "stem_lanes": true}"#),
            BigView::StemLanes
        );
        assert_eq!(
            read(r#"{"close_up": true, "stem_lanes": false}"#),
            BigView::Waveform
        );
        assert_eq!(
            read(r#"{"close_up": false, "stem_lanes": false}"#),
            BigView::Off
        );
        assert_eq!(read(r#"{"close_up": false}"#), BigView::StemLanes);
        assert_eq!(read(r#"{"stem_lanes": false}"#), BigView::Waveform);
        assert_eq!(read("{}"), BigView::default());
        assert_eq!(
            read(r#"{"big_view": "Off", "close_up": true, "stem_lanes": true}"#),
            BigView::Off,
            "the new field wins"
        );
        let old: DeckParts = serde_json::from_str(
            r#"{"close_up": true, "overview": false, "stem_lanes": false,
                "loop_controls": true, "hotcue_pads": true, "panel": "Grid"}"#,
        )
        .unwrap();
        assert_eq!(
            old,
            DeckParts {
                big_view: BigView::Waveform,
                paired_lanes: false,
                stem_controls: None,
                position: WaveAbove::Off,
                above_size: WaveAbove::Big,
                panel: PanelTab::Grid,
                readouts: Readouts::default(),
            }
        );
        let round: DeckParts = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        assert_eq!(round, old);
    }

    #[test]
    fn the_stem_controls_go_where_they_went_until_a_place_is_picked() {
        let read = |json: &str| serde_json::from_str::<DeckParts>(json).unwrap();
        let old = read("{}");
        assert_eq!(old.stem_controls, None);
        assert_eq!(old.stem_place(WaveAbove::Off), StemPlace::OnBigView);
        assert_eq!(old.stem_place(WaveAbove::Big), StemPlace::InDeck);
        let picked = read(r#"{"stem_controls": "OnBigView"}"#);
        assert_eq!(picked.stem_place(WaveAbove::Big), StemPlace::OnBigView);
        let parts = DeckParts::default().with_stem_place(StemPlace::InDeck);
        assert_eq!(parts.stem_place(WaveAbove::Off), StemPlace::InDeck);
        let round: DeckParts =
            serde_json::from_str(&serde_json::to_string(&parts).unwrap()).unwrap();
        assert_eq!(round, parts);
        assert_eq!(
            Item::StemControls.entries(),
            [
                Entry::StemPlace(StemPlace::OnBigView),
                Entry::StemPlace(StemPlace::InDeck)
            ]
        );
        assert_eq!(
            Column::Overview.items(),
            [Item::Overview, Item::Palette],
            "the overview's looks and the palettes"
        );
        assert_eq!(
            Column::Deck.items(),
            [Item::Size, Item::StemControls, Item::DeckType],
            "under the deck sizes"
        );
        assert_eq!(
            Column::Readouts.items(),
            [Item::Readouts, Item::DeckCount],
            "the deck count under the readouts"
        );
    }

    #[test]
    fn the_decks_of_a_row_share_the_first_one_s_layout() {
        use DeckSize::*;
        assert_eq!([0, 1, 2, 3].map(row_lead), [0, 0, 2, 2]);
        assert_eq!(
            by_row([Advanced, Micro, Full, Essential]),
            [Advanced, Advanced, Full, Full]
        );
    }

    #[test]
    fn the_panel_comes_with_the_nearest_advanced_size() {
        use DeckSize::*;
        for (size, on, want) in [
            (Full, true, Advanced),
            (Essential, true, Advanced),
            (Micro, true, Advanced),
            (Advanced, true, Advanced),
            (Advanced, false, Full),
            (Full, false, Full),
            (Micro, false, Micro),
        ] {
            assert_eq!(with_panel(size, on), want, "{size:?} {on}");
            assert_eq!(with_panel(size, on).advanced(), on, "{size:?} {on}");
        }
    }

    #[test]
    fn the_position_is_saved_with_the_parts_and_remembers_the_strip() {
        let read = |json: &str| serde_json::from_str::<DeckParts>(json).unwrap();
        let old = read("{}");
        assert_eq!(
            (old.position, old.above_size),
            (WaveAbove::Off, WaveAbove::Big)
        );
        let small = DeckParts::default().with_position(WaveAbove::Small);
        assert_eq!(
            (small.position, small.above_size),
            (WaveAbove::Small, WaveAbove::Small)
        );
        let back = small.with_position(WaveAbove::Off);
        assert_eq!(
            back.above_size,
            WaveAbove::Small,
            "in the deck keeps the strip"
        );
        assert_eq!(read(&serde_json::to_string(&back).unwrap()), back);
        assert_eq!(
            read(r#"{"above_size":"Off"}"#).above_size,
            WaveAbove::Big,
            "a strip is small or big"
        );
    }

    #[test]
    fn every_group_shows_once_and_each_area_has_its_column() {
        let items: Vec<Item> = Column::ALL
            .iter()
            .flat_map(|c| c.items())
            .copied()
            .collect();
        for item in [
            Item::Readouts,
            Item::BigView,
            Item::Above,
            Item::StemControls,
            Item::Overview,
            Item::Size,
            Item::DeckType,
            Item::DeckCount,
        ] {
            assert_eq!(items.iter().filter(|&&i| i == item).count(), 1, "{item:?}");
        }
        assert!(!items.contains(&Item::Waveform), "the Track Editor's");
        assert_eq!(focus_column(Area::Header), Some(Column::Readouts));
        assert_eq!(focus_column(Area::BigView), Some(Column::BigView));
        assert_eq!(focus_column(Area::Overview), Some(Column::Overview));
        assert_eq!(focus_column(Area::Deck), None);
        assert_eq!(
            focus_column(Area::Transport),
            None,
            "the loop sizes always show: no switch"
        );
    }

    /// A 400 wide panel whose third column spans 200 to 300.
    const WIDTH: f32 = 400.0;
    fn third() -> Rangef {
        Rangef::new(200.0, 300.0)
    }
    fn window() -> Rect {
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 800.0))
    }

    #[test]
    fn the_area_s_column_opens_under_the_pointer() {
        let at = panel_anchor(pos2(600.0, 300.0), third(), WIDTH, window());
        assert_eq!(at, pos2(350.0, 300.0), "the column's centre at the pointer");
        let first = Rangef::new(0.0, 100.0);
        assert_eq!(
            panel_anchor(pos2(600.0, 300.0), first, WIDTH, window()).x,
            550.0
        );
    }

    #[test]
    fn the_panel_stays_in_the_window_at_its_edges() {
        let left = panel_anchor(pos2(100.0, 50.0), third(), WIDTH, window());
        assert_eq!(left, pos2(0.0, 50.0), "against the left edge");
        let right = panel_anchor(pos2(1150.0, 50.0), Rangef::new(0.0, 100.0), WIDTH, window());
        assert_eq!(right, pos2(800.0, 50.0), "against the right edge");
        let offset = Rect::from_min_max(pos2(100.0, 0.0), pos2(1200.0, 800.0));
        assert_eq!(
            panel_anchor(pos2(120.0, 0.0), third(), WIDTH, offset).x,
            100.0
        );
        let narrow = Rect::from_min_max(pos2(0.0, 0.0), pos2(300.0, 800.0));
        assert_eq!(
            panel_anchor(pos2(250.0, 0.0), third(), WIDTH, narrow).x,
            0.0,
            "wider than the window: from its left edge"
        );
    }

    #[test]
    fn the_panel_lists_every_choice_and_only_readouts_keep_it_open() {
        let entries: Vec<Entry> = Column::ALL
            .iter()
            .flat_map(|c| c.items())
            .flat_map(|i| i.entries())
            .collect();
        assert_eq!(
            entries.len(),
            Readout::ALL.len()
                + WaveMode::ALL.len() + 2 // the big view's looks, the lanes and interleaving too
                + WaveAbove::ALL.len() + 1 // the positions, hidden too
                + StemPlace::ALL.len()
                + WaveMode::ALL.len() // the overview's looks
                + WavePalette::ALL.len() // the palettes, Custom too
                + DeckSize::ALL.len()
                + DeckType::ALL.len()
                + 2 // decks C and D, the track in the library
        );
        assert!(
            !entries.contains(&Entry::Size(DeckSize::Advanced)),
            "Full and Advanced are one size"
        );
        for entry in &entries {
            assert!(!entry.label().is_empty(), "{entry:?}");
            assert_eq!(
                entry.keeps_open(),
                matches!(entry, Entry::Readout(_)),
                "{entry:?}"
            );
        }
        for item in Column::ALL.iter().flat_map(|c| c.items()) {
            let entries = item.entries();
            let mut labels: Vec<&str> = entries.iter().map(|e| e.label()).collect();
            labels.sort_unstable();
            labels.dedup();
            assert_eq!(labels.len(), entries.len(), "{item:?}: each label its own");
        }
    }

    #[test]
    fn sample_decks_are_offered_only_while_switched_on() {
        use DeckType::{LiveInput, Sample, Track};
        assert!(offers(Sample, Track, (true, true, false)));
        assert!(!offers(Sample, Track, (false, true, false)));
        assert!(
            offers(Sample, Sample, (false, true, false)),
            "a sample deck keeps it"
        );
        assert!(offers(Track, Sample, (false, false, false)));
        assert!(offers(LiveInput, Track, (false, false, false)));
    }

    #[test]
    fn dvs_is_offered_only_while_its_feature_is_on() {
        use DeckType::{Timecode, Track};
        assert!(offers(Timecode, Track, (true, true, false)));
        assert!(!offers(Timecode, Track, (true, false, false)));
        assert!(
            offers(Timecode, Timecode, (true, false, false)),
            "a DVS deck keeps it"
        );
        assert!(offers(Track, Timecode, (true, false, false)));
    }

    #[test]
    fn menu_edits_reach_the_settings() {
        let mut s = Settings::default();
        assert!(LayoutEdit::WaveMode(WaveMode::Stems).apply_to(&mut s));
        assert_eq!(s.wave_mode, WaveMode::Stems);
        assert!(LayoutEdit::OverviewMode(WaveMode::Spectrogram).apply_to(&mut s));
        assert_eq!(
            (s.wave_mode, s.overview_wave_mode),
            (WaveMode::Stems, WaveMode::Spectrogram),
            "each its own"
        );
        assert!(LayoutEdit::Palette(WavePalette::Fire).apply_to(&mut s));
        assert_eq!(s.wave_palette, WavePalette::Fire);
        assert_eq!(
            s.wave_custom,
            Settings::default().wave_custom,
            "kept as they are"
        );
        assert!(LayoutEdit::DeckCount(4).apply_to(&mut s));
        assert_eq!(s.deck_count, 4);
        assert!(!LayoutEdit::DeckCount(3).apply_to(&mut s), "2 or 4 decks");
        assert_eq!(s.deck_count, 4);
        let deck_type = LayoutEdit::DeckType {
            deck: 1,
            deck_type: DeckType::Sample,
        };
        assert!(!deck_type.apply_to(&mut s), "the app changes deck types");
    }
}
