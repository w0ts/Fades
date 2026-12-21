//! The one popup every window of the app is drawn with: egui's window and
//! title, the close box, a body with the window margin, an error line, and
//! a footer with a seam above it: the actions that keep the popup open on
//! the left, then Cancel, then the one primary action at the far right.
//!
//! Enter presses the primary (red or not: the danger role is a look only),
//! unless a field of the body keeps Enter for itself. Esc, the close box and
//! Cancel give the same answer. Popups do not block or dim the app.

use std::hash::Hash;

use eframe::egui::{self, Align, Align2, Id, Layout, RichText, Stroke, Ui, Vec2, vec2};

use super::button::{self, Button, Role};
use crate::escape;
use crate::i18n::tr;
use crate::modal::{self, Key};
use crate::theme::{self, WindowExt};

/// The width of a question.
pub const SMALL: f32 = 360.0;
/// The width of a form.
pub const MEDIUM: f32 = 480.0;
/// The caption column of a form's rows.
pub const LABEL_COLUMN: f32 = 96.0;
/// The narrowest a footer button gets.
pub const BUTTON_MIN: f32 = if cfg!(target_os = "ios") { 110.0 } else { 72.0 };
/// A touch button is a finger tall.
const BUTTON_HEIGHT: f32 = if cfg!(target_os = "ios") { 44.0 } else { 22.0 };
const BUTTON_TEXT: f32 = 11.5;
/// The room between the footer's seam and its buttons.
const FOOTER_PAD: f32 = if cfg!(target_os = "ios") { 14.0 } else { 10.0 };

/// What a popup leaves free round it on a touch screen.
const SCREEN_MARGIN: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Size {
    /// A question: 360 wide, fixed, in the middle of the window.
    Small,
    /// A form: 480 wide, fixed, in the middle of the window.
    Medium,
    /// A list or a table: resizable, opens in the middle with `default`,
    /// never smaller than `min`.
    Large { default: Vec2, min: Vec2 },
    /// As large as its content, fixed, in the middle of the window (a
    /// panel of settings that is read whole).
    Fit,
}

impl Size {
    /// The fixed width of the window, `None` when resizable.
    pub fn width(self) -> Option<f32> {
        match self {
            Self::Small => Some(SMALL),
            Self::Medium => Some(MEDIUM),
            Self::Large { .. } | Self::Fit => None,
        }
    }
}

/// What the user answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The primary button, or Enter.
    Primary,
    /// Cancel, Esc or the close box.
    Cancel,
    /// The footer's `n`th extra button (counted in the order added).
    Extra(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Extra(usize),
    Cancel,
    Primary,
}

#[derive(Debug, Clone, PartialEq)]
struct Slot {
    label: String,
    kind: Kind,
    role: Role,
    enabled: bool,
    hint: String,
}

impl Slot {
    fn answer(&self) -> Answer {
        match self.kind {
            Kind::Extra(i) => Answer::Extra(i),
            Kind::Cancel => Answer::Cancel,
            Kind::Primary => Answer::Primary,
        }
    }
}

/// What [`Popup::show`] gives back.
#[derive(Debug)]
pub struct Shown<R> {
    pub answer: Option<Answer>,
    /// What the body returned (`None` the frames it is not drawn).
    pub inner: Option<R>,
}

#[must_use]
#[derive(Debug)]
pub struct Popup {
    id: Id,
    title: String,
    size: Size,
    slots: Vec<Slot>,
    enter: bool,
    escape: bool,
    error: String,
    /// The layer it draws on; `None`: egui's own for windows.
    order: Option<egui::Order>,
}

impl Popup {
    /// A popup titled `title` (translated here).
    pub fn new(id_salt: impl Hash + std::fmt::Debug, title: &str) -> Self {
        Self {
            id: Id::unique(("fades-popup", id_salt)),
            title: tr(title).to_owned(),
            size: Size::Small,
            slots: Vec::new(),
            enter: true,
            escape: true,
            error: String::new(),
            order: None,
        }
    }

