//! A DVS deck's own setup: the DVS button, in the transport row where PLAY
//! is on other decks, opens the panel with the deck's DVS settings
//! (`dvs_rows`: record, speed, input pair, then the signal band, then
//! phono, polarity, needle lifted, absolute mode; the mode is the deck's
//! ABS/REL/INT button, beside it), saved per deck. The signal band stacks
//! what the decoder reads beside the input scope and meter, always shown.
//! The button is grey while the deck cannot read its record; its tooltip
//! and the panel say what to do. The deck's mixer strip shows the same
//! input pair.

use crate::toolkit::Space;
use eframe::egui::{self, RichText, Ui};

use super::{DeckEvent, DeckView};
use crate::i18n::tr;
use crate::timecode::calibration::Calibrate;
use crate::timecode::{DeckMonitor, DeckTimecode};
use crate::toolkit::{self, Icon, Lit};

/// What a freshly picked DVS deck says until it has an input.
pub(crate) const NO_INPUT: &str = "Choose the turntable's input: DVS button > Input";
const NO_DEVICE_INPUT: &str = "The audio device has no inputs: choose the turntable's audio \
                               device in Preferences > Audio > Audio Setup";
/// An input peak above this carries a signal (a timecode record reads
/// around 0.1 to 0.3; an idle input, under 0.001).
const SIGNAL_FLOOR: f32 = 0.01;
/// From this share of the last second with the code read, it reads.
const READS: f32 = 0.5;
/// What the half lit DVS button says.
const DIRTY: &str = "A signal, but its code does not read: a dirty record or needle, \
                     or not a timecode record";

/// What a DVS deck's panel shows, fed by the app each frame from the
/// deck's settings (`App::feed_dvs_views`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DvsSetup {
    pub deck: DeckTimecode,
    pub routing: Option<(u16, u16)>,
    /// The device's inputs.
    pub inputs: u16,
    /// Each device input's peak now, for the input list's meters.
    pub peaks: Vec<f32>,
    pub monitor: DeckMonitor,
    /// The input pair's correction (none without an input).
    pub correction: fades_engine::timecode::Correction,
}

impl DvsSetup {
    /// The DVS button: lit while the record's code reads, half lit on a
    /// signal whose code mostly does not (over the last second, so a scratch
    /// or a speck of dust does not make it flicker), grey without one.
    fn lit(&self) -> Lit {
        if !self.monitor.active || self.hint().is_some() {
            return Lit::Off;
        }
        let quality = self.monitor.state.map_or(0.0, |s| s.quality);
        if quality >= READS { Lit::On } else { Lit::Half }
    }

    /// What the DVS button says on hover.
    fn tooltip(&self) -> String {
        self.hint().unwrap_or_else(|| {
            match self.lit() {
                Lit::Half => DIRTY,
                _ => "DVS: this deck plays from a timecode record (click: its setup)",
            }
            .to_owned()
        })
    }

    /// What the deck says while it cannot read a record: a device without
    /// inputs, no input chosen, or a chosen pair that is silent (with the
    /// pair that carries a signal, when one does).
    pub(crate) fn hint(&self) -> Option<String> {
        let label = crate::mixer_view::input_label;
        let Some((l, r)) = self.routing else {
            if self.inputs == 0 {
                return Some(NO_DEVICE_INPUT.to_owned());
            }
            return Some(match signal_pair(&self.peaks, self.inputs, None) {
                Some(pair) => format!("{NO_INPUT} ({} has a signal)", label(Some(pair))),
                None => NO_INPUT.to_owned(),
            });
        };
        if self.inputs == 0 {
            return Some(NO_DEVICE_INPUT.to_owned());
        }
        if l.max(r) >= self.inputs {
            // Kept as saved: the device with those inputs may come back.
            return Some(format!(
                "{} is not on this audio device: choose the turntable's input (DVS button > Input)",
                label(self.routing)
            ));
        }
        let peak = |c: u16| self.peaks.get(usize::from(c)).copied().unwrap_or(0.0);
        if peak(l).max(peak(r)) >= SIGNAL_FLOOR {
            return None;
        }
        let chosen = label(self.routing);
        Some(match signal_pair(&self.peaks, self.inputs, self.routing) {
            Some(pair) => format!(
                "No signal on {chosen}. {} has one: choose it (DVS button > Input)",
                label(Some(pair))
            ),
            None => format!(
                "No signal on {chosen}: is the record playing, and the turntable connected there?"
            ),
        })
    }
}

