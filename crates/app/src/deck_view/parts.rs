//! Which parts a deck shows, and the right-click panel that switches them:
//! the rules, without drawing.

use eframe::egui::{Pos2, Rangef, Rect, pos2};
use serde::{Deserialize, Serialize};

use super::readouts::{Readout, Readouts};
use super::{DeckSize, PanelTab, WaveAbove};
use crate::prefs::Settings;
use crate::status::DeckType;
use crate::waveform::WaveMode;

/// The deck's one big view, next to the small whole-track strip: in the
/// deck, or above the decks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BigView {
    /// The zoomed waveform.
    Waveform,
    /// One lane per stem, with its controls; the waveform for a track
    /// without stems.
    #[default]
    StemLanes,
    Off,
}

impl BigView {
    pub const ALL: [Self; 3] = [Self::Waveform, Self::StemLanes, Self::Off];

    pub fn name(self) -> &'static str {
        match self {
            Self::Waveform => "Waveform",
            Self::StemLanes => "Stem lanes",
            Self::Off => "Hidden",
        }
    }

    /// What shows: the lanes need a track with stems (and room, `lanes`);
    /// without them the waveform shows.
    pub fn shown(self, lanes: bool) -> Self {
        match self {
            Self::StemLanes if !lanes => Self::Waveform,
            view => view,
        }
    }

    /// The view of parts saved before there was one: they had a switch for
    /// the waveform and one for the lanes, the lanes over the waveform.
    fn of_switches(waveform: bool, lanes: bool) -> Self {
        match (waveform, lanes) {
            (_, true) => Self::StemLanes,
            (true, false) => Self::Waveform,
            (false, false) => Self::Off,
        }
    }
}

/// The parts the decks show, the same on every deck. A missing field
/// keeps its default, and parts saved with the earlier switches read as
/// before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedParts")]
pub struct DeckParts {
    pub big_view: BigView,
    /// The panel the advanced sizes open under the deck.
    pub panel: PanelTab,
    /// The header's readouts.
    pub readouts: Readouts,
}

impl Default for DeckParts {
    fn default() -> Self {
        Self {
            big_view: BigView::default(),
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
/// always shown, is read and left).
#[derive(Deserialize, Default)]
#[serde(default)]
struct SavedParts {
    big_view: Option<BigView>,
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
    use DeckSize::{
        Advanced, Essential, Full, Micro, ParallelFull, ParallelFullAdvanced, ParallelSlim,
        ParallelSlimAdvanced,
    };
    match (size, on) {
        (Micro | Essential | Full, true) => Advanced,
        (ParallelSlim, true) => ParallelSlimAdvanced,
        (ParallelFull, true) => ParallelFullAdvanced,
        (Advanced, false) => Full,
        (ParallelSlimAdvanced, false) => ParallelSlim,
        (ParallelFullAdvanced, false) => ParallelFull,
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
    BigView,
    /// The big view above the decks, or in the deck.
    Above,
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
            Self::BigView => BigView::ALL.map(Entry::BigView).to_vec(),
            Self::Above => WaveAbove::ALL.map(Entry::Above).to_vec(),
            Self::Waveform => WaveMode::ALL.map(Entry::WaveMode).to_vec(),
            Self::Size => DeckSize::ALL.map(Entry::Size).to_vec(),
            Self::DeckType => DeckType::ALL.map(Entry::DeckType).to_vec(),
            Self::DeckCount => vec![Entry::DeckCount],
        }
    }
}

/// A button of the deck's layout panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// Shows or hides a readout of the header.
    Readout(Readout),
    BigView(BigView),
    Above(WaveAbove),
    WaveMode(WaveMode),
    Size(DeckSize),
    DeckType(DeckType),
    /// Shows or hides decks C and D.
    DeckCount,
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
                Readout::BeatsToEnd => "Beats left",
                Readout::NextCue => "Next cue",
                Readout::Key => "Key",
            },
            Self::BigView(view) => view.name(),
            Self::Above(WaveAbove::Off) => "In deck",
            Self::Above(WaveAbove::Small) => "Small",
            Self::Above(WaveAbove::Big) => "Big",
            Self::WaveMode(mode) => mode.name(),
            Self::Size(size) => size.name(),
            Self::DeckType(deck_type) => deck_type.label(),
            Self::DeckCount => "Decks C and D",
        }
    }

    /// A readout switch leaves the panel open for the next one; any other
    /// entry changes the deck's layout and closes it.
    pub fn keeps_open(self) -> bool {
        matches!(self, Self::Readout(_))
    }
}

