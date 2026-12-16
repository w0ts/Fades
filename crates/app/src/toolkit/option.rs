//! A large option of a question that has the screen to itself: a framed
//! block with a mark, a title, a line under it and a short text at its
//! right end. The whole block is the control. One of several (a dot) or one
//! that is on or off by itself (a tick).

use std::sync::Arc;

use eframe::egui::{
    Color32, CornerRadius, Galley, Painter, Pos2, Rect, Response, Role, Sense, Stroke, StrokeKind,
    Ui, WidgetInfo, pos2, vec2,
};

use super::ink::Ink;
use super::{Space, Type, sans};
use crate::theme::{self, Theme};

/// The room round the content.
const PAD: f32 = 12.0;
/// The mark's side, and the column it stands in.
const MARK: f32 = 14.0;
const MARK_COLUMN: f32 = MARK + 10.0;
const RADIUS: u8 = 3;
/// The line at the foot that shows how far the option's work is.
const PROGRESS: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// One of several.
    Dot,
    /// On or off.
    Tick,
    /// Done: nothing to choose any more.
    Done,
    /// Left out: nothing to choose, nothing done.
    None,
}

/// See the module. Texts are already translated.
pub struct Choice<'a> {
    mark: Mark,
    on: bool,
    title: &'a str,
    note: &'a str,
    side: &'a str,
    progress: Option<f32>,
    min_height: f32,
}

impl<'a> Choice<'a> {
    pub fn new(mark: Mark, on: bool, title: &'a str) -> Self {
        Self {
            mark,
            on,
            title,
            note: "",
            side: "",
            progress: None,
            min_height: 0.0,
        }
    }

    /// The smaller line under the title; it wraps.
    pub fn note(mut self, note: &'a str) -> Self {
        self.note = note;
        self
    }

    /// The text at the right end.
    pub fn side(mut self, side: &'a str) -> Self {
        self.side = side;
        self
    }

    /// How far its work is, 0 to 1.
    pub fn progress(mut self, part: Option<f32>) -> Self {
        self.progress = part;
        self
    }

    /// The least height (a finger's, on a touch screen).
    pub fn min_height(mut self, height: f32) -> Self {
        self.min_height = height;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let t = theme::get(ui.ctx());
        let enabled = ui.is_enabled();
        let ink = |ink: Ink| if enabled { ink } else { Ink::Faint }.color();
        let lay = |text: &str, size: f32, colour: Color32, width: f32| {
            ui.painter()
                .layout(text.to_owned(), sans(size), colour, width)
        };
        let width = ui.available_width();
        let side = lay(self.side, Type::CAPTION, ink(Ink::Dim), f32::INFINITY);
        let after = if self.side.is_empty() {
            0.0
        } else {
            side.size().x + Space::XL
        };
        let room = (width - 2.0 * PAD - MARK_COLUMN - after).max(1.0);
        let title = lay(self.title, Type::BODY, ink(Ink::Text), room);
        let note = (!self.note.is_empty())
            .then(|| lay(self.note, Type::CAPTION, ink(Ink::Dim), room + after));
        let content = title.size().y + note.as_ref().map_or(0.0, |n| Space::XS + n.size().y);
        let height = (content + 2.0 * PAD).max(self.min_height);
        let choosable = matches!(self.mark, Mark::Dot | Mark::Tick);
        let sense = if choosable {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
        let role = match self.mark {
            Mark::Dot => Role::RadioButton,
            Mark::Tick => Role::CheckBox,
            Mark::Done | Mark::None => Role::Label,
        };
        response.widget_info(|| WidgetInfo::selected(role, enabled, self.on, self.title));
        let painter = ui.painter_at(rect);
        let lit = self.on && enabled && choosable;
        frame(&painter, rect, &t, lit, choosable && response.hovered());
        let top = rect.center().y - content / 2.0;
        let line = top + title.rows.first().map_or(title.size().y, |r| r.height()) / 2.0;
        let mark =
            Rect::from_center_size(pos2(rect.left() + PAD + MARK / 2.0, line), vec2(MARK, MARK));
        paint_mark(&painter, mark, self.mark, self.on, enabled);
        let x = rect.left() + PAD + MARK_COLUMN;
        let at = pos2(
            rect.right() - PAD - side.size().x,
            line - side.size().y / 2.0,
        );
        put(&painter, at, side);
        let under = top + title.size().y + Space::XS;
        put(&painter, pos2(x, top), title);
        if let Some(note) = note {
            put(&painter, pos2(x, under), note);
        }
        if let Some(part) = self.progress {
            let mut bar = rect;
            bar.set_top(rect.bottom() - PROGRESS);
            bar.set_width(rect.width() * part.clamp(0.0, 1.0));
            painter.rect_filled(bar, CornerRadius::ZERO, t.accent);
        }
        response
    }
}

fn put(painter: &Painter, at: Pos2, text: Arc<Galley>) {
    painter.galley(at, text, Ink::Text.color());
}

fn frame(painter: &Painter, rect: Rect, t: &Theme, lit: bool, hovered: bool) {
    let fill = if hovered { t.control } else { t.surface };
    let line = if lit { t.accent } else { t.border_strong };
    painter.rect(
        rect,
        CornerRadius::same(RADIUS),
        fill,
        Stroke::new(theme::BORDER, line),
        StrokeKind::Inside,
    );
}

fn paint_mark(painter: &Painter, rect: Rect, mark: Mark, on: bool, enabled: bool) {
    let ink = match (mark, on && enabled) {
        (Mark::Done, _) => Ink::Good,
        (_, true) => Ink::Accent,
        (_, false) => Ink::Dim,
    }
    .color();
    if mark == Mark::None {
        return;
    }
    let line = Stroke::new(1.5, ink);
    let c = rect.center();
    if mark == Mark::Dot {
        painter.circle_stroke(c, MARK / 2.0, line);
        if on {
            painter.circle_filled(c, MARK / 4.0, ink);
        }
        return;
    }
    if mark == Mark::Tick {
        painter.rect_stroke(rect, CornerRadius::same(RADIUS), line, StrokeKind::Inside);
    }
    if on || mark == Mark::Done {
        let part = |x: f32, y: f32| c + vec2(x, y) * (MARK / 14.0);
        painter.line(
            vec![part(-3.5, 0.0), part(-1.0, 3.0), part(4.0, -3.0)],
            line,
        );
    }
}
