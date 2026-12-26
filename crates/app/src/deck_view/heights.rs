//! A deck's height, part by part, known before it is drawn. Each part of
//! the deck draws in a band of its own height (`DeckView::band`), so the
//! sum here is the deck's height on the first frame after any change.

use super::{BigView, BigWave, DeckSize, PanelTab, stem_row, strip};

/// The card's margins and border, top and bottom.
pub const CARD: f32 = crate::theme::CARD_CHROME;
/// Between two parts of the deck.
pub const GAP: f32 = 6.0;
/// The shortest big waveform in the deck, with two rows of decks and with
/// one.
pub const MIN_ZOOM: f32 = 40.0;
pub const MIN_ZOOM_ONE_ROW: f32 = 83.0;

/// The shortest big waveform in a deck, `compact` with two rows of decks.
pub fn min_zoom(compact: bool) -> f32 {
    if compact { MIN_ZOOM } else { MIN_ZOOM_ONE_ROW }
}
/// Under the big waveform in the deck.
pub const UNDER_ZOOM: f32 = 2.0;

/// The header, as tall as its cover, and the one-line header of the small
/// sizes.
pub const HEADER: f32 = super::COVER;
pub const HEADER_SMALL: f32 = 29.0;
/// Under the header with the cover: less than between the other parts, for
/// the whole-track strip.
pub const UNDER_HEADER: f32 = 4.0;
/// SYNC, MASTER, the phase meter and the bend buttons.
pub const CONTROL_ROW: f32 = if cfg!(target_os = "ios") { 38.0 } else { 26.0 };
/// The whole-track strip with the key control.
pub const OVERVIEW_ROW: f32 = if cfg!(target_os = "ios") { 48.0 } else { 40.0 };
/// How much taller the whole-track strip is in a deck with the cover.
pub const OVERVIEW_MORE: f32 = 7.0;

/// The whole-track strip's row, in a `small` deck or one with the cover.
pub fn overview_row(small: bool) -> f32 {
    OVERVIEW_ROW + if small { 0.0 } else { OVERVIEW_MORE }
}

/// PLAY, CUE and the loop controls.
pub const TRANSPORT: f32 = if cfg!(target_os = "ios") { 46.0 } else { 32.0 };
/// The hotcue pads and the panel tabs.
pub const HOTCUE_ROW: f32 = if cfg!(target_os = "ios") { 38.0 } else { 24.0 };
/// The controller's pad modes and its pads.
pub const PAD_MODES: f32 = 51.0;
pub const MOVE_PANEL: f32 = if cfg!(target_os = "ios") { 38.0 } else { 24.5 };
pub const CUE_PANEL: f32 = if cfg!(target_os = "ios") { 38.0 } else { 24.5 };
/// The cue panel on two rows: the cue's fields, then its buttons.
pub const CUE_TWO_ROWS: f32 = 2.0 * CUE_PANEL + GAP;
/// The cue panel's fields and buttons on one row.
pub const CUE_ONE_ROW: f32 = 626.0;
/// One row of the grid panel; the question before an autogrid.
pub const GRID_ROW: f32 = if cfg!(target_os = "ios") { 38.0 } else { 24.0 };
pub const CONFIRM_ROW: f32 = if cfg!(target_os = "ios") { 38.0 } else { 24.0 };
/// The grid panel's tempo controls and tools on one row.
pub const GRID_ONE_ROW: f32 = 734.0;
/// A sample deck's set row and its slots.
pub const SAMPLE_VIEW: f32 = 394.0;
/// Between the parts of a performance deck, and the height of its sync row.
pub const PERFORM_GAP: f32 = 3.0;
pub const PERFORM_CONTROL: f32 = 24.0;
/// The header line of a compact performance deck, with its sync row in it.
pub const PERFORM_HEADER: f32 = 26.0;

/// The gap between the parts of a performance deck: tighter when four share
/// the screen.
pub fn perform_gap(full: bool) -> f32 {
    if full {
        PERFORM_GAP
    } else {
        PERFORM_GAP_COMPACT
    }
}
const PERFORM_GAP_COMPACT: f32 = 1.0;
/// The pad row of a compact performance deck: nobody taps those pads.
pub const PERFORM_PADS: f32 = 24.0;
/// The margins of a compact performance deck's card (top, bottom): tight,
/// four decks share the screen.
pub const PERFORM_MARGIN: (i8, i8) = (4, 3);
/// Its card's margins and border, top and bottom.
pub const PERFORM_CARD: f32 =
    (PERFORM_MARGIN.0 + PERFORM_MARGIN.1) as f32 + 2.0 * crate::theme::BORDER;