/// The stereo pair (1-2, 3-4…) with the loudest signal, other than
/// `except`, if any carries one.
fn signal_pair(peaks: &[f32], inputs: u16, except: Option<(u16, u16)>) -> Option<(u16, u16)> {
    let peak = |c: u16| peaks.get(usize::from(c)).copied().unwrap_or(0.0);
    (0..inputs / 2)
        .map(|n| (2 * n, 2 * n + 1))
        .filter(|&pair| Some(pair) != except)
        .map(|(l, r)| ((l, r), peak(l).max(peak(r))))
        .filter(|&(_, level)| level >= SIGNAL_FLOOR)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(pair, _)| pair)
}

impl DeckView {
    /// Whether only the record moves the deck (`timecode::exact`): its
    /// cues, loops, jumps and SYNC are greyed.
    pub(super) fn exact(&self) -> bool {
        self.dvs
            .as_deref()
            .is_some_and(|s| crate::timecode::exact::is_exact(s.deck.mode, s.deck.needle_drop))
    }

    /// The deck's DVS button, lit while the decoder runs on an input with a
    /// signal and grey otherwise (the tooltip says why), `size` (in the
    /// transport row, where PLAY is on other decks); a click opens the
    /// setup. A change goes to the app as an event.
    pub(super) fn dvs_button(&mut self, ui: &mut Ui, size: egui::Vec2) {
        let events = self.dvs_button_event(ui, size);
        self.events.extend(events);
    }

    /// `dvs_button`, handing the changes back instead of queueing them.
    pub(super) fn dvs_button_event(&self, ui: &mut Ui, size: egui::Vec2) -> Vec<DeckEvent> {
        let Some(setup) = self.dvs.as_deref() else {
            return Vec::new();
        };
        let button = ui
            .add(
                toolkit::Button::icon(Icon::Turntable)
                    .state(setup.lit())
                    .size(size),
            )
            .on_hover_text(tr(&setup.tooltip()));
        let deck = self.index;
        crate::learn_mode::tag(ui, button.rect, fades_control::Action::TimecodeOn { deck });
        let mut edited = (setup.deck.clone(), setup.routing);
        let mut calibrate = None;
        super::held_popup::held_popup(&button, |ui| {
            calibrate = setup_panel(ui, setup, self.index, &mut edited);
        });
        let changed = (&edited.0, edited.1) != (&setup.deck, setup.routing);
        let setup = changed.then(|| DeckEvent::Dvs {
            deck: self.index,
            setup: Box::new(edited),
        });
        let calibrate = calibrate.map(|action| DeckEvent::DvsCalibrate {
            deck: self.index,
            action,
        });
        setup.into_iter().chain(calibrate).collect()
    }
}

/// The scope's size in the panel; the input meter beside it is as tall.
pub(crate) const PANEL_SCOPE: f32 = 110.0;
/// The space between the scope and its input meter.
const METER_GAP: f32 = 6.0;

/// The panel's width: its texts wrap inside it.
pub(crate) const PANEL_WIDTH: f32 = 360.0;