    /// Draws it on `order`: a popup opened from a full-screen page, itself
    /// a foreground layer (Preferences on iPhone, iPad and the compact
    /// hub), goes above it, or it opens behind the page out of reach.
    pub fn order(mut self, order: egui::Order) -> Self {
        self.order = Some(order);
        self
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    fn add(mut self, label: &str, kind: Kind, role: Role) -> Self {
        self.slots.push(Slot {
            label: label.to_owned(),
            kind,
            role,
            enabled: true,
            hint: String::new(),
        });
        self
    }

    /// An action on the footer's left that keeps the popup open (or that the
    /// caller answers as it likes): [`Answer::Extra`] with its index.
    pub fn extra(self, label: &str) -> Self {
        let n = self.extras();
        self.add(label, Kind::Extra(n), Role::Plain)
    }

    /// An extra action that destroys something (red).
    pub fn extra_danger(self, label: &str) -> Self {
        let n = self.extras();
        self.add(label, Kind::Extra(n), Role::Danger)
    }

    /// The button that closes without doing anything: Cancel, Close.
    pub fn cancel(self, label: &str) -> Self {
        self.add(label, Kind::Cancel, Role::Plain)
    }

    /// The one primary action (blue), named for what it does.
    pub fn primary(self, label: &str) -> Self {
        self.add(label, Kind::Primary, Role::Primary)
    }

    /// The primary action when it destroys something (red). Enter still
    /// presses it.
    pub fn danger(self, label: &str) -> Self {
        self.add(label, Kind::Primary, Role::Danger)
    }

    /// Whether the button added last can be pressed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        if let Some(slot) = self.slots.last_mut() {
            slot.enabled = enabled;
        }
        self
    }

    /// The tooltip of the button added last.
    pub fn hint(mut self, hint: &str) -> Self {
        if let Some(slot) = self.slots.last_mut() {
            tr(hint).clone_into(&mut slot.hint);
        }
        self
    }

    /// Whether Enter presses the primary: `false` while a field of the body
    /// keeps Enter for itself (a multi-line field, a field with its own
    /// Enter).
    pub fn enter(mut self, enter: bool) -> Self {
        self.enter = enter;
        self
    }

    /// Whether Esc closes the popup: `false` while a question inside the
    /// body answers Enter and Esc itself.
    pub fn escape(mut self, escape: bool) -> Self {
        self.escape = escape;
        self
    }

    /// The error line, right above the footer (nothing when empty).
    pub fn error(mut self, error: impl Into<String>) -> Self {
        self.error = error.into();
        self
    }

    fn extras(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| matches!(s.kind, Kind::Extra(_)))
            .count()
    }

    /// Whether Enter has a primary to press: there is one and it is enabled.
    fn primary_ready(&self) -> bool {
        self.enter
            && self
                .slots
                .iter()
                .any(|s| s.kind == Kind::Primary && s.enabled)
    }

    /// Draws the popup with `body`; the answer of this frame, if any.
    pub fn show<R>(self, ctx: &egui::Context, body: impl FnOnce(&mut Ui) -> R) -> Shown<R> {
        let mut open = true;
        let mut clicked = None;
        let window = egui::Window::new(self.title.clone())
            .id(self.id)
            .collapsible(false);
        let window = match self.order {
            Some(order) => window.order(order),
            None => window,
        };
        // Touch: a popup never leaves the screen and is not dragged by a
        // finger that only meant to tap; a list or table fills the screen.
        let touch = cfg!(target_os = "ios");
        let screen = ctx.content_rect();
        let window = match self.size {
            // Never taller than the screen: the body scrolls instead, so the
            // close box and the footer stay within reach (a phone's screen is
            // short).
            Size::Small | Size::Medium | Size::Fit => window
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .resizable(false)
                .max_height(screen.height() - 2.0 * SCREEN_MARGIN),
            Size::Large { .. } if touch => {
                let room = screen.shrink(SCREEN_MARGIN);
                window
                    .resizable(false)
                    .fixed_size(room.size() - vec2(40.0, 40.0))
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            }
            Size::Large { default, min } => window
                .resizable(true)
                .default_size(default)
                .min_size(min)
                .pivot(Align2::CENTER_CENTER)
                .default_pos(screen.center()),
        }
        .movable(!touch);
        let shown = window.show_closable(ctx, &mut open, |ui| {
            if let Some(width) = self.size.width() {
                let fits = width.min(screen.width() - 2.0 * SCREEN_MARGIN);
                ui.set_width(content_width(ui, fits));
            }
            // What the error line and the footer took last time, measured:
            // an estimate a pixel short would grow the window every frame.
            let chrome_id = self.id.with(("chrome", self.error.is_empty()));
            let (inner, body_bottom) = match self.size {
                Size::Large { .. } => {
                    let chrome = ui
                        .ctx()
                        .data(|d| d.get_temp::<f32>(chrome_id))
                        .unwrap_or_else(|| self.chrome_height(ui));
                    let room = (ui.available_height() - chrome).max(0.0);
                    let (inner, bottom) = filled(ui, self.id, room, body);
                    (inner, Some(bottom))
                }
                Size::Small | Size::Medium | Size::Fit => {
                    let chrome = ui
                        .ctx()
                        .data(|d| d.get_temp::<f32>(chrome_id))
                        .unwrap_or_else(|| self.chrome_height(ui));
                    let room = (ui.available_height() - chrome).max(chrome);
                    let shown = egui::ScrollArea::vertical()
                        .id_salt(self.id.with("body"))
                        .max_height(room)
                        .show(ui, body);
                    (shown.inner, Some(shown.inner_rect.bottom()))
                }
            };
            if !self.error.is_empty() {
                ui.add_space(6.0);
                error(ui, &self.error);
            }
            if !self.slots.is_empty() {
                clicked = footer(ui, &self.slots);
            }
            if let Some(top) = body_bottom {
                let taken = ui.min_rect().bottom() - top;
                ui.ctx().data_mut(|d| d.insert_temp(chrome_id, taken));
            }
            inner
        });
        let inner = shown.and_then(|s| s.inner);
        // Esc closes only the topmost layer (`escape`): this popup when it
        // is the one, not a menu over it or a popup behind another.
        escape::popup_shown(ctx, self.id);
        let key = match escape::closes_popup(ctx, self.id) {
            Some(true) => Some(Key::Cancel),
            Some(false) => modal::key(ctx).filter(|k| *k == Key::Confirm),
            None => modal::key(ctx),
        };
        let key = key.filter(|k| self.escape || *k != Key::Cancel);
        let answer = resolve(clicked, key, !open, self.primary_ready());
        Shown { answer, inner }
    }

    /// The height the error line and the footer take under the body.
    fn chrome_height(&self, ui: &Ui) -> f32 {
        let gap = ui.spacing().item_spacing.y;
        let error = if self.error.is_empty() {
            0.0
        } else {
            6.0 + ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(SMALL_TEXT))) + gap
        };
        let footer = if self.slots.is_empty() {
            0.0
        } else {
            FOOTER_PAD * 2.0 + 1.0 + BUTTON_HEIGHT + gap
        };
        error + footer
    }
}

