//! The AUTO button in the bar over the matches ("Next"): its modes act
//! only on the tracks loaded from there. The modes and their rules are in `crate::automation`; the app
//! carries them out (`app/automation.rs`).
//!
//! A click moves to the next mode and opens a small box under the button
//! (over it when there is more room above): the four modes, the one now on
//! ticked, each with a line on what it does. A click on a mode in the box
//! picks it. The box goes away by itself
//! [`SHOW_S`] after the last click on AUTO, but not while the pointer is on
//! it; Escape or a click elsewhere closes it at once.

use crate::toolkit::text;
use crate::toolkit::{Space, Type};
use crate::widgets::StyledMenu;
use std::collections::HashSet;
use std::time::Duration;

use eframe::egui::{self, Color32, Rect, RichText, Ui, vec2};

use crate::automation::Mode;
use crate::i18n::tr;
use crate::theme;
use crate::toolkit::button::{self, Icon, Lit};

use super::Browser;

/// What the button shows, set by the app every frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AutoView {
    pub mode: Mode,
    /// An Auto DJ transition is in flight.
    pub in_flight: bool,
}

/// What a click asks the app for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoRequest {
    Cycle,
    Choose(Mode),
    CancelTransition,
}

/// How long the box stays after the last click on AUTO, the pointer
/// elsewhere, in seconds.
pub const SHOW_S: f64 = 1.5;
/// The box's content width.
const BOX_W: f32 = 360.0;
/// Between the button and the box.
const BOX_GAP: f32 = 2.0;
/// A mode's line in the box, and where its tick, icon and name sit.
const ROW_H: f32 = 24.0;
/// The button's height and a mode's line on a touch screen (a finger's size).
const TOUCH_H: f32 = 36.0;
const TOUCH_ROW_H: f32 = 40.0;
const TICK_X: f32 = 10.0;
const ICON_X: f32 = 30.0;
/// Also the indent of the line under it.
const NAME_X: i8 = 46;

/// The box a click on AUTO opens.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ModeBox {
    /// The last click on AUTO, or the last frame the pointer was on the box
    /// (egui's clock, in seconds).
    touched: f64,
}

#[derive(Debug, Default)]
pub struct AutoButton {
    pub view: AutoView,
    requests: Vec<AutoRequest>,
    mode_box: Option<ModeBox>,
    /// Where the button was last drawn (for the tests that click it).
    #[cfg(test)]
    rect: Option<Rect>,
}

impl AutoButton {
    pub fn take_requests(&mut self) -> Vec<AutoRequest> {
        std::mem::take(&mut self.requests)
    }

    /// Whether the box of modes is open.
    #[cfg(test)]
    pub fn box_open(&self) -> bool {
        self.mode_box.is_some()
    }

    /// Where the button was last drawn.
    #[cfg(test)]
    pub fn rect(&self) -> Option<Rect> {
        self.rect
    }

    /// AUTO and its mode: a click moves to the next mode and shows the box
    /// of modes, a right-click lists the modes (and cancels an Auto DJ
    /// transition in flight).
    pub fn ui(&mut self, ui: &mut Ui) {
        let view = self.view;
        let touch = ui.input(egui::InputState::has_touch_screen);
        let size = egui::vec2(ui.available_width(), if touch { TOUCH_H } else { 20.0 });
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        #[cfg(test)]
        {
            self.rect = Some(rect);
        }
        let pressed = response.is_pointer_button_down_on();
        let fill = button::fill(Lit::Off, OFF, response.hovered(), pressed);
        ui.painter().rect_filled(rect, 2.0, fill);
        let (icon, ink) = look(view, &theme::get(ui.ctx()));
        button::paint_icon(ui.painter(), rect.center(), icon, ink);
        let response = if self.mode_box.is_some() {
            response
        } else {
            response.on_hover_text(tooltip(view.mode))
        };
        let now = ui.input(|i| i.time);
        if response.clicked() {
            self.requests.push(AutoRequest::Cycle);
            self.mode_box = Some(ModeBox { touched: now });
        }
        if response.secondary_clicked() {
            self.mode_box = None;
        }
        response.styled_menu(|ui| self.menu(ui));
        self.show_box(ui.ctx(), rect, now);
    }