/// The panel: the hint first while there is one, then every DVS setting
/// of the deck, in a fixed width. A calibration asked for comes back.
pub(crate) fn setup_panel(
    ui: &mut Ui,
    setup: &DvsSetup,
    d: usize,
    (deck, routing): &mut (DeckTimecode, Option<(u16, u16)>),
) -> Option<Calibrate> {
    ui.set_width(PANEL_WIDTH);
    if let Some(hint) = setup.hint() {
        let t = crate::theme::get(ui.ctx());
        ui.add(egui::Label::new(RichText::new(tr(&hint)).strong().color(t.cue)).wrap());
        ui.add_space(Space::S);
    }
    let view = super::dvs_rows::RowsView {
        inputs: setup.inputs,
        peaks: &setup.peaks,
        monitor: &setup.monitor,
    };
    super::dvs_rows::top_rows(ui, deck, routing, d, view);
    ui.add_space(BAND_GAP);
    let auto = signal_band(ui, setup, d);
    let labels = super::dvs_rows::label_width(ui);
    super::dvs_calibration::auto_line(ui, setup.monitor.auto, labels + super::dvs_rows::COLUMN_GAP);
    let adjusted = super::dvs_calibration::adjust(ui, setup.correction, d, labels);
    ui.add_space(BAND_GAP);
    super::dvs_rows::bottom_rows(ui, deck, d);
    auto.or(adjusted)
}

/// The space above and under the signal band.
const BAND_GAP: f32 = 6.0;

/// The space between the signal's text column and the scope.
const TEXT_GAP: f32 = 8.0;

