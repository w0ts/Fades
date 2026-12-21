//! Where the decks and the mixer go, worked out before anything is drawn:
//! from the width of the window and what each deck and channel shows, each
//! row's height, each deck's height and waveform, the column widths and
//! each row's mixer layout. Drawing follows the plan; nothing it measures
//! comes back into it, so any change shows in one move on the next frame.

use crate::arrangement::Arrangement;
use crate::deck_view::heights::{self, DeckShape, Kind, Placed};
use crate::mixer_layout::{self, CARD_MARGINS, Channel, Facts, Form, RowMixer};

/// The narrowest a deck column gets.
pub const MIN_DECK: f32 = 300.0;

pub struct Input<'a> {
    /// The width the rows have.
    pub width: f32,
    pub arrangement: &'a Arrangement,
    /// Every deck's shape, by deck.
    pub decks: &'a [DeckShape],
    /// Every channel's, by deck.
    pub channels: [Channel; 4],
    pub facts: Facts,
    /// The last row's mixer has the crossfader under its strips.
    pub crossfader: bool,
    /// The height of each deck's strip above the decks (its big view
    /// there), by deck.
    pub strips: [Option<f32>; 4],
    /// The height the block may take and leave the browser its least
    /// (`f32::INFINITY`: no limit).
    pub room: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Where the row's decks start, from the top of the decks' block.
    pub top: f32,
    /// The left deck's, the mixer's and the right deck's widths: the mixer
    /// as wide as its own strips, the decks taking the rest. The columns
    /// share their 1 px edges.
    pub widths: [f32; 3],
    pub height: f32,
    /// The deck on the left and on the right (none where a live input
    /// left).
    pub decks: [Option<(usize, Placed)>; 2],
    pub mixer: RowMixer,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub rows: Vec<Row>,
    /// The whole block: the rows and the strips above (or between) them.
    pub height: f32,
}

impl Plan {
    /// The widest row's mixer.
    pub fn mixer_width(&self) -> f32 {
        self.rows.iter().map(|r| r.widths[1]).fold(0.0, f32::max)
    }
}

/// A side column's width: half of what the middle leaves, sharing an edge
/// with it, and never narrower than `min`.
pub fn side_width(width: f32, middle: f32, min: f32) -> f32 {
    ((width - middle) / 2.0 + crate::theme::BORDER).max(min)
}

/// A row's mixer is the mini one when its decks are Micro.
fn mini(decks: &[DeckShape], pair: [Option<usize>; 2]) -> bool {
    let mut shown = pair.iter().flatten().peekable();
    shown.peek().is_some() && shown.all(|&d| matches!(decks[d].kind, Kind::Micro { .. }))
}

/// The plan: every row as tall as with one row of decks while the block
/// fits its room, so adding C and D leaves A and B as they are. Only when
/// it does not fit do rows take the shortest waveform of two rows of decks,
/// the last row first: the decks added give way before A and B.
pub fn plan(input: &Input) -> Plan {
    let rows = input.arrangement.decks.len();
    let shortened = if rows > 1 { rows } else { 0 };
    (0..=shortened)
        .map(|n| plan_with(input, &|row| row + n >= rows))
        .reduce(|fits, next| {
            if fits.height <= input.room {
                fits
            } else {
                next
            }
        })
        .expect("one plan at least")
}