/// Whether the panel offers `deck_type` to a deck of type `current`:
/// sample decks only while they are switched on (a deck that is one keeps
/// its entry).
pub fn offers(deck_type: DeckType, current: DeckType, sample_decks: bool) -> bool {
    sample_decks || deck_type != DeckType::Sample || deck_type == current
}

/// A column of the deck's layout panel: its groups, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    /// The big view and where it is.
    BigView,
    Waveform,
    /// The deck's size and type, and how many decks show.
    Deck,
    Readouts,
}

impl Column {
    /// The columns in their usual order, left to right.
    pub const ALL: [Self; 4] = [Self::BigView, Self::Waveform, Self::Deck, Self::Readouts];

    pub fn items(self) -> &'static [Item] {
        match self {
            Self::BigView => &[Item::BigView, Item::Above],
            Self::Waveform => &[Item::Waveform],
            Self::Deck => &[Item::Size, Item::DeckType, Item::DeckCount],
            Self::Readouts => &[Item::Readouts],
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
        Area::Overview => Some(Column::Waveform),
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
    DeckCount(usize),
    DeckType { deck: usize, deck_type: DeckType },
}

impl LayoutEdit {
    /// Applies what the settings hold alone; true when it did. Deck types
    /// are the app's to change.
    pub fn apply_to(self, s: &mut Settings) -> bool {
        match self {
            Self::WaveMode(mode) => s.wave_mode = mode,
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
    fn the_lanes_need_stems_and_show_the_waveform_without() {
        assert_eq!(BigView::StemLanes.shown(true), BigView::StemLanes);
        assert_eq!(BigView::StemLanes.shown(false), BigView::Waveform);
        assert_eq!(BigView::Waveform.shown(true), BigView::Waveform);
        assert_eq!(BigView::Off.shown(true), BigView::Off);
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
                panel: PanelTab::Grid,
                readouts: Readouts::default(),
            }
        );
        let round: DeckParts = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        assert_eq!(round, old);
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
            (ParallelSlim, true, ParallelSlimAdvanced),
            (ParallelFull, true, ParallelFullAdvanced),
            (ParallelSlimAdvanced, false, ParallelSlim),
            (ParallelFullAdvanced, false, ParallelFull),
        ] {
            assert_eq!(with_panel(size, on), want, "{size:?} {on}");
            assert_eq!(with_panel(size, on).advanced(), on, "{size:?} {on}");
        }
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
            Item::Waveform,
            Item::Size,
            Item::DeckType,
            Item::DeckCount,
        ] {
            assert_eq!(items.iter().filter(|&&i| i == item).count(), 1, "{item:?}");
        }
        assert_eq!(focus_column(Area::Header), Some(Column::Readouts));
        assert_eq!(focus_column(Area::BigView), Some(Column::BigView));
        assert_eq!(focus_column(Area::Overview), Some(Column::Waveform));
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
                + BigView::ALL.len()
                + WaveAbove::ALL.len()
                + WaveMode::ALL.len()
                + DeckSize::ALL.len()
                + DeckType::ALL.len()
                + 1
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
        let mut labels: Vec<&str> = entries.iter().map(|e| e.label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), entries.len(), "every label tells its entry");
    }

    #[test]
    fn sample_decks_are_offered_only_while_switched_on() {
        use DeckType::{LiveInput, Sample, Track};
        assert!(offers(Sample, Track, true));
        assert!(!offers(Sample, Track, false));
        assert!(offers(Sample, Sample, false), "a sample deck keeps it");
        assert!(offers(Track, Sample, false));
        assert!(offers(LiveInput, Track, false));
    }

    #[test]
    fn menu_edits_reach_the_settings() {
        let mut s = Settings::default();
        assert!(LayoutEdit::WaveMode(WaveMode::Stems).apply_to(&mut s));
        assert_eq!(s.wave_mode, WaveMode::Stems);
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
