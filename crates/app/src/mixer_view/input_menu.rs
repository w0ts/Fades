//! A deck's input picker: the button showing the inputs the deck reads,
//! with their meter, and the list it opens, each entry with a small meter
//! of that device input's level now, so the input with signal is easy to
//! find. In a live input deck's panel and in a DVS deck's panel, on the
//! deck's input routing setting.

use eframe::egui::{self, Ui};
use fades_engine::input_meter::InputMeters;

use crate::i18n::tr;
use crate::toolkit::Button;
use crate::widgets::mini_meter;

/// The meters' height in the list, and how far inside the button its meter
/// sits.
const ENTRY_METER: f32 = 12.0;
const BUTTON_METER_INSET: f32 = 4.0;

/// An input picked in a list: the routing (`None`: no input).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Picked(pub Option<(u16, u16)>);

/// A live input deck's input picker, in the deck's panel: the inputs
/// feeding it, with their meter; a click lists the stereo pairs, then the
/// single inputs. The choice picked, if any.
pub(crate) fn input_picker(
    ui: &mut Ui,
    routing: Option<(u16, u16)>,
    inputs: u16,
    peaks: &[f32],
    size: egui::Vec2,
) -> Option<Picked> {
    let hover = tr("The audio input this deck plays (click to change)");
    picker(ui, routing, &input_choices(inputs), peaks, (size, hover))
}

/// A DVS deck's input pair picker, in the deck's DVS panel: the same
/// button with its meter and the same list as a live input deck's, the
/// stereo pairs only, on the same setting. True when a pair was picked.
pub(crate) fn pair_picker(
    ui: &mut Ui,
    routing: &mut Option<(u16, u16)>,
    inputs: u16,
    peaks: &[f32],
    size: egui::Vec2,
) -> bool {
    let hover = tr("DVS: the input pair the turntable is connected to (click to change)");
    let picked = picker(ui, *routing, &pair_choices(inputs), peaks, (size, hover));
    if let Some(Picked(choice)) = picked {
        *routing = choice;
    }
    picked.is_some()
}

/// The button showing `routing` with its meter, `size` big, and the list
/// of `choices` it opens. The choice clicked.
fn picker(
    ui: &mut Ui,
    routing: Option<(u16, u16)>,
    choices: &[Option<(u16, u16)>],
    peaks: &[f32],
    (size, hover): (egui::Vec2, &str),
) -> Option<Picked> {
    let button = ui
        .add(
            Button::new(&input_label(routing))
                .lit(routing.is_some())
                .size(size),
        )
        .on_hover_text(hover);
    button_meter(ui, &button, routing, peaks);
    input_list(&button, routing, choices, peaks).map(|n| Picked(choices[n]))
}

/// The meter of the inputs `routing` plays, inside `button` on its left.
fn button_meter(ui: &Ui, button: &egui::Response, routing: Option<(u16, u16)>, peaks: &[f32]) {
    let (levels, n) = levels(routing, peaks);
    if n > 0 {
        let r = button.rect.shrink(BUTTON_METER_INSET);
        let rect = egui::Rect::from_min_size(r.min, egui::vec2(mini_meter::width(n), r.height()));
        mini_meter::paint(
            ui.painter(),
            rect,
            &levels[..n],
            &crate::theme::get(ui.ctx()),
        );
    }
}

/// The list `button` opens: each of `choices` with its meter (a live
/// input deck's and a DVS deck's input). The place in `choices` of the one
/// clicked.
fn input_list(
    button: &egui::Response,
    routing: Option<(u16, u16)>,
    choices: &[Option<(u16, u16)>],
    peaks: &[f32],
) -> Option<usize> {
    let mut picked = None;
    egui::Popup::menu(button).show(|ui| {
        ui.ctx().request_repaint();
        for (n, &choice) in choices.iter().enumerate() {
            if separator_before(choices, n) {
                ui.separator();
            }
            if entry(ui, routing, choice, peaks) {
                picked = Some(n);
                ui.close();
            }
        }
    });
    picked
}

/// One entry of the input list: its meter, then the choice. True when
/// clicked.
fn entry(
    ui: &mut Ui,
    routing: Option<(u16, u16)>,
    choice: Option<(u16, u16)>,
    peaks: &[f32],
) -> bool {
    ui.horizontal(|ui| {
        let (levels, n) = levels(choice, peaks);
        // Two bars' room on every entry, so the names line up.
        let room = mini_meter::width(2);
        let meter = mini_meter::mini_meter(ui, &levels[..n], ENTRY_METER);
        ui.add_space(room - meter.rect.width());
        crate::widgets::choice(ui, routing == choice, input_label(choice)).clicked()
    })
    .inner
}

