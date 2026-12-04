use std::ops::RangeInclusive;
use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Galley, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, TextStyle, Ui, Vec2, pos2, text::LayoutJob, vec2,
};

use crate::theme::{self, Theme};
pub use crate::toolkit::button::Lit;
use crate::toolkit::button::{ICON_GAP, ICON_HALF, paint_icon};
use crate::toolkit::knob::Caption;
use crate::toolkit::{Icon, Picture, paint_picture};

pub const LABEL_TRACKING: f32 = 0.15;
pub const BUTTON_TRACKING: f32 = 0.12;
const BLOCK_PADDING: Vec2 = vec2(8.0, 4.0);

pub fn knob(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    label: &str,
) -> Response {
    knob_with(ui, value, range, default, label, Caption::Full)
}

pub fn knob_compact(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    label: &str,
) -> Response {
    knob_with(ui, value, range, default, label, Caption::Compact)
}

fn knob_with(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    label: &str,
    caption: Caption,
) -> Response {
    let p = crate::toolkit::palette();
    let arc = if silenced(*value, &range, default) {
        p.danger
    } else {
        p.sound
    };
    ui.add(
        crate::toolkit::Knob::new(value, range, default, label)
            .caption(caption)
            .arc(arc),
    )
}

/// A level knob turned all the way down from a default above it: the sound
/// is gone, which the arc shows as a warning.
fn silenced(value: f32, range: &RangeInclusive<f32>, default: f32) -> bool {
    let min = *range.start();
    value <= min && min >= 0.0 && default > min
}

