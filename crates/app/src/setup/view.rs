//! The setup's frame: what it is and which step this is at the top, the
//! step in the middle, the ways on at the foot. A window shows it as a
//! column in its middle, a phone over its whole screen, with the question
//! beside its answers when the phone lies on its side. What does not fit
//! scrolls.

use eframe::egui::{
    Align, Layout, Rect, Response, ScrollArea, Sense, Stroke, Ui, UiBuilder, Vec2, vec2,
};

use super::{Action, Env, Open, Step, done_view, models_view, storage_view, test_view};
use crate::device_test::performance::flow::Flow;
use crate::i18n::tr;
use crate::theme;
use crate::toolkit::ink::{Ink, rich};
use crate::toolkit::{Button, Role, Space, Type, palette};

/// The most room the setup takes of a window.
const COLUMN: Vec2 = vec2(600.0, 720.0);
/// The same on a phone on its side, and the part the question gets of it.
const WIDE: f32 = 1000.0;
const QUESTION: f32 = 0.34;
/// A control's height with a mouse, and with a finger.
const CONTROL: f32 = 30.0;
/// The narrowest button at the foot.
const BUTTON: f32 = 96.0;
/// A step's dot.
const DOT: f32 = 6.0;

/// What the steps need of the app to draw.
pub(crate) struct Show<'a> {
    pub env: &'a Env,
    pub open: &'a Open,
    /// The models and the test.
    pub flow: Option<&'a Flow>,
    pub test: Test,
    /// The least height of a control.
    pub control: f32,
    /// A phone's screen: no room left round the column.
    pub phone: bool,
}

/// What the performance step says besides its rows.
#[derive(Debug, Clone, Default)]
pub(crate) struct Test {
    /// Why it cannot start now.
    pub refusal: Option<String>,
    /// About how long it takes, in seconds.
    pub secs: u32,
    /// What it stopped for.
    pub stopped: Option<&'static str>,
    /// The result there is: the decks, and how many with live stems.
    pub result: Option<(u8, u8)>,
}

/// The main button at the foot.
pub(super) struct Primary {
    pub text: &'static str,
    pub action: Action,
    pub enabled: bool,
}

impl Primary {
    pub fn new(text: &'static str, action: Action) -> Self {
        Self {
            text,
            action,
            enabled: true,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// A control's least height: `touch` is a finger's, when there is one.
pub(crate) fn control_height(touch: Option<f32>) -> f32 {
    touch.unwrap_or(CONTROL)
}

/// Draws `add` in the setup's column, over everything else in the room `ui`
/// has. It is told the column's size, and whether it is a phone on its
/// side.
pub(super) fn column<R>(ui: &mut Ui, phone: bool, add: impl FnOnce(&mut Ui, Vec2, bool) -> R) -> R {
    let room = ui.available_rect_before_wrap();
    // Under the notch and the home indicator too.
    let screen = ui.ctx().viewport_rect();
    ui.painter_at(screen)
        .rect_filled(screen, 0.0, palette().window);
    ui.allocate_rect(room, Sense::hover());
    let margin = if phone { Space::XL } else { Space::PAGE };
    let free = room.shrink(margin);
    let wide = phone && free.width() > free.height();
    let size = if wide {
        vec2(free.width().min(WIDE), free.height())
    } else if phone {
        free.size()
    } else {
        free.size().min(COLUMN)
    };
    let column = Rect::from_center_size(free.center(), size);
    ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
        ui.set_min_size(size);
        ui.spacing_mut().item_spacing.y = Space::S;
        add(ui, size, wide)
    })
    .inner
}

/// Draws the open setup over the room `ui` has. Gives what was pressed.
pub(crate) fn show(ui: &mut Ui, show: &Show<'_>) -> Option<Action> {
    let mut pressed = None;
    column(ui, show.phone, |ui, size, wide| {
        header(ui, show.open);
        ui.add_space(if wide { Space::XL } else { Space::XXL });
        let foot = show.control + Space::XL;
        let middle = vec2(size.x, (ui.available_height() - foot).max(0.0));
        ui.allocate_ui_with_layout(middle, Layout::left_to_right(Align::Min), |ui| {
            ui.set_min_size(middle);
            let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.x);
            if wide {
                let left = vec2(size.x * QUESTION - Space::PAGE, middle.y);
                ui.allocate_ui_with_layout(left, Layout::top_down(Align::Min), |ui| {
                    ui.set_min_size(left);
                    question(ui, show);
                });
                ui.add_space(Space::PAGE);
            }
            let rest = vec2(ui.available_width(), middle.y);
            ui.allocate_ui_with_layout(rest, Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = gap;
                pressed = scrolled(ui, show, !wide);
            });
        });
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let row = vec2(size.x, show.control);
            let used = footer(ui, show, row);
            pressed = pressed.or(used);
        });
    });
    pressed
}