/// The whole-track strip of a performance deck: the strip itself, without
/// the touch room its place in the deck screen leaves; taller with the full
/// header than in the compact deck.
pub fn perform_overview(full: bool) -> f32 {
    if full { 45.0 } else { 40.0 }
}

/// The performance deck of the compact hub: the header (the full one, or
/// the one line), the sync row, the stems' controls when it has `stems`
/// (their height, else 0), the whole-track strip and the pads; no
/// transport and no big view.
pub fn perform(full: bool, stems: f32) -> f32 {
    let gap = perform_gap(full);
    let chrome = if full { CARD } else { PERFORM_CARD };
    // The compact deck has the sync row on its header's line: no band for it.
    let (header, parts) = if full {
        (HEADER, 3.0 * gap + PERFORM_CONTROL)
    } else {
        (PERFORM_HEADER, 2.0 * gap)
    };
    let stems = if stems > 0.0 { stems + gap } else { 0.0 };
    let pads = if full { HOTCUE_ROW } else { PERFORM_PADS };
    chrome + header + parts + perform_overview(full) + pads + stems
}
/// The tempo fader's column on the deck's right, with its gap.
pub const TEMPO_SIDE: f32 = super::TEMPO_COLUMN + GAP;

/// What decides a deck's height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckShape {
    pub kind: Kind,
    /// The big waveform the parts ask for.
    pub big_wave: BigWave,
    /// The loaded track has stems, or they will come for it, and the stems
    /// feature is on.
    pub stems: bool,
    /// What the strip above the decks has room for, when the deck has one.
    pub strip: strip::Room,
    /// A controller shows its pad modes on this deck.
    pub pad_modes: bool,
    pub panel: Option<PanelTab>,
    /// The grid panel asks before an autogrid.
    pub confirm_autogrid: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The header, the stems' controls when they have no other place, and
    /// the whole-track strip; the big view only in the strip `above` the
    /// decks (no room for it in the card).
    Micro { above: bool },
    /// The header and the sample slots.
    Sample,
    /// The header (`small` for Essential) and the deck's body, the big view
    /// in it or in the strip `above` the decks.
    Standard { small: bool, above: bool },
}

impl Kind {
    /// The kind of a deck of `size` with the decks' big waveform at
    /// `wave`. Every size shows it in the strip above the decks; a
    /// Micro deck has none in the deck (the User, 2026-12-21).
    pub fn of(size: DeckSize, wave: BigWave, sample: bool) -> Self {
        if sample {
            return Self::Sample;
        }
        match size.base() {
            DeckSize::Micro => Self::Micro {
                above: wave.above(),
            },
            size => Self::Standard {
                small: size == DeckSize::Essential,
                above: wave.above(),
            },
        }
    }

    /// Whether the deck's big view is in the strip above the decks.
    pub fn above(self) -> bool {
        match self {
            Self::Micro { above } | Self::Standard { above, .. } => above,
            Self::Sample => false,
        }
    }
}

/// The panels that go on two rows in a narrow deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Split {
    pub grid: bool,
    pub cue: bool,
    /// The stems' controls go two by two.
    pub stems: bool,
}

/// How a deck is placed in its row, from the plan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// The deck's height, card included.
    pub height: f32,
    /// The big waveform's height in the deck (0 when it shows none).
    pub zoom: f32,
    /// The panels on two rows.
    pub split: Split,
    /// The deck takes the shortest waveform of two rows of decks: the
    /// block of rows would not fit its room otherwise (`layout_plan`).
    pub compact: bool,
}

impl DeckShape {
    /// The big view in the deck: none in the sizes that have it above the
    /// decks; the lanes need stems. The same with one row of decks and two:
    /// with two the lanes only get shorter, they never move under the
    /// waveform.
    pub fn big_in_deck(self) -> BigView {
        match self.kind {
            Kind::Standard { above: false, .. } => self.big_wave.shown(self.stems),
            _ => BigView::Off,
        }
    }

    /// The big view in the strip above the decks: the lanes need stems.
    pub fn big_above(self) -> BigView {
        if self.kind.above() {
            self.big_wave.shown(self.stems)
        } else {
            BigView::Off
        }
    }

    /// Whether the stems' controls stand in a column at the left of the
    /// lanes in the deck, with one row of decks and two alike.
    pub fn stem_column(self) -> bool {
        self.big_in_deck() == BigView::StemLanes
    }

    /// Whether the stems' controls stand on the strip above the decks, each
    /// in front of its lane: when the strip is tall enough for them.
    pub fn stem_on_strip(self) -> bool {
        self.big_above() == BigView::StemLanes && self.strip == strip::Room::Controls
    }