/// A right-click panel on `response` that stays open while its switches are
/// clicked: it closes on a click outside it, or when `add` closes it (a
/// single choice).
pub fn panel_menu(response: &Response, add: impl FnOnce(&mut Ui)) {
    egui::Popup::context_menu(response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(add);
}

fn tree_pane_id() -> egui::Id {
    egui::Id::unique("tree_pane")
}

/// Marks where the browser's left pane spans, left to right, so its entries'
/// bars cover the pane (indent included) and nothing beyond it, and whether
/// its lists show (`lists`: an add-on page open instead lights none of
/// them). Called where the pane starts, every frame.
pub fn tree_pane(ui: &Ui, lists: bool) {
    let span = ui.max_rect().x_range();
    ui.ctx()
        .data_mut(|d| d.insert_temp(tree_pane_id(), (span, lists)));
}

/// An entry of the browser's left pane: its text, and when selected a blue
/// bar across the whole pane; a fainter blue one under the pointer.
pub fn tree_item(ui: &mut Ui, selected: bool, text: impl Into<egui::WidgetText>) -> Response {
    let lists = ui
        .ctx()
        .data(|d| d.get_temp::<(egui::Rangef, bool)>(tree_pane_id()))
        .is_none_or(|(_, lists)| lists);
    tree_item_lit(ui, selected && lists, text)
}

/// A left-pane entry lit by `selected` alone, whatever the pane shows.
pub fn tree_item_lit(ui: &mut Ui, selected: bool, text: impl Into<egui::WidgetText>) -> Response {
    tree_item_icon(ui, selected, None, text)
}

/// A left-pane entry lit by `selected` alone, `icon` (if any) before its
/// text, in the text's colour.
pub fn tree_item_icon(
    ui: &mut Ui,
    selected: bool,
    icon: Option<Icon>,
    text: impl Into<egui::WidgetText>,
) -> Response {
    tree_item_mark(ui, selected, icon.map(Mark::Icon), false, text)
}

/// What a left-pane entry shows before its text.
#[derive(Debug, Clone, Copy)]
pub enum Mark<'a> {
    Icon(Icon),
    Picture(&'a Picture),
}

/// [`tree_item_icon`] with any mark; while `running` (its job runs) the
/// mark is in the accent's ink, unless the entry is selected and its bar is
/// the accent already.
pub fn tree_item_mark(
    ui: &mut Ui,
    selected: bool,
    icon: Option<Mark<'_>>,
    running: bool,
    text: impl Into<egui::WidgetText>,
) -> Response {
    let pad = vec2(4.0, 3.0);
    let indent = if icon.is_some() {
        2.0 * ICON_HALF + ICON_GAP
    } else {
        0.0
    };
    let galley = text.into().into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (ui.available_width() - 2.0 * pad.x - indent).max(0.0),
        TextStyle::Button,
    );
    let size = vec2(ui.available_width(), galley.size().y + 2.0 * pad.y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.visuals();
        let pane = ui
            .ctx()
            .data(|d| d.get_temp::<(egui::Rangef, bool)>(tree_pane_id()))
            .map_or_else(|| rect.x_range(), |(span, _)| span);
        let bar = Rect::from_x_y_ranges(pane, rect.y_range());
        let painter = ui.painter().with_clip_rect(bar.intersect(ui.clip_rect()));
        let theme = theme::get(ui.ctx());
        let blue = theme.accent;
        if selected {
            painter.rect_filled(bar, 0.0, blue);
        } else if response.hovered() {
            painter.rect_filled(bar, 0.0, blue.gamma_multiply(0.35));
        }
        let colour = if selected || response.hovered() {
            visuals.strong_text_color()
        } else {
            visuals.text_color()
        };
        let ink = if running && !selected {
            theme.accent_ink
        } else {
            colour
        };
        let c = pos2(rect.left() + pad.x + ICON_HALF, rect.center().y);
        match icon {
            Some(Mark::Icon(icon)) => paint_icon(ui.painter(), c, icon, ink),
            Some(Mark::Picture(picture)) => {
                paint_picture(ui.painter(), c, ICON_HALF, picture, ink);
            }
            None => {}
        }
        let at = pos2(
            rect.left() + pad.x + indent,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(at, galley, colour);
    }
    response
}

/// A level meter rising in `length` points, one 4-point bar per level.
pub fn meter(ui: &mut Ui, levels: &[f32], length: f32) -> Response {
    meter_along(ui, levels, length, (false, 4.0, 2.0))
}

/// The same meter lying down, filling to the right, in slim bars `bar`
/// points thick, 1 point apart.
pub fn meter_across(ui: &mut Ui, levels: &[f32], length: f32, bar: f32) -> Response {
    meter_along(ui, levels, length, (true, bar, 1.0))
}

fn meter_along(
    ui: &mut Ui,
    levels: &[f32],
    length: f32,
    (across, bar, gap): (bool, f32, f32),
) -> Response {
    // Fine segments, about 4 points each, so a long meter reads as dots.
    let segments = ((length / 4.0) as usize).max(16);
    let thickness = (bar + gap) * levels.len() as f32 - gap;
    let size = if across {
        vec2(length, thickness)
    } else {
        vec2(thickness, length)
    };
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    let t = theme::get(ui.ctx());
    let seg = length / segments as f32;
    let (orange, red) = (segments * 4 / 5, segments - segments / 16 - 1);
    for (i, &level) in levels.iter().enumerate() {
        let db = 20.0 * level.max(1e-6).log10();
        let lit = (((db + 48.0) / 48.0).clamp(0.0, 1.0) * segments as f32).ceil() as usize;
        let side = (bar + gap) * i as f32;
        for s in 0..segments {
            // Segment `s` counted from the meter's start (bottom, or left).
            let from = seg * s as f32;
            let piece = if across {
                let x0 = rect.left() + from;
                Rect::from_min_max(
                    pos2(x0, rect.top() + side),
                    pos2(x0 + seg - 1.5, rect.top() + side + bar),
                )
            } else {
                let y1 = rect.bottom() - from;
                let x0 = rect.left() + side;
                Rect::from_min_max(pos2(x0, y1 - seg + 1.5), pos2(x0 + bar, y1))
            };
            let color = match s {
                s if s >= red => t.meter[2],
                s if s >= orange => t.meter[1],
                _ => t.meter[0],
            };
            let fill = if s < lit {
                color
            } else {
                color.gamma_multiply(0.12)
            };
            painter.rect_filled(piece, 0.0, fill);
        }
    }
    response
}

pub fn hud_text(text: &str) -> String {
    text.to_uppercase()
}

pub fn hud_job(text: &str, size: f32, tracking: f32, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::simple_singleline(hud_text(text), FontId::monospace(size), color);
    for section in &mut job.sections {
        section.format.extra_letter_spacing = size * tracking;
    }
    job
}

pub fn hud_label(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    ui.label(hud_job(text, size, LABEL_TRACKING, color))
}

/// A section's title in a page: larger, spaced out and in the mode blue,
/// with a blue line under it, so the sections stand apart. `text` is
/// already translated.
pub fn section_title(ui: &mut Ui, text: &str) -> Response {
    let t = theme::get(ui.ctx());
    let response = hud_label(ui, text, 13.0, t.accent);
    let y = response.rect.bottom() + 2.0;
    let x = response.rect.left()..=ui.max_rect().right();
    ui.painter()
        .hline(x, y, Stroke::new(1.0, t.accent.gamma_multiply(0.5)));
    ui.add_space(3.0);
    response
}

/// A heading inside a section: in the mode blue, a step softer than a
/// section's title. `text` is already translated.
pub fn heading(ui: &mut Ui, text: &str) -> Response {
    let t = theme::get(ui.ctx());
    hud_label(ui, text, 11.0, t.accent.gamma_multiply(0.8))
}

/// Where a table's column stands in the sorting of its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sorted {
    No,
    /// The rows are sorted by this column first; `true` ascending.
    First(bool),
    /// Then by this column.
    Then(bool),
}