/// What a [`Size::Large`] popup's body did with its room, frame to frame.
#[derive(Debug, Clone, Copy, Default)]
struct Fill {
    /// Kept back from the room the body is told of.
    kept: f32,
    /// How much taller than its room the body was last time, and how tall.
    over: f32,
    used: f32,
}

impl Fill {
    /// After a body `used` tall in `room`. One taller than its room makes the
    /// window grow to hold it. When it then grows along with the room, its
    /// list takes all it is told of with something below it: that much is
    /// kept back from now on, or the window would grow every frame.
    fn after(self, room: f32, used: f32) -> Self {
        let over = used - room;
        let follows = over > 0.1 && self.over > 0.1 && used > self.used + 0.1;
        Self {
            kept: if follows { self.kept + over } else { self.kept },
            over,
            used,
        }
    }
}

/// Draws the body of a resizable popup in `room`, filling it; its bottom.
fn filled<R>(ui: &mut Ui, id: Id, room: f32, body: impl FnOnce(&mut Ui) -> R) -> (R, f32) {
    let id = id.with("fill");
    let fill: Fill = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default();
    let size = vec2(ui.available_width(), (room - fill.kept).max(0.0));
    let shown = ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
        ui.set_min_size(size);
        body(ui)
    });
    let drawn = shown.response.rect;
    if drawn.height() < room {
        ui.add_space(room - drawn.height());
    }
    let next = fill.after(room, drawn.height());
    ui.ctx().data_mut(|d| d.insert_temp(id, next));
    (shown.inner, drawn.bottom().max(drawn.top() + room))
}