/// The step, after its question when that has no place of its own. A line
/// at the foot says that there is more below.
fn scrolled(ui: &mut Ui, show: &Show<'_>, with_question: bool) -> Option<Action> {
    let out = ScrollArea::vertical()
        .id_salt(("setup", show.open.at))
        .auto_shrink(false)
        .show(ui, |ui| {
            if with_question {
                question(ui, show);
                ui.add_space(Space::XXL);
            }
            body(ui, show)
        });
    let below = out.content_size.y - out.state.clamped_offset().y - out.inner_rect.height();
    if below > 1.0 {
        let line = Stroke::new(theme::BORDER, theme::get(ui.ctx()).border_strong);
        let rect = out.inner_rect;
        ui.painter().hline(rect.x_range(), rect.bottom(), line);
    }
    out.inner
}

/// The title, the step's number and a dot for each step.
fn header(ui: &mut Ui, open: &Open) {
    let (at, of) = open.place();
    ui.horizontal(|ui| {
        ui.label(rich(tr("Set up Fades"), Ink::Dim).size(Type::TITLE));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if open.step().is_none() || of < 2 {
                return;
            }
            for step in (1..=of).rev() {
                let (rect, _) = ui.allocate_exact_size(vec2(DOT, DOT), Sense::hover());
                let p = palette();
                let fill = if step <= at { p.lit } else { p.control };
                ui.painter().circle_filled(rect.center(), DOT / 2.0, fill);
            }
            ui.add_space(Space::S);
            ui.label(rich(format!("{at} {} {of}", tr("of")), Ink::Dim));
        });
    });
}

fn body(ui: &mut Ui, show: &Show<'_>) -> Option<Action> {
    match show.open.step() {
        Some(Step::Root) => storage_view::show(ui, show),
        Some(Step::Models) => models_view::show(ui, show),
        Some(Step::Test) => {
            test_view::show(ui, show);
            None
        }
        None => {
            done_view::show(ui, show);
            None
        }
    }
}

/// The question a step asks, and what it is about.
fn question(ui: &mut Ui, show: &Show<'_>) {
    let (title, about) = match show.open.step() {
        Some(Step::Root) => storage_view::question(show.env.places.stay),
        Some(Step::Models) => models_view::question(),
        Some(Step::Test) => test_view::question(show),
        None => done_view::question(),
    };
    ui.label(rich(title, Ink::Text).size(Type::DISPLAY));
    ui.add_space(Space::S);
    ui.label(rich(about, Ink::Dim));
}

/// Back at the left; Skip and the main button at the right.
fn footer(ui: &mut Ui, show: &Show<'_>, row: Vec2) -> Option<Action> {
    let running = test_view::running(show);
    let primary = match show.open.step() {
        Some(Step::Root) => storage_view::primary(show),
        Some(Step::Models) => models_view::primary(show),
        Some(Step::Test) => test_view::primary(show),
        None => Primary::new("Open Fades", Action::Finish),
    };
    let mut pressed = None;
    let mut add = |ui: &mut Ui, text: &str, role: Role, enabled: bool, action: Action| {
        if button(ui, text, role, enabled, row.y).clicked() {
            pressed = Some(action);
        }
    };
    ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
        if show.open.can_go_back() {
            add(ui, "Back", Role::Plain, !running, Action::Back);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let Primary {
                text,
                action,
                enabled,
            } = primary;
            add(ui, text, Role::Primary, enabled, action);
            if show.open.step().is_some() && !running {
                add(ui, "Skip", Role::Plain, true, Action::Skip);
            }
        });
    });
    pressed
}

/// A button of the setup, `height` tall (translated here).
pub(super) fn button(ui: &mut Ui, text: &str, role: Role, enabled: bool, height: f32) -> Response {
    let text = tr(text);
    let wide = crate::toolkit::button::width(ui, text, Type::BODY) + Space::PAGE;
    let button = Button::new(text)
        .text_size(Type::BODY)
        .role(role)
        .size(vec2(wide.max(BUTTON), height));
    ui.add_enabled(enabled, button)
}