/// A table column's heading as the track list draws it: its name in
/// capitals, and an arrow when it sorts the rows. `name` is already
/// translated.
pub fn column_head(ui: &mut Ui, name: &str, sorted: Sorted) -> Response {
    let t = theme::get(ui.ctx());
    let (arrow, color) = match sorted {
        Sorted::First(true) => (" ▲", t.accent),
        Sorted::First(false) => (" ▼", t.accent),
        Sorted::Then(true) => (" △", t.text_dim),
        Sorted::Then(false) => (" ▽", t.text_dim),
        Sorted::No => ("", t.text_dim),
    };
    let text = RichText::new(format!("{}{arrow}", name.to_uppercase()))
        .size(10.5)
        .strong()
        .color(color);
    ui.add(egui::Label::new(text).selectable(false))
}

/// A section caption of the browser's left pane that folds its section: a
/// click on the arrow or the caption opens or closes it, kept between runs.
/// Returns whether the section is open, and the caption (a drop target).
pub fn fold_caption(ui: &mut Ui, key: &str, text: &str) -> (bool, Response) {
    let id = egui::Id::unique(("fold_caption", key));
    let mut open = ui.data_mut(|d| *d.get_persisted_mut_or(id, true));
    let t = theme::get(ui.ctx());
    let (arrow, hit) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::click());
    let response = hud_label(ui, text, 10.0, t.text_faint).interact(Sense::click());
    if hit.clicked() || response.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_persisted(id, open));
    }
    let c = arrow.center();
    let points = if open {
        vec![
            pos2(c.x - 3.5, c.y - 2.0),
            pos2(c.x + 3.5, c.y - 2.0),
            pos2(c.x, c.y + 2.5),
        ]
    } else {
        vec![
            pos2(c.x - 2.0, c.y - 3.5),
            pos2(c.x + 2.5, c.y),
            pos2(c.x - 2.0, c.y + 3.5),
        ]
    };
    ui.painter().add(egui::Shape::convex_polygon(
        points,
        t.text_faint,
        Stroke::NONE,
    ));
    (
        open,
        response.on_hover_text(crate::i18n::tr("Click to open or close")),
    )
}

pub fn caption(ui: &mut Ui, text: &str) {
    let t = theme::get(ui.ctx());
    hud_label(ui, text, 10.0, t.text_faint);
}

pub fn check(ui: &mut Ui, value: &mut bool, text: impl Into<String>) -> Response {
    let text: String = text.into();
    let text = crate::i18n::tr(&text).to_owned();
    let t = theme::get(ui.ctx());
    ui.scope(|ui| {
        mark_in_text_colour(ui, &t);
        ui.checkbox(value, body(text, &t))
    })
    .inner
}

pub fn radio<T: PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    value: T,
    text: impl Into<String>,
) -> Response {
    let text: String = text.into();
    let text = crate::i18n::tr(&text).to_owned();
    let selected = *current == value;
    let response = choice(ui, selected, text);
    if response.clicked() && !selected {
        *current = value;
        let mut response = response;
        response.mark_changed();
        return response;
    }
    response
}