/// The plan with the rows for which `compact` holds taking the shortest
/// waveform of two rows of decks.
fn plan_with(input: &Input, compact: &dyn Fn(usize) -> bool) -> Plan {
    let a = input.arrangement;
    let rows = a.decks.len();
    let channels =
        |row: usize| -> Vec<Channel> { a.mixer[row].iter().map(|&d| input.channels[d]).collect() };
    let crossfader = |row: usize| input.crossfader && row + 1 == rows;
    let minis: Vec<bool> = a.decks.iter().map(|&p| mini(input.decks, p)).collect();
    // The grid panel splits as in the narrowest decks the row's mixer can
    // leave, so the decks drawn are never narrower than the plan counts
    // with.
    let splits: Vec<heights::Split> = (0..rows)
        .map(|row| {
            let widest = mixer_layout::widest_row(minis[row], a.mixer[row].len()) + CARD_MARGINS;
            heights::split(side_width(input.width, widest, MIN_DECK))
        })
        .collect();
    let decks = |row: usize, short: bool| {
        a.decks[row]
            .iter()
            .flatten()
            .map(|&d| input.decks[d].least(short, splits[row]))
            .fold(0.0, f32::max)
    };
    // Each row's mixer has the form it has when its decks are the only row
    // (the crossfader under it): a second row of decks makes the rows
    // shorter, never the mixers wider or narrower, so the decks keep their
    // width.
    let forms: Vec<Form> = (0..rows)
        .map(|row| {
            let mixer = mixer_layout::least_height(
                &channels(row),
                input.facts,
                input.crossfader,
                minis[row],
            );
            let alone = (decks(row, false).max(mixer), input.crossfader);
            mixer_layout::pick(&channels(row), input.facts, alone, minis[row])
        })
        .collect();
    let heights: Vec<f32> = (0..rows)
        .map(|row| {
            let mixer = mixer_layout::least_height_in(
                &channels(row),
                input.facts,
                crossfader(row),
                forms[row],
            );
            decks(row, compact(row)).max(mixer)
        })
        .collect();
    let mixers: Vec<RowMixer> = (0..rows)
        .map(|row| {
            let size = (heights[row], crossfader(row));
            mixer_layout::row_mixer_in((&channels(row), input.facts), size, forms[row])
        })
        .collect();
    let border = crate::theme::BORDER;
    let widths = |mixer: &RowMixer| {
        let middle = mixer.width + CARD_MARGINS;
        let left = side_width(input.width, middle, MIN_DECK);
        let right = (input.width - left - middle + 2.0 * border).max(left);
        [left, middle, right]
    };
    // One row: its strips above it. Two rows: A and B's strips under the
    // first row, C and D's above the second, so all sit between the rows.
    // Strips, rows and cards share their 1 px edges.
    let strip = |d: &usize| input.strips[*d].map_or(0.0, |h| h + 2.0 * border - border);
    let mut y = 0.0;
    let mut tops = Vec::new();
    for row in 0..rows {
        let strips: f32 = a.decks[row].iter().flatten().map(strip).sum();
        if row > 0 {
            y -= border;
        }
        if !(rows > 1 && row == 0) {
            y += strips;
        }
        tops.push(y);
        y += heights[row];
        if rows > 1 && row == 0 {
            y += strips;
        }
    }
    let height = y;
    let rows = (0..rows)
        .map(|row| Row {
            top: tops[row],
            widths: widths(&mixers[row]),
            height: heights[row],
            decks: a.decks[row].map(|d| {
                d.map(|d| {
                    (
                        d,
                        input.decks[d].place(heights[row], compact(row), splits[row]),
                    )
                })
            }),
            mixer: mixers[row],
        })
        .collect();
    Plan { rows, height }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrangement::arrange;
    use crate::deck_view::{BigView, DeckSize, PanelTab, WaveAbove};
    use crate::mixer_layout::Layout;

    const FACTS: Facts = Facts {
        fx_units: 2,
        four_band: false,
        stem_column: false,
        external: false,
    };

    fn shape(size: DeckSize) -> DeckShape {
        shaped(size, WaveAbove::Off)
    }

    /// A deck of `size` with the decks' big view at `wave`.
    fn shaped(size: DeckSize, wave: WaveAbove) -> DeckShape {
        DeckShape {
            kind: Kind::of(size, wave, false),
            big_view: BigView::StemLanes,
            stems: false,
            stem_place: crate::deck_view::StemPlace::OnBigView,
            pad_modes: false,
            panel: None,
            confirm_autogrid: false,
        }
    }

    fn planned(decks: &[DeckShape; 4], count: usize, crossfader: bool) -> Plan {
        let arrangement = arrange(count, &[false; 4]);
        plan(&Input {
            width: 1500.0,
            arrangement: &arrangement,
            decks,
            channels: [Channel::default(); 4],
            facts: FACTS,
            crossfader,
            strips: [None; 4],
            room: f32::INFINITY,
        })
    }

    #[test]
    fn decks_and_mixer_fill_each_row_exactly() {
        for size in [DeckSize::Micro, DeckSize::Essential, DeckSize::Full] {
            for panel in [None, Some(PanelTab::Cue), Some(PanelTab::Grid)] {
                for (count, crossfader) in [(2, false), (2, true), (4, false), (4, true)] {
                    let deck = DeckShape {
                        panel,
                        ..shape(size)
                    };
                    let p = planned(&[deck; 4], count, crossfader);
                    for (n, row) in p.rows.iter().enumerate() {
                        let what = format!("{size:?} {panel:?} {count} {crossfader} row {n}");
                        for (_, placed) in row.decks.iter().flatten() {
                            assert_eq!(placed.height, row.height, "{what}");
                        }
                        let channels = [Channel::default(); 2];
                        let strips = row.mixer.strip_height(&channels, FACTS);
                        let card = strips
                            + CARD_MARGINS
                            + if row.mixer.crossfader {
                                mixer_layout::CROSSFADER
                            } else {
                                0.0
                            };
                        assert!(card <= row.height + 0.01, "{what}: {card} > {}", row.height);
                        if row.mixer.fader < mixer_layout::MAX_FADER {
                            assert_eq!(card, row.height, "{what}: the strips reach the bottom");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn closing_a_panel_gives_the_new_height_at_once() {
        let open = DeckShape {
            panel: Some(PanelTab::Move),
            ..shape(DeckSize::Full)
        };
        let closed = shape(DeckSize::Full);
        let before = planned(&[open; 4], 2, true).rows[0].height;
        let after = planned(&[closed; 4], 2, true).rows[0].height;
        assert_eq!(
            before - after,
            heights::GAP + heights::MOVE_PANEL,
            "the row loses the panel, nothing else"
        );
    }

    #[test]
    fn micro_decks_get_the_mini_mixer() {
        let p = planned(&[shape(DeckSize::Micro); 4], 4, true);
        assert!(p.rows.iter().all(|r| r.mixer.layout == Layout::Mini));
        let p = planned(&[shape(DeckSize::Full); 4], 2, true);
        assert_ne!(p.rows[0].mixer.layout, Layout::Mini);
    }

    #[test]
    fn the_columns_share_their_edges_and_fill_the_width() {
        let decks = [
            shape(DeckSize::Micro),
            shape(DeckSize::Micro),
            shape(DeckSize::Full),
            shape(DeckSize::Full),
        ];
        let p = planned(&decks, 4, true);
        for row in &p.rows {
            let widths = row.widths;
            // Each column overlaps the one before by its 1 px edge.
            let right_edge = widths.iter().sum::<f32>() - 2.0 * crate::theme::BORDER;
            assert!((right_edge - 1500.0).abs() < 0.01, "{right_edge}");
            assert!((widths[0] - widths[2]).abs() < 1.0, "centred mixer");
            assert_eq!(
                widths[1],
                row.mixer.width + CARD_MARGINS,
                "no room left in the mixer"
            );
        }
        assert_ne!(p.rows[0].widths, p.rows[1].widths, "each row its own mixer");
    }

    #[test]
    fn adding_c_and_d_keeps_the_columns_of_a_and_b() {
        // The first row with C and D under it: its decks and its mixer keep
        // their widths and their mixer its form; the row only gets shorter.
        use crate::mixer_layout::Levels;
        let sizes = [
            (DeckSize::Micro, WaveAbove::Off),
            (DeckSize::Essential, WaveAbove::Off),
            (DeckSize::Full, WaveAbove::Off),
            (DeckSize::Full, WaveAbove::Small),
            (DeckSize::Full, WaveAbove::Big),
        ];
        let panels = [None, Some(PanelTab::Move), Some(PanelTab::Cue)];
        let stem_knobs = Channel {
            levels: Levels::StemKnobs,
            ..Channel::default()
        };
        for size in sizes {
            for big_view in BigView::ALL {
                for panel in panels {
                    for (stems, pad_modes) in [(false, false), (true, false), (true, true)] {
                        for crossfader in [false, true] {
                            for width in [1100.0, 1500.0, 2576.0] {
                                let deck = DeckShape {
                                    big_view,
                                    stems,
                                    pad_modes,
                                    panel,
                                    ..shaped(size.0, size.1)
                                };
                                let channel = if stems {
                                    stem_knobs
                                } else {
                                    Channel::default()
                                };
                                let planned = |count| {
                                    let arrangement = arrange(count, &[false; 4]);
                                    plan(&Input {
                                        width,
                                        arrangement: &arrangement,
                                        decks: &[deck; 4],
                                        channels: [channel; 4],
                                        facts: FACTS,
                                        crossfader,
                                        strips: [None; 4],
                                        room: f32::INFINITY,
                                    })
                                };
                                let (two, four) = (planned(2), planned(4));
                                let what = format!(
                                    "{size:?} {big_view:?} {panel:?} stems {stems} pads {pad_modes} \
                                     crossfader {crossfader} {width}"
                                );
                                let (a, b) = (&two.rows[0], &four.rows[0]);
                                assert_eq!(a.widths, b.widths, "{what}");
                                assert_eq!(
                                    (a.mixer.layout, a.mixer.side),
                                    (b.mixer.layout, b.mixer.side),
                                    "{what}"
                                );
                                assert!(b.height <= a.height, "{what}");
                                assert_eq!(four.rows[1].widths, b.widths, "{what}: C and D");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_strips_sit_above_one_row_and_between_two() {
        let arrangement = arrange(4, &[false; 4]);
        let decks = [shaped(DeckSize::Full, WaveAbove::Big); 4];
        let input = |arrangement| Input {
            width: 1500.0,
            arrangement,
            decks: &decks,
            channels: [Channel::default(); 4],
            facts: FACTS,
            crossfader: true,
            strips: [Some(91.0), Some(91.0), Some(35.0), None],
            room: f32::INFINITY,
        };
        let p = plan(&input(&arrangement));
        // A's and B's strips under the first row, C's above the second.
        let a_b = 2.0 * (91.0 + 1.0);
        assert_eq!(p.rows[0].top, 0.0);
        assert_eq!(p.rows[1].top, p.rows[0].height - 1.0 + a_b + 35.0 + 1.0);
        assert_eq!(p.height, p.rows[1].top + p.rows[1].height);
        let one = arrange(2, &[false; 4]);
        let p = plan(&input(&one));
        assert_eq!(p.rows[0].top, a_b, "the strips first, the row under them");
        assert_eq!(p.height, a_b + p.rows[0].height);
    }

    /// Full decks with their stem lanes, A and B with `top` open, C and D
    /// with `bottom`, `count` decks in a block of `room`.
    fn lanes(count: usize, (top, bottom): (Option<PanelTab>, Option<PanelTab>), room: f32) -> Plan {
        let deck = |panel| DeckShape {
            stems: true,
            panel,
            ..shape(DeckSize::Full)
        };
        let arrangement = arrange(count, &[false; 4]);
        plan(&Input {
            width: 1728.0,
            arrangement: &arrangement,
            decks: &[deck(top), deck(top), deck(bottom), deck(bottom)],
            channels: [Channel::default(); 4],
            facts: FACTS,
            crossfader: false,
            strips: [None; 4],
            room,
        })
    }

    #[test]
    fn with_room_for_both_rows_c_and_d_leave_a_and_b_as_they_are() {
        // The first row, its decks placed and its mixer, is the same with
        // two decks and with four, whatever C and D show, while the block
        // fits; C and D's row is as tall as A and B's would be alone.
        let panels = [
            None,
            Some(PanelTab::Move),
            Some(PanelTab::Cue),
            Some(PanelTab::Grid),
        ];
        for top in panels {
            let two = lanes(2, (top, None), f32::INFINITY);
            for bottom in panels {
                let what = format!("{top:?} over {bottom:?}");
                let four = lanes(4, (top, bottom), f32::INFINITY);
                assert_eq!(four.rows[0], two.rows[0], "{what}");
                let fitting = lanes(4, (top, bottom), four.height);
                assert_eq!(fitting, four, "{what}: a room that just fits");
                let alone = lanes(2, (bottom, None), f32::INFINITY).rows[0].height;
                assert_eq!(four.rows[1].height, alone, "{what}: C and D");
            }
        }
    }

    #[test]
    fn short_of_room_the_last_row_gives_way_first() {
        let full = lanes(4, (None, Some(PanelTab::Grid)), f32::INFINITY);
        let two = lanes(2, (None, None), f32::INFINITY);
        // A little short: C and D's waveforms get shorter, A and B stay.
        let short = lanes(4, (None, Some(PanelTab::Grid)), full.height - 1.0);
        assert_eq!(short.rows[0], two.rows[0], "A and B as with two decks");
        let [(_, c), _] = short.rows[1].decks.map(|d| d.expect("C and D"));
        assert!(c.compact && c.zoom < full.rows[1].decks[0].expect("C").1.zoom);
        assert!(short.height < full.height);
        // Shorter still than both rows given way: every row gives way.
        let least = lanes(4, (None, Some(PanelTab::Grid)), 0.0);
        let [(_, a), _] = least.rows[0].decks.map(|d| d.expect("A and B"));
        assert!(a.compact && a.zoom == heights::MIN_ZOOM, "{a:?}");
        assert!(least.height < short.height);
        // One row never shortens.
        let alone = lanes(2, (None, None), 0.0);
        assert_eq!(alone, two, "one row keeps its height");
    }
}