/// The content width of a window `outer` wide: less its margins and line.
fn content_width(ui: &Ui, outer: f32) -> f32 {
    let margin = ui.style().spacing.window_margin;
    let line = ui.visuals().window_stroke.width;
    outer - f32::from(margin.left) - f32::from(margin.right) - 2.0 * line
}

/// The answer of a frame: a click wins, then the close box, then Esc, then
/// Enter (the primary, when there is one to press).
fn resolve(
    clicked: Option<Answer>,
    key: Option<Key>,
    closed: bool,
    primary_ready: bool,
) -> Option<Answer> {
    if clicked.is_some() {
        return clicked;
    }
    if closed {
        return Some(Answer::Cancel);
    }
    match key? {
        Key::Cancel => Some(Answer::Cancel),
        Key::Confirm => primary_ready.then_some(Answer::Primary),
    }
}

/// The footer's buttons, left to right: the extras in the order added, then
/// Cancel, then the primary. The extras sit on the left, the rest on the
/// right.
fn order(slots: &[Slot]) -> (Vec<usize>, Vec<usize>) {
    let of = |want: fn(Kind) -> bool| -> Vec<usize> {
        slots
            .iter()
            .enumerate()
            .filter(|(_, s)| want(s.kind))
            .map(|(i, _)| i)
            .collect()
    };
    let left = of(|k| matches!(k, Kind::Extra(_)));
    let mut right = of(|k| k == Kind::Cancel);
    right.extend(of(|k| k == Kind::Primary));
    (left, right)
}

/// The seam and the buttons; the button clicked, if any.
fn footer(ui: &mut Ui, slots: &[Slot]) -> Option<Answer> {
    let t = theme::get(ui.ctx());
    ui.add_space(FOOTER_PAD);
    let y = ui.cursor().top();
    let x = ui.max_rect().x_range();
    ui.painter().hline(x, y, Stroke::new(1.0, t.border));
    ui.add_space(FOOTER_PAD);
    let (left, right) = order(slots);
    let widths: Vec<f32> = left
        .iter()
        .chain(&right)
        .map(|&i| button_width(ui, &slots[i]))
        .collect();
    let mut clicked = None;
    if fits_in_a_row(&widths, ui.spacing().item_spacing.x, ui.available_width()) {
        ui.horizontal(|ui| {
            for &i in &left {
                if footer_button(ui, &slots[i], None) {
                    clicked = Some(slots[i].answer());
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for &i in right.iter().rev() {
                    if footer_button(ui, &slots[i], None) {
                        clicked = Some(slots[i].answer());
                    }
                }
            });
        });
    } else {
        // Too many or too long labels for one row: one button a line.
        let full = ui.available_width();
        ui.vertical(|ui| {
            for &i in left.iter().chain(&right) {
                if footer_button(ui, &slots[i], Some(full)) {
                    clicked = Some(slots[i].answer());
                }
            }
        });
    }
    clicked
}

/// Whether buttons of these `widths` fit side by side in `available`.
fn fits_in_a_row(widths: &[f32], spacing: f32, available: f32) -> bool {
    let total: f32 = widths
        .iter()
        .enumerate()
        .map(|(i, w)| if i == 0 { *w } else { w + spacing })
        .sum();
    total <= available
}

/// The width a footer button wants: its label, at least [`BUTTON_MIN`].
fn button_width(ui: &Ui, slot: &Slot) -> f32 {
    button::width(ui, &slot.label, BUTTON_TEXT).max(BUTTON_MIN)
}

/// One footer button: the toolkit's, at least [`BUTTON_MIN`] wide, or
/// `fixed` wide when stacked.
fn footer_button(ui: &mut Ui, slot: &Slot, fixed: Option<f32>) -> bool {
    let width = fixed.unwrap_or_else(|| button_width(ui, slot));
    let button = Button::new(&slot.label)
        .role(slot.role)
        .size(vec2(width, BUTTON_HEIGHT));
    let response = ui.add_enabled(slot.enabled, button);
    // Its words are its accessible label.
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, slot.enabled, &slot.label));
    let response = if slot.hint.is_empty() {
        response
    } else {
        response.on_hover_text(&slot.hint)
    };
    response.clicked()
}