/// What a timecode deck can read: none, then the stereo pairs (a record's
/// code needs both channels).
fn pair_choices(inputs: u16) -> Vec<Option<(u16, u16)>> {
    input_choices(inputs)
        .into_iter()
        .filter(|c| c.is_none_or(|(l, r)| l != r))
        .collect()
}

/// What a live input deck can play: none, then the stereo pairs 1-2,
/// 3-4…, then each input alone (mono, on both sides), the last one too
/// when the count is odd.
fn input_choices(inputs: u16) -> Vec<Option<(u16, u16)>> {
    std::iter::once(None)
        .chain((0..inputs / 2).map(|n| Some((2 * n, 2 * n + 1))))
        .chain((0..inputs).map(|c| Some((c, c))))
        .collect()
}

/// A line between the pairs and the single inputs: before the first
/// single input.
fn separator_before(choices: &[Option<(u16, u16)>], n: usize) -> bool {
    let mono = |c: Option<&Option<(u16, u16)>>| matches!(c, Some(Some((l, r))) if l == r);
    n > 0 && mono(choices.get(n)) && !mono(choices.get(n - 1))
}

pub(crate) fn input_label(routing: Option<(u16, u16)>) -> String {
    match routing {
        None => "—".to_owned(),
        Some((l, r)) if l == r => format!("IN {}", l + 1),
        Some((l, r)) => format!("IN {}-{}", l + 1, r + 1),
    }
}

/// The levels a routing's meter shows from each input's peak: two for a
/// pair, one for a single input, none for none; an input the device does
/// not have reads silent.
fn levels(routing: Option<(u16, u16)>, peaks: &[f32]) -> ([f32; 2], usize) {
    let peak = |c: u16| peaks.get(usize::from(c)).copied().unwrap_or(0.0);
    match routing {
        None => ([0.0; 2], 0),
        Some((l, r)) if l == r => ([peak(l), 0.0], 1),
        Some((l, r)) => ([peak(l), peak(r)], 2),
    }
}

/// Copies each device input's peak into `out` (emptied first; left empty
/// without inputs), for this frame's meters.
pub fn read_peaks(meters: Option<&InputMeters>, out: &mut Vec<f32>) {
    out.clear();
    if let Some(m) = meters {
        out.extend((0..m.channels()).map(|c| m.peak(u16::try_from(c).unwrap_or(u16::MAX))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dvs_deck_reads_a_stereo_pair_or_none() {
        assert_eq!(pair_choices(5), vec![None, Some((0, 1)), Some((2, 3))]);
        assert_eq!(pair_choices(0), vec![None]);
    }

    #[test]
    fn live_decks_offer_none_the_pairs_then_each_input_alone() {
        assert_eq!(
            input_choices(4),
            vec![
                None,
                Some((0, 1)),
                Some((2, 3)),
                Some((0, 0)),
                Some((1, 1)),
                Some((2, 2)),
                Some((3, 3)),
            ]
        );
        assert_eq!(
            input_choices(3),
            vec![None, Some((0, 1)), Some((0, 0)), Some((1, 1)), Some((2, 2))],
            "the odd one out still plays alone"
        );
        assert_eq!(input_choices(1), vec![None, Some((0, 0))]);
        assert_eq!(input_choices(0), vec![None]);
        assert_eq!(input_label(Some((2, 3))), "IN 3-4");
        assert_eq!(input_label(Some((4, 4))), "IN 5");
        assert_eq!(input_label(None), "—");
    }

    #[test]
    fn a_line_parts_the_pairs_from_the_single_inputs() {
        let choices = input_choices(4);
        let lines: Vec<usize> = (0..choices.len())
            .filter(|&n| separator_before(&choices, n))
            .collect();
        assert_eq!(lines, vec![3]);
        let choices = input_choices(1);
        assert!(separator_before(&choices, 1));
        assert!(!separator_before(&input_choices(0), 0));
    }

    #[test]
    fn a_pair_shows_two_bars_a_single_input_one() {
        let peaks = [0.1, 0.2, 0.3];
        assert_eq!(levels(Some((0, 1)), &peaks), ([0.1, 0.2], 2));
        assert_eq!(levels(Some((2, 2)), &peaks), ([0.3, 0.0], 1));
        assert_eq!(levels(None, &peaks), ([0.0, 0.0], 0));
        assert_eq!(levels(Some((2, 3)), &peaks), ([0.3, 0.0], 2), "no input 4");
    }

    #[test]
    fn the_meters_read_each_device_input() {
        let mut out = vec![9.0];
        read_peaks(None, &mut out);
        assert!(out.is_empty(), "no inputs: no meters");
        let meters = InputMeters::new(2, 48_000);
        meters.measure(&[0.5, 0.25]);
        read_peaks(Some(&meters), &mut out);
        assert_eq!(out, vec![0.5, 0.25]);
    }
}