    /// Whether the stems' controls get a row of their own in the deck: the
    /// track has stems and they are on neither the deck's lanes nor the
    /// strip's (the big waveform hidden, interleaved, or in a short strip).
    /// Every size has it, Micro too (the User, 2026-12-25).
    pub fn stem_controls(self) -> bool {
        self.kind != Kind::Sample && self.stems && !self.stem_column() && !self.stem_on_strip()
    }

    /// The room in the deck for the stems' controls: their row, or in the
    /// deck's lanes, the part of them that stands for that row; none when
    /// they are on the strip.
    pub fn stem_room(self, split: Split) -> f32 {
        if self.stem_controls() || self.stem_column() {
            GAP + stem_row::controls_height(split.stems)
        } else {
            0.0
        }
    }

    /// Whether the deck has a big view that stretches to its height: the
    /// waveform, or the lanes in its place.
    pub fn stretches(self) -> bool {
        self.big_in_deck() != BigView::Off
    }

    /// The card's contents without the stretching waveform, from the
    /// first part's top to the last part's bottom: the same with one row
    /// of decks and two.
    pub fn chrome(self, split: Split) -> f32 {
        let header = |small| if small { HEADER_SMALL } else { HEADER };
        match self.kind {
            Kind::Micro { .. } => header(true) + self.stem_room(split) + GAP + OVERVIEW_ROW,
            Kind::Sample => header(true) + GAP + SAMPLE_VIEW,
            Kind::Standard { small, .. } => {
                // Every part sits GAP under the one above it, the first one
                // closer to the header with the cover.
                let under = if small { GAP } else { UNDER_HEADER };
                let mut height = header(small) + under + CONTROL_ROW;
                // The waveform, or the lanes in its place, stretch: only
                // their margin. With stems the big view takes the stem
                // controls' room too, for their column.
                if self.stretches() {
                    height += GAP + UNDER_ZOOM;
                }
                height += self.stem_room(split);
                height += GAP + overview_row(small) + GAP + TRANSPORT;
                height += GAP + HOTCUE_ROW;
                if self.pad_modes {
                    height += GAP + PAD_MODES;
                }
                if let Some(tab) = self.panel {
                    height += GAP + self.panel_height(tab, split);
                }
                height
            }
        }
    }

    /// The panel under the deck.
    pub fn panel_height(self, tab: PanelTab, split: Split) -> f32 {
        match tab {
            PanelTab::Move => MOVE_PANEL,
            PanelTab::Cue if split.cue => CUE_TWO_ROWS,
            PanelTab::Cue => CUE_PANEL,
            PanelTab::Grid => {
                let rows = if split.grid { 2.0 } else { 1.0 };
                let confirm = if self.confirm_autogrid {
                    GAP + CONFIRM_ROW
                } else {
                    0.0
                };
                rows * GRID_ROW + (rows - 1.0) * GAP + confirm
            }
        }
    }

    /// The least height of the deck, card included: its parts and the
    /// shortest big waveform.
    pub fn least(self, compact: bool, split: Split) -> f32 {
        let zoom = if self.stretches() {
            min_zoom(compact)
        } else {
            0.0
        };
        CARD + self.chrome(split) + zoom
    }

    /// The deck placed `height` tall: the waveform takes what the parts
    /// leave.
    pub fn place(self, height: f32, compact: bool, split: Split) -> Placed {
        let zoom = if self.stretches() {
            (height - CARD - self.chrome(split)).max(min_zoom(compact))
        } else {
            0.0
        };
        Placed {
            height,
            zoom,
            split,
            compact,
        }
    }
}

/// The big view in the deck with the stems' controls in a column at its
/// left (the lanes, or the waveform): where the big waveform (`zoom` tall)
/// and a row of the stems' controls under it would be.
pub fn lanes_band(zoom: f32, split: Split) -> f32 {
    zoom + UNDER_ZOOM + GAP + stem_row::controls_height(split.stems)
}

/// A Micro deck's whole-track strip and play button in a card whose
/// inside is `inner` tall: they take what the header and the room of the
/// stems' controls (`stems`, 0 without) leave.
pub fn micro_strip(inner: f32, stems: f32) -> f32 {
    (inner - HEADER_SMALL - stems - GAP).max(OVERVIEW_ROW)
}

/// The panels that need two rows in a deck `width` wide.
pub fn split(width: f32) -> Split {
    let body = body_width(width);
    Split {
        grid: body < GRID_ONE_ROW,
        cue: body < CUE_ONE_ROW,
        stems: stem_row::controls_two_rows(body),
    }
}