/// The popup's lead text: what it asks or does (translated here).
pub fn lead(ui: &mut Ui, text: &str) {
    let t = theme::get(ui.ctx());
    ui.label(RichText::new(tr(text)).color(t.text));
}

/// The size of a hint's and an error line's text: smaller than the body.
const SMALL_TEXT: f32 = 12.0;

/// A hint under a field or a group: smaller and dimmed (translated here).
pub fn hint(ui: &mut Ui, text: &str) {
    let t = theme::get(ui.ctx());
    ui.label(RichText::new(tr(text)).size(SMALL_TEXT).color(t.text_dim));
}

/// An error, in red and as small as a hint (already translated).
pub fn error(ui: &mut Ui, text: &str) {
    let t = theme::get(ui.ctx());
    ui.label(RichText::new(text).size(SMALL_TEXT).color(t.danger));
}

/// A form row: the caption in its column, then the field.
pub fn field<R>(ui: &mut Ui, caption: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let height = ui.spacing().interact_size.y;
        ui.allocate_ui_with_layout(
            vec2(LABEL_COLUMN, height),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_width(LABEL_COLUMN);
                crate::toolkit::text::caption(ui, tr(caption));
            },
        );
        add(ui)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(popup: &Popup, idx: &[usize]) -> Vec<String> {
        idx.iter().map(|&i| popup.slots[i].label.clone()).collect()
    }

    #[test]
    fn buttons_stack_when_a_row_is_too_narrow() {
        // Four buttons of a Keep / Remove / Remove with audio question in a
        // 360 wide popup.
        let widths = [110.0, 110.0, 190.0, 110.0];
        assert!(!fits_in_a_row(&widths, 8.0, 330.0));
        assert!(fits_in_a_row(&[110.0, 110.0], 8.0, 330.0));
        assert!(fits_in_a_row(&[], 8.0, 0.0));
    }

    #[test]
    fn extras_go_left_and_cancel_then_the_primary_go_right() {
        let popup = Popup::new("t", "T")
            .primary("Save")
            .extra("Import Tags")
            .cancel("Cancel")
            .extra("Restore");
        let (left, right) = order(&popup.slots);
        assert_eq!(labels(&popup, &left), ["Import Tags", "Restore"]);
        assert_eq!(labels(&popup, &right), ["Cancel", "Save"]);
        assert_eq!(popup.slots[1].answer(), Answer::Extra(0));
        assert_eq!(popup.slots[3].answer(), Answer::Extra(1));
    }

    #[test]
    fn enter_presses_the_primary_red_or_not_unless_it_cannot() {
        let enter = Some(Key::Confirm);
        let danger = Popup::new("t", "T").cancel("Cancel").danger("Delete");
        assert_eq!(
            resolve(None, enter, false, danger.primary_ready()),
            Some(Answer::Primary)
        );
        let off = Popup::new("t", "T").primary("Save").enabled(false);
        assert_eq!(resolve(None, enter, false, off.primary_ready()), None);
        let field = Popup::new("t", "T").primary("Save").enter(false);
        assert_eq!(resolve(None, enter, false, field.primary_ready()), None);
        let none = Popup::new("t", "T").cancel("Close");
        assert_eq!(resolve(None, enter, false, none.primary_ready()), None);
    }

    #[test]
    fn esc_and_the_close_box_cancel_and_a_click_wins() {
        assert_eq!(
            resolve(None, Some(Key::Cancel), false, true),
            Some(Answer::Cancel)
        );
        assert_eq!(resolve(None, None, true, true), Some(Answer::Cancel));
        assert_eq!(
            resolve(Some(Answer::Extra(0)), Some(Key::Confirm), false, true),
            Some(Answer::Extra(0))
        );
        assert_eq!(resolve(None, None, false, true), None);
    }

    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, popup: Popup) -> Option<Answer> {
        let mut answer = None;
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut popup = Some(popup);
        let mut output = ctx.run_ui(input, |ui| {
            if let Some(popup) = popup.take() {
                answer = popup.show(ui.ctx(), |ui| lead(ui, "Sure?")).answer;
            }
        });
        output.textures_delta.clear();
        answer
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn a_drawn_popup_answers_enter_and_esc() {
        let ctx = egui::Context::default();
        let popup = || Popup::new("t", "Delete").cancel("Cancel").danger("Delete");
        assert_eq!(frame(&ctx, vec![], popup()), None);
        assert_eq!(
            frame(&ctx, vec![key(egui::Key::Enter)], popup()),
            Some(Answer::Primary)
        );
        assert_eq!(
            frame(&ctx, vec![key(egui::Key::Escape)], popup()),
            Some(Answer::Cancel)
        );
        let large = Popup::new("l", "List").size(Size::Large {
            default: vec2(400.0, 300.0),
            min: vec2(200.0, 150.0),
        });
        assert_eq!(frame(&ctx, vec![], large.cancel("Close")), None);
    }

    #[test]
    fn a_popup_taller_than_a_phone_stays_on_its_screen() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(874.0, 473.0));
        let rect = || {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let popup = Popup::new("tall", "Where?")
                    .cancel("Cancel")
                    .primary("Receive");
                popup.show(ui.ctx(), |ui| {
                    for i in 0..60 {
                        lead(ui, &format!("Folder {i}"));
                    }
                });
            });
            output.textures_delta.clear();
            ctx.memory(|m| m.area_rect(Id::unique(("fades-popup", "tall"))))
                .expect("shown")
        };
        for _ in 0..5 {
            rect();
        }
        let shown = rect();
        assert!(
            screen.contains_rect(shown),
            "{shown:?} leaves the screen {screen:?}: its close box or buttons are out of reach"
        );
    }

    /// The heights of a resizable popup over 60 frames.
    fn heights(name: &'static str, body: impl Fn(&mut Ui)) -> Vec<f32> {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        (0..60)
            .map(|_| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1200.0, 1200.0),
                    )),
                    ..egui::RawInput::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    Popup::new(name, "List")
                        .size(Size::Large {
                            default: vec2(400.0, 300.0),
                            min: vec2(200.0, 150.0),
                        })
                        .primary("Save")
                        .show(ui.ctx(), &body);
                });
                output.textures_delta.clear();
                ctx.memory(|m| m.area_rect(Id::unique(("fades-popup", name))))
                    .expect("shown")
                    .height()
            })
            .collect()
    }

    #[test]
    fn a_list_with_more_below_it_than_it_left_room_for_does_not_grow_the_window() {
        let heights = heights("list", |ui| {
            egui::ScrollArea::vertical()
                .max_height(ui.available_height() - 10.0)
                .auto_shrink([false, false])
                .show(ui, |ui| ui.allocate_space(vec2(50.0, 900.0)));
            ui.allocate_space(vec2(50.0, 24.0));
        });
        assert!((heights[59] - heights[5]).abs() < 0.5, "grows: {heights:?}");
        assert!(heights[59] < heights[1] + 60.0, "{heights:?}");
    }

    #[test]
    fn a_window_still_grows_to_hold_what_is_taller() {
        let heights = heights("tall body", |ui| {
            ui.allocate_space(vec2(50.0, 500.0));
        });
        assert!(heights[59] > 500.0, "{heights:?}");
        assert!((heights[59] - heights[5]).abs() < 0.5, "{heights:?}");
    }

    #[test]
    fn a_large_popup_with_an_error_keeps_its_height() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let height = |ctx: &egui::Context| {
            let large = Popup::new("grow", "List")
                .size(Size::Large {
                    default: vec2(400.0, 300.0),
                    min: vec2(200.0, 150.0),
                })
                .cancel("Cancel")
                .primary("Save")
                .error("Please enter a value.");
            frame(ctx, vec![], large);
            ctx.memory(|m| m.area_rect(Id::unique(("fades-popup", "grow"))))
                .expect("shown")
                .height()
        };
        for _ in 0..5 {
            height(&ctx);
        }
        let settled = height(&ctx);
        for _ in 0..30 {
            height(&ctx);
        }
        assert!((height(&ctx) - settled).abs() < 0.5, "the window grew");
    }
}