/// One entry of a list where a single item is chosen: the chosen one is
/// drawn in blue, its dot and its text.
pub fn choice(ui: &mut Ui, selected: bool, text: impl Into<String>) -> Response {
    let t = theme::get(ui.ctx());
    let lit = crate::toolkit::palette().lit;
    ui.scope(|ui| {
        mark_in_text_colour(ui, &t);
        let colour = if selected { lit } else { t.text };
        if selected {
            let w = &mut ui.visuals_mut().widgets;
            for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                state.fg_stroke.color = lit;
            }
        }
        ui.radio(selected, body(text, &t).color(colour))
    })
    .inner
}

fn mark_in_text_colour(ui: &mut Ui, t: &Theme) {
    let w = &mut ui.visuals_mut().widgets;
    w.hovered.fg_stroke.color = t.text;
    w.active.fg_stroke.color = t.text;
}

fn body(text: impl Into<String>, t: &Theme) -> RichText {
    RichText::new(text)
        .text_style(TextStyle::Body)
        .color(t.text)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub fill: Color32,
    pub text: Color32,
    pub outline: Color32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hover {
    Invert,
    Fade,
}

pub fn hovered_look(look: Look, hover: Hover, pressed: bool, t: &Theme) -> Look {
    match hover {
        Hover::Invert => {
            let fill = if pressed { t.pressed() } else { t.invert };
            Look {
                fill,
                text: t.invert_fg,
                outline: fill,
            }
        }
        Hover::Fade => Look {
            fill: t.faded(look.fill, pressed),
            text: look.text,
            outline: t.faded(look.outline, pressed),
        },
    }
}

fn block(
    ui: &mut Ui,
    galley: Arc<Galley>,
    size: Vec2,
    look: Look,
    hover: Hover,
    sense: Sense,
) -> Response {
    let size = block_size(galley.size(), size);
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let t = theme::get(ui.ctx());
    let look = if response.hovered() && response.enabled() {
        hovered_look(look, hover, response.is_pointer_button_down_on(), &t)
    } else {
        look
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::ZERO,
        look.fill,
        Stroke::new(1.0, look.outline),
        StrokeKind::Inside,
    );
    let pos = rect.center() - galley.size() / 2.0;
    painter.galley(pos, galley, look.text);
    response
}

pub fn close_button(ui: &mut Ui, rect: Rect) -> Response {
    let response = ui.interact(rect, ui.scope_id().with("close"), Sense::click());
    let t = theme::get(ui.ctx());
    let rest = Look {
        fill: t.control,
        text: t.text,
        outline: t.border,
    };
    let look = if response.hovered() {
        hovered_look(
            rest,
            Hover::Invert,
            response.is_pointer_button_down_on(),
            &t,
        )
    } else {
        rest
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::ZERO,
        look.fill,
        Stroke::new(1.0, look.outline),
        StrokeKind::Inside,
    );
    let cross = rect.shrink(rect.width() * 0.3);
    let stroke = Stroke::new(1.5, look.text);
    painter.line_segment([cross.left_top(), cross.right_bottom()], stroke);
    painter.line_segment([cross.right_top(), cross.left_bottom()], stroke);
    response
}

fn block_size(text_size: Vec2, wanted: Vec2) -> Vec2 {
    let natural = text_size + 2.0 * BLOCK_PADDING;
    vec2(
        if wanted.x > 0.0 { wanted.x } else { natural.x },
        natural.y.max(wanted.y),
    )
}

fn block_galley(ui: &Ui, text: &str, size: f32) -> Arc<Galley> {
    ui.painter()
        .layout_job(hud_job(text, size, BUTTON_TRACKING, Color32::PLACEHOLDER))
}

pub fn toggle(ui: &mut Ui, text: &str, on: bool, color: Color32) -> Response {
    toggle_lit(ui, text, if on { Lit::On } else { Lit::Off }, color)
}

/// A mode button showing an icon, the size of the bar's other icon
/// buttons.
pub fn icon_toggle(ui: &mut Ui, icon: crate::toolkit::Icon, on: bool, color: Color32) -> Response {
    ui.add(
        crate::toolkit::Button::icon(icon)
            .lit(on)
            .color(color)
            .size(vec2(30.0, 22.0)),
    )
}

/// A mode button of a given width.
pub fn toggle_sized(ui: &mut Ui, text: &str, on: bool, color: Color32, width: f32) -> Response {
    ui.add(
        crate::toolkit::Button::new(text)
            .state(if on { Lit::On } else { Lit::Off })
            .color(color)
            .text_size(TOGGLE_TEXT)
            .size(vec2(width, 22.0)),
    )
}

/// A mode button in the toolkit look (see `toolkit::Button`).
pub fn toggle_lit(ui: &mut Ui, text: &str, lit: Lit, color: Color32) -> Response {
    let size = vec2(crate::toolkit::button::width(ui, text, TOGGLE_TEXT), 22.0);
    ui.add(
        crate::toolkit::Button::new(text)
            .state(lit)
            .color(color)
            .text_size(TOGGLE_TEXT)
            .size(size),
    )
}

const TOGGLE_TEXT: f32 = 11.5;

pub fn hover_outline(ui: &Ui, response: &Response) {
    if response.hovered() && response.enabled() {
        let t = theme::get(ui.ctx());
        ui.painter().rect_stroke(
            response.rect,
            0.0,
            Stroke::new(1.0, t.invert),
            StrokeKind::Inside,
        );
    }
}

pub fn cell_fill(on: bool, hovered: bool, color: Color32, t: &Theme) -> Color32 {
    if on {
        color
    } else if hovered {
        t.text_faint.lerp_to_gamma(t.base, 0.5)
    } else {
        t.control_hover
    }
}

const CELL: Vec2 = vec2(19.0, 17.0);
/// How wide `toggle_grid` is, and how tall each of its rows.
pub const TOGGLE_GRID_WIDTH: f32 = CELL.x * 2.0;
pub const TOGGLE_GRID_ROW: f32 = CELL.y;

pub fn toggle_grid(ui: &mut Ui, states: &[bool], color: Color32, hint: &str) -> Option<usize> {
    let p = crate::toolkit::palette();
    let rows = states.len().div_ceil(2);
    let (rect, area) =
        ui.allocate_exact_size(vec2(CELL.x * 2.0, CELL.y * rows as f32), Sense::hover());
    let painter = ui.painter_at(rect.expand(1.0));
    painter.rect_filled(rect, 0.0, p.well);
    let mut clicked = None;
    for (n, &on) in states.iter().enumerate() {
        let cell = Rect::from_min_size(
            rect.min + vec2(CELL.x * (n % 2) as f32, CELL.y * (n / 2) as f32),
            CELL,
        );
        let response = ui
            .interact(cell, area.id.with(("grid", n)), Sense::click())
            .on_hover_text(format!("{hint} {}", n + 1));
        let pressed = response.is_pointer_button_down_on();
        let fill = crate::toolkit::button::fill(on.into(), color, response.hovered(), pressed);
        let ink = if on {
            crate::toolkit::ink_on(fill)
        } else {
            p.text_dim
        };
        painter.rect_filled(cell.shrink(1.0), CornerRadius::same(2), fill);
        painter.text(
            cell.center(),
            Align2::CENTER_CENTER,
            (n + 1).to_string(),
            crate::toolkit::digits(11.0),
            ink,
        );
        if response.clicked() {
            clicked = Some(n);
        }
    }
    clicked
}

pub fn step_row(
    ui: &mut Ui,
    steps: u64,
    cells: usize,
    current: Option<usize>,
    color: Color32,
    width: f32,
) -> Option<usize> {
    const BEATS: usize = 4;
    const BEAT_GAP: f32 = 4.0;
    let t = theme::get(ui.ctx());
    let cells = cells.clamp(BEATS, 64);
    let per_beat = cells / BEATS;
    let cell_w = ((width - (BEATS - 1) as f32 * BEAT_GAP) / cells as f32).max(2.0);
    let height = 18.0;
    let (rect, area) = ui.allocate_exact_size(
        vec2(
            cell_w * cells as f32 + (BEATS - 1) as f32 * BEAT_GAP,
            height,
        ),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect.expand(1.0));
    let mut clicked = None;
    let margin = if cell_w > 6.0 { 1.0 } else { 0.25 };
    for i in 0..cells {
        let x = rect.left() + cell_w * i as f32 + BEAT_GAP * (i / per_beat) as f32;
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(cell_w, height)).shrink(margin);
        let response = ui
            .interact(cell, area.id.with(("step", i)), Sense::click())
            .on_hover_text(format!("Step {}", i + 1));
        let on = steps & (1 << i) != 0;
        let fill = cell_fill(on, response.hovered(), color, &t);
        painter.rect_filled(cell, 0.0, fill);
        if current == Some(i) {
            painter.rect_stroke(cell, 0.0, Stroke::new(1.5, t.text), StrokeKind::Outside);
        }
        if response.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// Adds a slider whose rail stands out from the panel: the rail takes the
/// control fill, which is nearly the panel colour in the dark themes.
pub fn rail_slider(ui: &mut Ui, slider: eframe::egui::Slider<'_>) -> Response {
    ui.scope(|ui| {
        let t = theme::get(ui.ctx());
        ui.visuals_mut().widgets.inactive.bg_fill = t.border;
        ui.add(slider)
    })
    .inner
}

/// A small round light that switches something on and off.
pub fn dot(ui: &mut Ui, on: bool, color: Color32, hint: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(DOT, DOT), Sense::click());
    paint_dot(ui, rect, response, on, color, hint)
}

/// The same light at a place of its own (`rect` is DOT square), for one
/// set against another control.
pub fn dot_at(ui: &mut Ui, rect: Rect, on: bool, color: Color32, hint: &str) -> Response {
    let response = ui.interact(rect, ui.next_auto_id(), Sense::click());
    ui.skip_ahead_auto_ids(1);
    paint_dot(ui, rect, response, on, color, hint)
}

fn paint_dot(
    ui: &Ui,
    rect: Rect,
    response: Response,
    on: bool,
    color: Color32,
    hint: &str,
) -> Response {
    let p = crate::toolkit::palette();
    let fill = match (on, response.hovered()) {
        (true, _) => color,
        (false, true) => p.control_hover,
        (false, false) => p.control,
    };
    ui.painter().circle_filled(rect.center(), DOT * 0.3, fill);
    response.on_hover_text(hint)
}

pub const DOT: f32 = 14.0;

pub fn pad(ui: &mut Ui, text: &str, fill: Option<Color32>, size: Vec2) -> Response {
    let t = theme::get(ui.ctx());
    let (look, hover) = match fill {
        Some(fill) => (
            Look {
                fill,
                text: Theme::on(fill),
                outline: fill,
            },
            Hover::Fade,
        ),
        None => (
            Look {
                fill: t.control,
                text: t.text_dim,
                outline: t.border,
            },
            Hover::Invert,
        ),
    };
    let galley = block_galley(ui, text, 11.0);
    block(ui, galley, size, look, hover, Sense::click())
}

/// A chip that takes clicks.
pub fn chip_button(ui: &mut Ui, text: &str, color: Color32) -> Response {
    chip_with(ui, text, color, Sense::click())
        .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
}

fn chip_with(ui: &mut Ui, text: &str, color: Color32, sense: Sense) -> Response {
    let t = theme::get(ui.ctx());
    let mut job = LayoutJob::simple_singleline(text.to_owned(), FontId::monospace(10.5), color);
    for section in &mut job.sections {
        section.format.extra_letter_spacing = 10.5 * 0.1;
    }
    let galley = ui.painter().layout_job(job);
    let size = galley.size() + vec2(10.0, 4.0);
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, color.lerp_to_gamma(t.base, 0.84));
    painter.galley(rect.center() - galley.size() / 2.0, galley, color);
    response
}