    /// The box of modes, while it is open.
    fn show_box(&mut self, ctx: &egui::Context, button: Rect, now: f64) {
        let Some(mode_box) = self.mode_box else {
            return;
        };
        let current = shown_mode(self.view.mode, &self.requests);
        let mut pick = None;
        let (at, pivot) = anchor(button, ctx.content_rect());
        let area = egui::Area::new(egui::Id::unique("next-auto-modes"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .pivot(pivot)
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| pick = box_body(ui, current));
            });
        crate::escape::menu_shown(ctx);
        let inside = area.response.rect;
        let over = ctx.pointer_hover_pos().is_some_and(|p| inside.contains(p));
        let touched = if over { now } else { mode_box.touched };
        let outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !inside.contains(p) && !button.contains(p))
        });
        if let Some(mode) = pick {
            self.requests.push(AutoRequest::Choose(mode));
            self.mode_box = None;
        } else if outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.mode_box = None;
        } else if ctx.input(egui::InputState::has_touch_screen) {
            // A finger does not hover: the box waits for a tap on a mode (or
            // one elsewhere), not for a timer that runs out before it lands.
            self.mode_box = Some(ModeBox { touched: now });
        } else if let Some(left) = time_left(touched, now) {
            self.mode_box = Some(ModeBox { touched });
            ctx.request_repaint_after(Duration::from_secs_f64(left));
        } else {
            self.mode_box = None;
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        let view = self.view;
        if view.mode == Mode::AutoDj && view.in_flight {
            if crate::widgets::menu_item(ui, tr("Cancel transition")).clicked() {
                self.requests.push(AutoRequest::CancelTransition);
                ui.close();
            }
            ui.separator();
        }
        text::note(ui, tr("Tracks loaded from Next"));
        for mode in Mode::ALL {
            let tick = if mode == view.mode { "✓" } else { "   " };
            let picked = ui
                .button(format!("{tick}  {}", tr(mode.name())))
                .on_hover_text(tooltip(mode))
                .clicked();
            if picked {
                self.requests.push(AutoRequest::Choose(mode));
                ui.close();
            }
        }
    }
}

/// The Off icon's grey, and the green of a mode that is on.
const OFF: Color32 = Color32::from_rgb(0x55, 0x55, 0x77);
const ON: Color32 = Color32::from_rgb(0xbd, 0xf1, 0x64);

/// Each mode's icon and colour; Auto DJ turns orange while it mixes.
fn look(view: AutoView, t: &theme::Theme) -> (Icon, Color32) {
    match view.mode {
        Mode::Off => (Icon::Off, OFF),
        Mode::PlayCue => (Icon::Headphones, ON),
        Mode::AutoMix => (Icon::Play, ON),
        Mode::AutoDj if view.in_flight => (Icon::Wand, t.cue),
        Mode::AutoDj => (Icon::Wand, ON),
    }
}

/// The mode to tick in the box: the app's, moved on by the clicks it has
/// not seen yet.
fn shown_mode(mode: Mode, pending: &[AutoRequest]) -> Mode {
    pending.iter().fold(mode, |mode, request| match request {
        AutoRequest::Cycle => mode.next(),
        AutoRequest::Choose(picked) => *picked,
        AutoRequest::CancelTransition => mode,
    })
}

/// Where the box sits, and which of its corners is there: under the
/// button, or over it when there is more room above.
fn anchor(button: Rect, screen: Rect) -> (egui::Pos2, egui::Align2) {
    let below = screen.bottom() - button.bottom();
    let above = button.top() - screen.top();
    if above > below {
        let at = button.left_top() - vec2(0.0, BOX_GAP);
        (at, egui::Align2::LEFT_BOTTOM)
    } else {
        let at = button.left_bottom() + vec2(0.0, BOX_GAP);
        (at, egui::Align2::LEFT_TOP)
    }
}

/// How long the box still stays, last touched at `touched`; `None` once
/// its time is up.
fn time_left(touched: f64, now: f64) -> Option<f64> {
    let left = SHOW_S - (now - touched);
    (left > 0.0).then_some(left)
}

/// What a mode does, a bullet per step, for the box.
fn summary(mode: Mode) -> String {
    let steps: Vec<String> = mode
        .steps()
        .iter()
        .map(|s| format!("• {}", tr(s)))
        .collect();
    steps.join("\n")
}

/// The box's content: a line per mode, `current` ticked; the mode clicked,
/// if any.
fn box_body(ui: &mut Ui, current: Mode) -> Option<Mode> {
    let t = theme::get(ui.ctx());
    ui.set_width(BOX_W);
    ui.spacing_mut().item_spacing.y = 0.0;
    let title = tr("Tracks loaded from Next");
    ui.label(RichText::new(title).size(Type::CAPTION).color(t.text_dim));
    ui.add_space(Space::S);
    let mut pick = None;
    for (i, mode) in Mode::ALL.into_iter().enumerate() {
        if mode_block(ui, i, mode, mode == current, &t) {
            pick = Some(mode);
        }
    }
    pick
}

