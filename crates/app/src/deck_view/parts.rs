//! Which parts a deck shows, and the right-click panel that switches them:
//! the rules, without drawing.

use eframe::egui::{Pos2, Rangef, Rect, pos2};
use serde::{Deserialize, Serialize};

use super::big_view::BigWave;
use super::readouts::{Readout, Readouts};
use super::{DeckSize, PanelTab};
use crate::prefs::Settings;
use crate::status::DeckType;
use crate::waveform::{WaveMode, WavePalette};

/// The parts the decks show, the same on every deck. A missing field
/// keeps its default, and parts saved with the earlier switches read as
/// before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedParts")]
pub struct DeckParts {
    /// The big waveform: hidden, in the deck, or above the decks.
    pub big_wave: BigWave,
    /// The strip above the decks last picked, per deck or interleaved: what
    /// comes back from the deck or from hidden.
    pub last_above: BigWave,
    /// The panel the advanced sizes open under the deck.
    pub panel: PanelTab,
    /// The header's readouts.
    pub readouts: Readouts,
}

impl Default for DeckParts {
    fn default() -> Self {
        Self {
            big_wave: BigWave::Interleaved,
            last_above: BigWave::Interleaved,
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

/// The parts as saved, by this version or an earlier one: before
/// `big_wave`, its look (`big_view`, and before that the two switches
/// `close_up` and `stem_lanes`), its place (`position`) and the
/// interleaving (`paired_lanes`) were apart. Parts saved before `position`
/// had it in the size (`big_view::split` reads it from there). A part that
/// was not saved yet keeps the look it had then: the big waveform in the
/// deck, the two decks apart.
#[derive(Deserialize, Default)]
#[serde(default)]
struct SavedParts {
    big_wave: Option<BigWave>,
    last_above: Option<BigWave>,
    big_view: Option<SavedView>,
    paired_lanes: Option<bool>,
    position: Option<SavedPosition>,
    close_up: Option<bool>,
    stem_lanes: Option<bool>,
    panel: Option<PanelTab>,
    readouts: Option<Readouts>,
}

/// The big view's look as saved before `big_wave`.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
enum SavedView {
    Waveform,
    StemLanes,
    Off,
}

/// The big view's place as saved before `big_wave`.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
enum SavedPosition {
    Off,
    Small,
    Big,
}

impl SavedParts {
    /// Whether the big waveform was hidden: by its look, or, before it had
    /// one, with both its switches off.
    fn hidden(&self) -> bool {
        self.big_view.map_or(
            self.close_up == Some(false) && self.stem_lanes == Some(false),
            |view| view == SavedView::Off,
        )
    }
}

impl From<SavedParts> for DeckParts {
    fn from(saved: SavedParts) -> Self {
        let d = Self::default();
        let above = if saved.paired_lanes == Some(true) {
            BigWave::Interleaved
        } else {
            BigWave::Above
        };
        let earlier = match saved.position {
            _ if saved.hidden() => BigWave::Off,
            None | Some(SavedPosition::Off) => BigWave::InDeck,
            Some(SavedPosition::Small | SavedPosition::Big) => above,
        };
        Self {
            big_wave: saved.big_wave.unwrap_or(earlier),
            last_above: saved.last_above.filter(|w| w.above()).unwrap_or(above),
            panel: saved.panel.unwrap_or(d.panel),
            readouts: saved.readouts.unwrap_or(d.readouts),
        }
    }
}

impl DeckParts {
    /// These parts with another big waveform; one above the decks is also
    /// the one that comes back.
    #[must_use]
    pub fn with_big_wave(self, big_wave: BigWave) -> Self {
        Self {
            big_wave,
            last_above: if big_wave.above() {
                big_wave
            } else {
                self.last_above
            },
            ..self
        }
    }

    /// The Big View position action: above the decks goes in the deck; in
    /// the deck or hidden goes above, as last picked.
    #[must_use]
    pub fn with_position_toggled(self) -> Self {
        self.with_big_wave(if self.big_wave.above() {
            BigWave::InDeck
        } else {
            self.last_above
        })
    }

    /// The interleave action: interleaved, or a strip per deck.
    #[must_use]
    pub fn with_interleaved_toggled(self) -> Self {
        self.with_big_wave(if self.big_wave == BigWave::Interleaved {
            BigWave::Above
        } else {
            BigWave::Interleaved
        })
    }

    /// These parts with the big waveform showing: as it was last above the
    /// decks when it is hidden.
    #[must_use]
    pub fn with_big_wave_shown(self) -> Self {
        match self.big_wave {
            BigWave::Off => self.with_big_wave(self.last_above),
            _ => self,
        }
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
    /// The big waveform's look, each waveform mode.
    BigView,
    /// The big waveform hidden, in the deck, or above the decks.
    Position,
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
            Self::Position => "Position",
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
            Self::BigView | Self::Waveform => WaveMode::ALL.map(Entry::WaveMode).to_vec(),
            Self::Position => BigWave::ALL.map(Entry::BigWave).to_vec(),
            Self::Overview => WaveMode::ALL.map(Entry::Overview).to_vec(),
            Self::Palette => WavePalette::ALL.map(Entry::Palette).to_vec(),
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
    /// Whether the big waveform shows, and where.
    BigWave(BigWave),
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
            Self::BigWave(wave) => wave.name(),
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
    /// The deck's size and its type.
    Deck,
    Readouts,
}

impl Column {
    /// The columns in their usual order, left to right.
    pub const ALL: [Self; 4] = [Self::BigView, Self::Overview, Self::Deck, Self::Readouts];

    pub fn items(self) -> &'static [Item] {
        match self {
            Self::BigView => &[Item::BigView, Item::Position],
            Self::Overview => &[Item::Overview, Item::Palette],
            Self::Deck => &[Item::Size, Item::DeckType],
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
    fn the_decks_start_interleaved() {
        assert_eq!(DeckParts::default().big_wave, BigWave::Interleaved);
    }

    fn read(json: &str) -> DeckParts {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn the_big_waveform_is_saved_and_changes_nothing_else() {
        for wave in BigWave::ALL {
            let parts = DeckParts::default().with_big_wave(wave);
            assert_eq!(read(&serde_json::to_string(&parts).unwrap()), parts);
            let back = DeckParts {
                big_wave: BigWave::Interleaved,
                last_above: BigWave::Interleaved,
                ..parts
            };
            assert_eq!(back, DeckParts::default(), "{wave:?}");
        }
    }

    #[test]
    fn the_menu_has_the_looks_and_one_choice_of_place() {
        let looks = WaveMode::ALL.map(Entry::WaveMode);
        assert_eq!(Item::BigView.entries(), looks);
        assert_eq!(Item::Overview.entries(), WaveMode::ALL.map(Entry::Overview));
        let places = Item::Position.entries();
        let labels: Vec<&str> = places.iter().map(|e| e.label()).collect();
        assert_eq!(
            labels,
            [
                "Off",
                "In deck",
                "Above, stems",
                "Above, whole",
                "Interleaved"
            ]
        );
        assert_eq!(Column::BigView.items(), [Item::BigView, Item::Position]);
        assert_eq!(Column::Deck.items(), [Item::Size, Item::DeckType]);
    }

    #[test]
    fn the_position_action_goes_in_and_out_as_last_picked() {
        for above in [BigWave::Above, BigWave::AboveWhole, BigWave::Interleaved] {
            let out = DeckParts::default().with_big_wave(above);
            let back = out.with_position_toggled();
            assert_eq!(back.big_wave, BigWave::InDeck);
            assert_eq!(back.with_position_toggled(), out, "{above:?}: out again");
            let hidden = back.with_big_wave(BigWave::Off);
            assert_eq!(
                hidden.with_position_toggled(),
                out,
                "{above:?}: from hidden"
            );
            assert_eq!(hidden.with_big_wave_shown(), out, "{above:?}: shown");
            assert_eq!(back.with_big_wave_shown(), back, "shows already");
        }
    }

    #[test]
    fn the_interleave_action_switches_to_a_strip_per_deck_and_back() {
        for (from, to) in [
            (BigWave::Interleaved, BigWave::Above),
            (BigWave::Above, BigWave::Interleaved),
            (BigWave::AboveWhole, BigWave::Interleaved),
            (BigWave::InDeck, BigWave::Interleaved),
            (BigWave::Off, BigWave::Interleaved),
        ] {
            let parts = DeckParts::default().with_big_wave(from);
            assert_eq!(parts.with_interleaved_toggled().big_wave, to, "{from:?}");
        }
    }

    #[test]
    fn parts_saved_by_earlier_versions_read_as_the_nearest_choice() {
        use BigWave::{Above, InDeck, Interleaved, Off};
        for (json, wave, last_above) in [
            ("{}", InDeck, Above),
            // The first two switches: hidden only with both off.
            (r#"{"close_up": true, "stem_lanes": true}"#, InDeck, Above),
            (r#"{"close_up": false, "stem_lanes": true}"#, InDeck, Above),
            (r#"{"close_up": false, "stem_lanes": false}"#, Off, Above),
            (r#"{"close_up": false}"#, InDeck, Above),
            // Then a look, a place and the interleaving.
            (
                r#"{"big_view": "Waveform", "position": "Off"}"#,
                InDeck,
                Above,
            ),
            (
                r#"{"big_view": "StemLanes", "position": "Big"}"#,
                Above,
                Above,
            ),
            (
                r#"{"big_view": "Waveform", "position": "Small"}"#,
                Above,
                Above,
            ),
            (
                r#"{"big_view": "StemLanes", "position": "Big", "paired_lanes": true}"#,
                Interleaved,
                Interleaved,
            ),
            (
                r#"{"position": "Off", "paired_lanes": true}"#,
                InDeck,
                Interleaved,
            ),
            (
                r#"{"big_view": "Off", "position": "Big", "close_up": true}"#,
                Off,
                Above,
            ),
            (
                r#"{"position": "Small", "above_size": "Small", "stem_controls": "InDeck"}"#,
                Above,
                Above,
            ),
            // The new field wins.
            (r#"{"big_wave": "Off", "position": "Big"}"#, Off, Above),
            (
                r#"{"big_wave": "InDeck", "last_above": "Off"}"#,
                InDeck,
                Above,
            ),
        ] {
            let parts = read(json);
            assert_eq!(
                (parts.big_wave, parts.last_above),
                (wave, last_above),
                "{json}"
            );
        }
        let old = read(
            r#"{"close_up": true, "overview": false, "stem_lanes": false,
                "loop_controls": true, "hotcue_pads": true, "panel": "Grid"}"#,
        );
        assert_eq!(old.panel, PanelTab::Grid);
        assert_eq!(read(&serde_json::to_string(&old).unwrap()), old);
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
    fn every_group_shows_once_and_each_area_has_its_column() {
        let items: Vec<Item> = Column::ALL
            .iter()
            .flat_map(|c| c.items())
            .copied()
            .collect();
        for item in [
            Item::Readouts,
            Item::BigView,
            Item::Position,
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
                + WaveMode::ALL.len() // the big waveform's looks
                + BigWave::ALL.len()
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