/// The width a [`divider`] takes.
pub const DIVIDER_WIDTH: f32 = 9.0;

pub fn divider(ui: &mut Ui, height: f32) {
    let t = theme::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(DIVIDER_WIDTH, height), Sense::hover());
    ui.painter().line_segment(
        [rect.center_top(), rect.center_bottom()],
        Stroke::new(1.0, t.border),
    );
}

pub fn pad_to_height(ui: &mut Ui, height: f32) {
    let min = ui.min_rect();
    let missing = height - min.height();
    if missing > 0.0 {
        let pad = Rect::from_min_max(min.left_bottom(), pos2(min.left(), min.bottom() + missing));
        ui.allocate_rect(pad, Sense::hover());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    #[test]
    fn a_hovered_check_paints_its_mark_in_the_text_colour() {
        {
            let t = theme::DARK;
            let ctx = egui::Context::default();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                mark_in_text_colour(ui, &t);
                let w = &ui.visuals().widgets;
                assert_eq!(w.hovered.fg_stroke.color, t.text);
                assert_eq!(w.active.fg_stroke.color, t.text);
            });
            output.textures_delta.clear();
            assert_ne!(t.text, t.invert_fg);
        }
    }

    #[test]
    fn a_level_knob_at_its_bottom_reads_as_silenced() {
        assert!(silenced(0.0, &(0.0..=1.0), 1.0));
        assert!(!silenced(0.1, &(0.0..=1.0), 1.0));
        assert!(
            !silenced(0.0, &(0.0..=1.0), 0.0),
            "a knob whose default is the bottom"
        );
        assert!(!silenced(-1.0, &(-1.0..=1.0), 0.0), "a bipolar knob");
    }

    #[test]
    fn padding_a_box_makes_it_exactly_that_tall() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                eframe::egui::Pos2::ZERO,
                vec2(400.0, 300.0),
            )),
            ..Default::default()
        };
        let mut heights = (0.0, 0.0);
        let mut output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let padded = egui::Frame::NONE
                    .show(ui, |ui| {
                        ui.label("short");
                        pad_to_height(ui, 100.0);
                    })
                    .response
                    .rect;
                let tall = egui::Frame::NONE
                    .show(ui, |ui| {
                        ui.label("tall");
                        pad_to_height(ui, 10.0);
                    })
                    .response
                    .rect;
                heights = (padded.height(), tall.height());
            });
        });
        output.textures_delta.clear();
        assert!((heights.0 - 100.0).abs() < 0.5, "padded: {}", heights.0);
        assert!(
            heights.1 < 30.0,
            "no padding when already taller: {}",
            heights.1
        );
    }

    #[test]
    fn labels_are_tracked_capitals() {
        let job = hud_job("sync", 11.0, LABEL_TRACKING, Color32::WHITE);
        assert_eq!(job.text, "SYNC");
        assert_eq!(job.sections.len(), 1);
        let format = &job.sections[0].format;
        assert!((format.extra_letter_spacing - 1.65).abs() < 1e-4);
        assert_eq!(format.font_id, FontId::monospace(11.0));
    }

    #[test]
    fn a_fixed_width_block_never_grows_with_its_text() {
        let text = vec2(40.0, 14.0);
        assert_eq!(block_size(text, vec2(30.0, 30.0)), vec2(30.0, 30.0));
        assert_eq!(block_size(text, vec2(0.0, 22.0)), vec2(56.0, 22.0));
        assert_eq!(block_size(text, vec2(0.0, 0.0)), vec2(56.0, 22.0));
    }

    #[test]
    fn grid_cells_tint_and_never_invert() {
        {
            let t = theme::DARK;
            let off = cell_fill(false, false, t.accent, &t);
            let over = cell_fill(false, true, t.accent, &t);
            assert_eq!(cell_fill(true, true, t.accent, &t), t.accent);
            assert_ne!(off, t.base, "an off cell shows against the background");
            assert_ne!(over, off);
            assert_ne!(over, t.invert, "hover tints, it does not invert");
            let luma = |c: Color32| u32::from(c.r()) + u32::from(c.g()) + u32::from(c.b());
            let towards_ink = |c: Color32| luma(c).abs_diff(luma(t.base));
            assert!(towards_ink(over) > towards_ink(off));
            assert!(towards_ink(over) < towards_ink(t.text));
        }
    }

    #[test]
    fn neutral_controls_invert_and_coloured_ones_fade() {
        let t = theme::DARK;
        let rest = Look {
            fill: t.control,
            text: t.text_dim,
            outline: t.border,
        };
        let over = hovered_look(rest, Hover::Invert, false, &t);
        assert_eq!(over.fill, t.invert);
        assert_eq!(over.text, t.invert_fg);
        let pressed = hovered_look(rest, Hover::Invert, true, &t);
        assert_ne!(pressed.fill, over.fill, "pressed fades the inverse");
        assert_eq!(pressed.text, t.invert_fg);

        let lit = Look {
            fill: t.play,
            text: Theme::on(t.play),
            outline: t.play,
        };
        let over = hovered_look(lit, Hover::Fade, false, &t);
        assert_eq!(over.text, lit.text, "the text keeps its colour");
        assert_ne!(over.fill, lit.fill);
        assert_eq!(over.fill, t.faded(t.play, false));
    }
}