/// The width left of the tempo fader in a deck `width` wide.
pub fn body_width(width: f32) -> f32 {
    (width - CARD - TEMPO_SIDE).max(120.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [DeckSize; 4] = [
        DeckSize::Micro,
        DeckSize::Essential,
        DeckSize::Full,
        DeckSize::Advanced,
    ];

    /// A deck of `size` with the big waveform `wave`, with `stems` or not.
    fn shape(size: DeckSize, wave: BigWave, stems: bool) -> DeckShape {
        DeckShape {
            kind: Kind::of(size, wave, false),
            big_wave: wave,
            stems,
            ..full()
        }
    }

    fn full() -> DeckShape {
        DeckShape {
            kind: Kind::of(DeckSize::Full, BigWave::InDeck, false),
            big_wave: BigWave::InDeck,
            stems: false,
            strip: strip::Room::Controls,
            pad_modes: false,
            panel: None,
            confirm_autogrid: false,
        }
    }

    #[test]
    fn a_panel_adds_its_height_and_a_gap() {
        let deck = full();
        for tab in [PanelTab::Move, PanelTab::Cue, PanelTab::Grid] {
            let open = DeckShape {
                panel: Some(tab),
                ..deck
            };
            assert_eq!(
                open.chrome(Split::default()) - deck.chrome(Split::default()),
                GAP + deck.panel_height(tab, Split::default()),
                "{tab:?}"
            );
        }
        let grid = DeckShape {
            panel: Some(PanelTab::Grid),
            ..deck
        };
        assert_eq!(
            grid.chrome(Split {
                grid: true,
                ..Split::default()
            }) - grid.chrome(Split::default()),
            GAP + GRID_ROW
        );
    }

    #[test]
    fn the_waveform_takes_what_the_parts_leave() {
        let deck = full();
        let least = deck.least(false, Split::default());
        assert_eq!(
            deck.place(least, false, Split::default()).zoom,
            MIN_ZOOM_ONE_ROW
        );
        let two_rows = deck.least(true, Split::default());
        assert_eq!(deck.place(two_rows, true, Split::default()).zoom, MIN_ZOOM);
        assert_eq!(
            deck.place(least + 50.0, false, Split::default()).zoom,
            MIN_ZOOM_ONE_ROW + 50.0
        );
        let micro = shape(DeckSize::Micro, BigWave::InDeck, false);
        assert_eq!(micro.place(300.0, false, Split::default()).zoom, 0.0);
        assert_eq!(
            micro.least(false, Split::default()),
            CARD + micro.chrome(Split::default())
        );
        let least = micro.least(false, Split::default()) - CARD;
        assert_eq!(micro_strip(least, 0.0), OVERVIEW_ROW);
        assert_eq!(
            micro_strip(least + 30.0, 0.0),
            OVERVIEW_ROW + 30.0,
            "a taller row"
        );
        let stems = shape(DeckSize::Micro, BigWave::Interleaved, true);
        let least = stems.least(false, Split::default()) - CARD;
        let room = stems.stem_room(Split::default());
        assert!(room > 0.0, "a row for the stems' controls");
        assert_eq!(micro_strip(least, room), OVERVIEW_ROW);
    }

    #[test]
    fn the_strip_of_a_deck_with_the_cover_takes_the_room_under_the_header() {
        // As tall as with a header of 63 and the usual gap and strip.
        let before = 63.0 + GAP + OVERVIEW_ROW;
        assert_eq!(HEADER + UNDER_HEADER + overview_row(false), before);
        assert_eq!(overview_row(true), OVERVIEW_ROW);
        assert!(perform_overview(true) > perform_overview(false));
    }

    #[test]
    fn the_lanes_need_stems() {
        let lanes = shape(DeckSize::Full, BigWave::InDeck, true);
        assert_eq!(lanes.big_in_deck(), BigView::StemLanes);
        assert_eq!(full().big_in_deck(), BigView::Waveform, "no stems");
        assert!(lanes.stretches(), "the lanes take the waveform's place");
        let above = shape(DeckSize::Full, BigWave::Above, true);
        assert_eq!(above.big_in_deck(), BigView::Off);
        assert_eq!(above.big_above(), BigView::StemLanes);
        let interleaved = shape(DeckSize::Full, BigWave::Interleaved, true);
        assert_eq!(interleaved.big_above(), BigView::Waveform, "whole waves");
        assert!(
            Kind::of(DeckSize::Micro, BigWave::InDeck, true) == Kind::Sample,
            "a sample deck is a sample deck at any size"
        );
    }

    #[test]
    fn the_pad_modes_show_with_one_row_of_decks_and_two() {
        let pads = DeckShape {
            pad_modes: true,
            ..full()
        };
        assert_eq!(
            pads.chrome(Split::default()) - full().chrome(Split::default()),
            GAP + PAD_MODES
        );
        // With two rows the deck keeps them: only its waveform is shorter.
        let one_row = pads.place(500.0, false, Split::default());
        let two_rows = pads.place(500.0, true, Split::default());
        assert_eq!(one_row.zoom, two_rows.zoom);
        assert_eq!(
            pads.least(false, Split::default()) - pads.least(true, Split::default()),
            MIN_ZOOM_ONE_ROW - MIN_ZOOM
        );
    }

    #[test]
    fn a_narrow_deck_splits_the_grid_panel() {
        assert_eq!(
            split(300.0),
            Split {
                grid: true,
                cue: true,
                stems: true,
            }
        );
        assert_eq!(split(2000.0), Split::default());
    }

    const ONE_ROW: Split = Split {
        grid: false,
        cue: false,
        stems: false,
    };
    const TWO_ROWS: Split = Split {
        stems: true,
        ..ONE_ROW
    };

    /// The User, 2026-12-25: with stems, always in one place; on the big
    /// waveform when it is split by stem and they fit, else in the deck.
    #[test]
    fn the_stem_controls_have_one_place_in_every_size_and_view() {
        for size in SIZES {
            for wave in BigWave::ALL {
                for room in [strip::Room::Waves, strip::Room::Controls] {
                    let deck = |stems| DeckShape {
                        strip: room,
                        ..shape(size, wave, stems)
                    };
                    let places =
                        |d: DeckShape| [d.stem_column(), d.stem_on_strip(), d.stem_controls()];
                    let what = format!("{size:?} {wave:?} {room:?}");
                    assert_eq!(places(deck(false)), [false; 3], "{what}: no stems");
                    let column = wave == BigWave::InDeck && size != DeckSize::Micro;
                    let on_strip = wave == BigWave::Above && room == strip::Room::Controls;
                    assert_eq!(
                        places(deck(true)),
                        [column, on_strip, !column && !on_strip],
                        "{what}"
                    );
                    for split in [ONE_ROW, TWO_ROWS] {
                        let more = deck(true).chrome(split) - deck(false).chrome(split);
                        let row = GAP + stem_row::controls_height(split.stems);
                        let want = if on_strip { 0.0 } else { row };
                        assert!((more - want).abs() < 1e-3, "{what}: {more}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_deck_keeps_its_parts_with_two_rows_of_decks() {
        // Adding C and D only makes the stretching view shorter: the parts
        // around it, the stem lanes, the stem controls' row and the pad
        // modes stay.
        let panels = [None, Some(PanelTab::Move), Some(PanelTab::Cue)];
        let cases = [false, true]
            .into_iter()
            .flat_map(|stems| panels.map(|panel| (stems, panel)));
        for size in SIZES {
            for wave in BigWave::ALL {
                for (stems, panel) in cases.clone() {
                    for (split, pad_modes) in [(Split::default(), false), (split(300.0), true)] {
                        let deck = DeckShape {
                            pad_modes,
                            panel,
                            ..shape(size, wave, stems)
                        };
                        let what = format!("{size:?} {wave:?} stems {stems} {panel:?}");
                        let shorter = if deck.stretches() {
                            MIN_ZOOM_ONE_ROW - MIN_ZOOM
                        } else {
                            0.0
                        };
                        assert_eq!(
                            deck.least(false, split) - deck.least(true, split),
                            shorter,
                            "{what}"
                        );
                        let tall = deck.least(false, split) + 50.0;
                        assert_eq!(
                            deck.place(tall, true, split).zoom,
                            deck.place(tall, false, split).zoom,
                            "{what}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_lanes_controls_fit_the_shortest_deck_of_two_rows() {
        for split in [Split::default(), split(300.0)] {
            let lane = stem_row::lane_in(lanes_band(MIN_ZOOM, split));
            assert!(
                lane >= crate::widgets::DOT,
                "a lane {lane} px tall holds its buttons"
            );
        }
    }

    #[test]
    fn the_lanes_fill_the_waveform_and_the_controls_row() {
        let lanes = shape(DeckSize::Full, BigWave::InDeck, true);
        for split in [Split::default(), split(300.0)] {
            let placed = lanes.place(700.0, false, split);
            assert_eq!(
                lanes_band(placed.zoom, split),
                placed.zoom + UNDER_ZOOM + lanes.stem_room(split),
                "the lanes fill the waveform's band and the controls' row"
            );
        }
    }
}