/// A mode in the box: its name, then its lines; a click anywhere on it picks
/// it. Whether it was clicked.
fn mode_block(ui: &mut Ui, i: usize, mode: Mode, current: bool, t: &theme::Theme) -> bool {
    let fill = ui.painter().add(egui::Shape::Noop);
    let block = ui
        .scope(|ui| {
            mode_row(ui, mode, current, t);
            let margin = egui::Margin {
                left: NAME_X,
                right: 0,
                top: 0,
                bottom: 6,
            };
            egui::Frame::new().inner_margin(margin).show(ui, |ui| {
                let text = RichText::new(summary(mode))
                    .size(Type::CAPTION)
                    .color(t.text_dim);
                ui.add(egui::Label::new(text).wrap().selectable(false));
            });
        })
        .response
        .rect;
    let id = ui.scope_id().with(("auto-mode", i));
    let response = ui.interact(block, id, egui::Sense::click());
    if response.hovered() {
        ui.painter()
            .set(fill, egui::Shape::rect_filled(block, 0.0, t.control));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}

/// A mode's name in the box, with its tick and icon.
fn mode_row(ui: &mut Ui, mode: Mode, current: bool, t: &theme::Theme) {
    let row = if ui.input(egui::InputState::has_touch_screen) {
        TOUCH_ROW_H
    } else {
        ROW_H
    };
    let (rect, _) = ui.allocate_exact_size(vec2(BOX_W, row), egui::Sense::hover());
    let painter = ui.painter();
    let y = rect.center().y;
    let ink = if current {
        crate::toolkit::ink::Ink::Accent.color()
    } else {
        crate::toolkit::ink::Ink::Text.color()
    };
    if current {
        let at = egui::pos2(rect.left() + TICK_X, y);
        let font = egui::FontId::proportional(Type::BODY);
        painter.text(at, egui::Align2::LEFT_CENTER, "✓", font, ink);
    }
    let view = AutoView {
        mode,
        in_flight: false,
    };
    let (icon, icon_ink) = look(view, t);
    button::paint_icon(painter, egui::pos2(rect.left() + ICON_X, y), icon, icon_ink);
    let at = egui::pos2(rect.left() + f32::from(NAME_X), y);
    let font = egui::FontId::proportional(Type::BODY);
    painter.text(at, egui::Align2::LEFT_CENTER, tr(mode.name()), font, ink);
}

fn tooltip(mode: Mode) -> String {
    summary(mode)
}

impl Browser {
    /// The tracks played this session.
    pub(crate) fn played_tracks(&self) -> &HashSet<i64> {
        &self.played
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_asks_for_the_next_mode_once() {
        let mut b = AutoButton::default();
        b.requests.push(AutoRequest::Cycle);
        assert_eq!(b.take_requests(), [AutoRequest::Cycle]);
        assert_eq!(b.take_requests(), []);
    }

    #[test]
    fn each_mode_has_its_own_icon_and_auto_dj_turns_orange_while_mixing() {
        let t = theme::get(&egui::Context::default());
        let icons: HashSet<_> = Mode::ALL
            .iter()
            .map(|&mode| {
                look(
                    AutoView {
                        mode,
                        in_flight: false,
                    },
                    &t,
                )
                .0
            })
            .collect();
        assert_eq!(icons.len(), Mode::ALL.len());
        assert_eq!(look(AutoView::default(), &t), (Icon::Off, OFF));
        let mixing = AutoView {
            mode: Mode::AutoDj,
            in_flight: true,
        };
        assert_eq!(look(mixing, &t), (Icon::Wand, t.cue));
    }

    #[test]
    fn the_box_ticks_the_mode_the_clicks_not_yet_seen_lead_to() {
        assert_eq!(shown_mode(Mode::PlayCue, &[]), Mode::PlayCue);
        assert_eq!(
            shown_mode(Mode::PlayCue, &[AutoRequest::Cycle]),
            Mode::AutoMix
        );
        let twice = [AutoRequest::Cycle, AutoRequest::Cycle];
        assert_eq!(shown_mode(Mode::AutoMix, &twice), Mode::Off, "round");
        let picked = [
            AutoRequest::Choose(Mode::AutoDj),
            AutoRequest::CancelTransition,
        ];
        assert_eq!(shown_mode(Mode::Off, &picked), Mode::AutoDj);
    }

    #[test]
    fn the_box_stays_its_time_after_the_last_touch_then_goes() {
        assert_eq!(time_left(10.0, 10.0), Some(SHOW_S));
        assert!(time_left(10.0, 10.0 + SHOW_S - 0.1).is_some());
        assert_eq!(time_left(10.0, 10.0 + SHOW_S), None);
        assert_eq!(time_left(10.0, 30.0), None);
    }

    #[test]
    fn the_box_opens_on_the_side_with_more_room() {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0));
        let high = Rect::from_min_size(egui::pos2(50.0, 100.0), vec2(120.0, 20.0));
        let (at, pivot) = anchor(high, screen);
        assert_eq!(pivot, egui::Align2::LEFT_TOP, "under it");
        assert_eq!(at, egui::pos2(50.0, 120.0 + BOX_GAP));
        let low = Rect::from_min_size(egui::pos2(50.0, 600.0), vec2(120.0, 20.0));
        let (at, pivot) = anchor(low, screen);
        assert_eq!(pivot, egui::Align2::LEFT_BOTTOM, "over it");
        assert_eq!(at, egui::pos2(50.0, 600.0 - BOX_GAP));
    }

    #[test]
    fn a_mode_s_summary_is_a_bullet_per_step() {
        let text = summary(Mode::PlayCue);
        assert!(text.starts_with("• Fader down before load\n"));
        assert!(text.ends_with("• Beat-synced start"));
        assert_eq!(summary(Mode::Off), format!("• {}", Mode::Off.steps()[0]));
    }

    #[test]
    fn the_tooltip_lists_the_steps() {
        let text = tooltip(Mode::PlayCue);
        assert!(text.contains("• Beat-synced start"));
    }
}