/// The signal band, under the input pair, in the panel's two columns: the
/// Signal label in the label column, on its first text line; in the value
/// column what the decoder reads stacked on the left and, against the
/// panel's edge, the input scope (left against right) and the pair's input
/// meter, always shown, as tall as the band. Auto sits under the label.
fn signal_band(ui: &mut Ui, setup: &DvsSetup, d: usize) -> Option<Calibrate> {
    let mut auto = None;
    let t = crate::theme::get(ui.ctx());
    let spacing = ui.spacing().item_spacing.x;
    let labels = super::dvs_rows::label_width(ui);
    let row = egui::Layout::left_to_right(egui::Align::Min);
    ui.allocate_ui_with_layout(egui::vec2(PANEL_WIDTH, PANEL_SCOPE), row, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        // Its lines as tall as their text (it holds no buttons), so the
        // five fit the scope's height and the first starts at its top.
        ui.spacing_mut().interact_size.y = 0.0;
        let column = egui::Layout::top_down(egui::Align::Min);
        ui.allocate_ui_with_layout(egui::vec2(labels, PANEL_SCOPE), column, |ui| {
            ui.set_width(labels);
            super::dvs_rows::signal_label(ui);
            ui.add_space(Space::S);
            auto = super::dvs_calibration::auto_button(ui, setup.monitor.auto);
        });
        ui.add_space(super::dvs_rows::COLUMN_GAP);
        let side = egui::Layout::right_to_left(egui::Align::Min);
        let room = egui::vec2(ui.available_size_before_wrap().x, PANEL_SCOPE);
        ui.allocate_ui_with_layout(room, side, |ui| {
            super::dvs_meter::show(ui, setup, d, PANEL_SCOPE);
            ui.add_space(METER_GAP);
            crate::timecode::scope::draw(ui, &setup.monitor.points, PANEL_SCOPE, t.deck(d));
            ui.add_space(TEXT_GAP);
            let text = egui::vec2(ui.available_size_before_wrap().x, PANEL_SCOPE);
            ui.allocate_ui_with_layout(text, column, |ui| {
                ui.set_width(text.x);
                ui.spacing_mut().item_spacing.x = spacing;
                super::dvs_rows::signal_column(ui, &setup.monitor);
            });
        });
    });
    auto
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dvs_deck_without_an_input_says_what_to_do() {
        let mut setup = DvsSetup {
            inputs: 4,
            peaks: vec![0.0, 0.0, 0.3, 0.3],
            ..DvsSetup::default()
        };
        assert_eq!(
            setup.hint().as_deref(),
            Some("Choose the turntable's input: DVS button > Input (IN 3-4 has a signal)")
        );
        setup.peaks = vec![0.0; 4];
        assert_eq!(setup.hint().as_deref(), Some(NO_INPUT));
        setup.routing = Some((2, 3));
        setup.peaks = vec![0.0, 0.0, 0.3, 0.3];
        assert_eq!(setup.hint(), None);
        setup.inputs = 0;
        setup.peaks.clear();
        assert_eq!(setup.hint().as_deref(), Some(NO_DEVICE_INPUT));
    }

    /// The S4 MK2 as measured on the User's recordings: six inputs, the
    /// turntable on 3-4, 1-2 digital silence; a deck left on 1-2 read
    /// nothing and said nothing.
    #[test]
    fn a_dvs_deck_on_a_silent_pair_names_the_pair_with_the_signal() {
        let mut setup = DvsSetup {
            inputs: 6,
            routing: Some((0, 1)),
            peaks: vec![0.0, 0.0, 0.25, 0.27, 0.0003, 0.0003],
            ..DvsSetup::default()
        };
        assert_eq!(
            setup.hint().as_deref(),
            Some("No signal on IN 1-2. IN 3-4 has one: choose it (DVS button > Input)")
        );
        setup.peaks = vec![0.0; 6];
        assert_eq!(
            setup.hint().as_deref(),
            Some("No signal on IN 1-2: is the record playing, and the turntable connected there?")
        );
        // A signal on one side only still counts as a signal.
        setup.peaks = vec![0.2, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert_eq!(setup.hint(), None);
    }

    #[test]
    fn the_dvs_button_is_lit_by_the_code_and_half_lit_by_a_dirty_signal() {
        let mut setup = DvsSetup {
            inputs: 2,
            routing: Some((0, 1)),
            peaks: vec![0.2, 0.2],
            monitor: DeckMonitor {
                active: true,
                state: Some(fades_engine::timecode::TimecodeState {
                    quality: 0.9,
                    ..fades_engine::timecode::TimecodeState::default()
                }),
                ..DeckMonitor::default()
            },
            ..DvsSetup::default()
        };
        assert_eq!(setup.lit(), Lit::On);
        assert!(!setup.tooltip().contains(DIRTY));
        setup.monitor.state = Some(fades_engine::timecode::TimecodeState {
            quality: 0.1,
            ..fades_engine::timecode::TimecodeState::default()
        });
        assert_eq!(setup.lit(), Lit::Half, "the code mostly does not read");
        assert_eq!(setup.tooltip(), DIRTY);
        setup.peaks = vec![0.0, 0.0];
        assert_eq!(setup.lit(), Lit::Off, "a silent input");
        setup.peaks = vec![0.2, 0.2];
        setup.routing = None;
        assert_eq!(setup.lit(), Lit::Off, "no input chosen");
        setup.routing = Some((0, 1));
        setup.monitor.active = false;
        assert_eq!(setup.lit(), Lit::Off, "the decoder is off");
    }

    /// A saved pair the device does not have (another interface plugged
    /// in) is kept and the deck says so.
    #[test]
    fn a_saved_pair_the_device_lacks_is_kept_and_named() {
        let setup = DvsSetup {
            inputs: 2,
            routing: Some((2, 3)),
            peaks: vec![0.0, 0.0],
            ..DvsSetup::default()
        };
        assert_eq!(
            setup.hint().as_deref(),
            Some(
                "IN 3-4 is not on this audio device: choose the turntable's input (DVS button > Input)"
            )
        );
        assert_eq!(setup.routing, Some((2, 3)), "kept");
    }

    #[test]
    fn the_pair_with_a_signal_is_the_loudest_other_one() {
        let peaks = [0.0, 0.0, 0.1, 0.1, 0.4, 0.3];
        assert_eq!(signal_pair(&peaks, 6, None), Some((4, 5)));
        assert_eq!(signal_pair(&peaks, 6, Some((4, 5))), Some((2, 3)));
        assert_eq!(signal_pair(&[0.001; 4], 4, None), None, "noise");
        assert_eq!(signal_pair(&peaks, 3, None), None, "pairs only");
    }
}
