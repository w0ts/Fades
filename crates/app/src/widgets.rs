use crate::toolkit::Type;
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

pub mod mini_meter;
pub use mini_meter::mini_meter;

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
        .show(|ui| {
            touch_sized(ui);
            add(ui);
        });
}

/// The look of every right-click menu: rows as wide as the menu, in the
/// toolkit's button colours and text size, with a little room between them.
pub fn menu_look(ui: &mut Ui) {
    let p = crate::toolkit::palette();
    let style = ui.style_mut();
    style.spacing.item_spacing = egui::vec2(2.0, 2.0);
    style.spacing.button_padding = egui::vec2(10.0, 3.0);
    style.spacing.interact_size.y = 22.0;
    style.override_font_id = Some(crate::toolkit::sans(Type::CAPTION));
    let radius = egui::CornerRadius::same(2);
    let rows = [
        (&mut style.visuals.widgets.inactive, p.control, p.text_dim),
        (&mut style.visuals.widgets.hovered, p.control_hover, p.text),
        (&mut style.visuals.widgets.active, p.control_press, p.text),
        (&mut style.visuals.widgets.open, p.control_hover, p.text),
    ];
    for (widget, fill, ink) in rows {
        widget.weak_bg_fill = fill;
        widget.bg_fill = fill;
        widget.corner_radius = radius;
        widget.fg_stroke.color = ink;
    }
    touch_sized(ui);
    ui.set_min_width(140.0);
}

/// The icon a menu row of that text gets, if it has one.
fn menu_icon(label: &str) -> Option<crate::toolkit::Icon> {
    use crate::toolkit::Icon;
    const TABLE: [(&str, Icon); 23] = [
        ("share", Icon::Share),
        ("analy", Icon::Wave),
        ("delete", Icon::Trash),
        ("remove from", Icon::Minus),
        ("remove dup", Icon::Minus),
        ("rename", Icon::Pencil),
        ("edit", Icon::Pencil),
        ("notes", Icon::Pencil),
        ("duplicate", Icon::Plus),
        ("new ", Icon::Plus),
        ("export", Icon::Download),
        ("import", Icon::Image),
        ("print", Icon::File),
        ("reset", Icon::Undo),
        ("save as", Icon::Plus),
        ("check", Icon::Magnifier),
        ("look for", Icon::Magnifier),
        ("refresh", Icon::Sync),
        ("clear", Icon::Off),
        ("cancel", Icon::Off),
        ("scan", Icon::Sync),
        ("move", Icon::Folder),
        ("show in", Icon::Folder),
    ];
    let lower = label.to_lowercase();
    TABLE
        .iter()
        .find(|(word, _)| lower.starts_with(word))
        .map(|&(_, icon)| icon)
}

/// A row of a right-click menu: its icon (by what it says), its text from
/// the left, as wide as the menu.
pub fn menu_item(ui: &mut Ui, label: &str) -> Response {
    let button = match menu_icon(label) {
        Some(icon) => crate::toolkit::Button::icon_text(icon, label),
        None => crate::toolkit::Button::new(label),
    };
    ui.add(button.left().text_size(11.5))
}

/// A submenu entry of a right-click menu, its own panel in the menus' look.
pub fn submenu<R>(
    ui: &mut Ui,
    label: impl Into<egui::WidgetText>,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    ui.scope(|ui| {
        // Its text starts where the other rows' do, after their icons.
        ui.spacing_mut().button_padding.x = crate::toolkit::button::ROW_TEXT_X;
        ui.menu_button(label, |ui| {
            menu_look(ui);
            add(ui)
        })
    })
    .inner
}

/// `context_menu` with the menus' common look.
pub trait StyledMenu {
    fn styled_menu(&self, add: impl FnOnce(&mut Ui));
}

impl StyledMenu for Response {
    fn styled_menu(&self, add: impl FnOnce(&mut Ui)) {
        self.context_menu(|ui| {
            menu_look(ui);
            add(ui);
        });
    }
}

/// On a touch device a menu's rows are tall enough for a finger. (A long
/// press opens these menus: egui reports it as a secondary click.)
pub fn touch_sized(ui: &mut Ui) {
    if cfg!(target_os = "ios") {
        let spacing = ui.spacing_mut();
        spacing.interact_size.y = spacing.interact_size.y.max(44.0);
        spacing.item_spacing.y = spacing.item_spacing.y.max(8.0);
        spacing.button_padding = egui::vec2(14.0, 10.0);
    }
}

fn tree_follow_id() -> egui::Id {
    egui::Id::unique("tree_follow")
}

/// This frame the tree scrolls to the row the tree encoder is on.
pub fn tree_follow(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(tree_follow_id(), on));
}

pub fn tree_following(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(tree_follow_id()))
        .unwrap_or(false)
}

fn touch_rows_id() -> egui::Id {
    egui::Id::unique("tree_touch_rows")
}

/// Draws the left pane's `rows` for a finger: every row of a level is as
/// tall as the others, with or without an arrow or a +, and they follow each
/// other without a gap. `row` is the height of a top-level row; those inside
/// a section are [`inner_row`] (see [`inner_rows`]).
pub fn touch_rows(ui: &mut Ui, row: f32, rows: impl FnOnce(&mut Ui)) {
    ui.ctx().data_mut(|d| d.insert_temp(touch_rows_id(), row));
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.spacing_mut().interact_size.y = row;
    rows(ui);
    ui.ctx().data_mut(|d| d.remove_temp::<f32>(touch_rows_id()));
}

/// The height of a row of this level while [`touch_rows`] draws the pane.
fn touch_row(ui: &Ui) -> Option<f32> {
    ui.ctx()
        .data(|d| d.get_temp::<f32>(touch_rows_id()))
        .map(|_| ui.spacing().interact_size.y)
}

/// The height of a touch row inside a section, where the many entries are.
pub fn inner_row(row: f32) -> f32 {
    (row * 0.75).round()
}

/// The rows `ui` draws from here on are a section's: on a touch screen they
/// take their own height, the same at every depth.
pub fn inner_rows(ui: &mut Ui) {
    if let Some(row) = ui.ctx().data(|d| d.get_temp::<f32>(touch_rows_id())) {
        ui.spacing_mut().interact_size.y = inner_row(row);
    }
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

/// The padding inside a left-pane entry, around its text.
const TREE_PAD: egui::Vec2 = vec2(4.0, 3.0);

/// The width of a fold arrow's slot in the left pane: the indent of one
/// level, which the arrow of a group and the room kept for it on a row
/// without an arrow both take.
pub fn tree_arrow_width(ui: &Ui) -> f32 {
    ui.spacing().indent
}

/// Room an entry leaves before its text: nothing when the entry follows an
/// arrow, the arrow's width when it has none, so the text of every row of a
/// level starts at the same x.
pub fn tree_lead(arrow_width: f32, after_arrow: bool) -> f32 {
    if after_arrow { 0.0 } else { arrow_width }
}

/// Where the text of an entry starts: its left edge, the room kept before
/// it, the padding and the mark's width.
pub fn tree_text_x(left: f32, lead: f32, mark: f32) -> f32 {
    left + lead + TREE_PAD.x + mark
}

/// How far an arrow's centre lies left of the text of the entry after it
/// (past the entry's icon: every entry of the pane has one).
#[cfg(test)]
pub fn tree_arrow_centre_gap(arrow_width: f32) -> f32 {
    arrow_width / 2.0 + TREE_PAD.x + 2.0 * ICON_HALF + ICON_GAP
}

/// An entry of the browser's left pane without an arrow: `icon`, its text,
/// and when selected a blue bar across the whole pane; a fainter blue one
/// under the pointer. Its text starts where that of a row with an arrow
/// does.
pub fn tree_item_with(
    ui: &mut Ui,
    selected: bool,
    icon: Icon,
    text: impl Into<egui::WidgetText>,
) -> Response {
    let lead = tree_lead(tree_arrow_width(ui), false);
    let mark = Some(Mark::Icon(icon));
    tree_row(
        ui,
        selected && tree_lists(ui),
        mark,
        Work::default(),
        lead,
        text,
    )
}

/// The entry that follows a fold arrow on the same row: `icon`, its text.
pub fn tree_head_item_with(
    ui: &mut Ui,
    selected: bool,
    icon: Icon,
    text: impl Into<egui::WidgetText>,
) -> Response {
    let lead = tree_lead(tree_arrow_width(ui), true);
    let mark = Some(Mark::Icon(icon));
    tree_row(
        ui,
        selected && tree_lists(ui),
        mark,
        Work::default(),
        lead,
        text,
    )
}

/// The entry that follows a fold arrow and only opens and closes its fold:
/// `mark`, its text, and what goes on behind it.
pub fn tree_head_item_mark(
    ui: &mut Ui,
    mark: Option<Mark<'_>>,
    work: Work,
    text: impl Into<egui::WidgetText>,
) -> Response {
    let lead = tree_lead(tree_arrow_width(ui), true);
    tree_row(ui, false, mark, work, lead, text)
}

/// Whether the pane shows its lists (an add-on page open lights none).
fn tree_lists(ui: &Ui) -> bool {
    ui.ctx()
        .data(|d| d.get_temp::<(egui::Rangef, bool)>(tree_pane_id()))
        .is_none_or(|(_, lists)| lists)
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
    tree_item_mark(ui, selected, icon.map(Mark::Icon), Work::default(), text)
}

/// What a left-pane entry shows before its text.
#[derive(Debug, Clone, Copy)]
pub enum Mark<'a> {
    Icon(Icon),
    Picture(&'a Picture),
}

/// What goes on behind a left-pane entry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Work {
    /// Its job runs: the mark is in the accent's ink, unless the entry is
    /// selected and its bar is the accent already.
    pub running: bool,
    /// Work under way or waiting for the user: a dot after the name.
    pub dot: bool,
}

/// The radius of the dot after a left-pane entry's name, and its distance
/// from the name.
const WORK_DOT: f32 = 4.0;
const WORK_GAP: f32 = 7.0;

/// [`tree_item_icon`] with any mark, and what goes on behind it.
pub fn tree_item_mark(
    ui: &mut Ui,
    selected: bool,
    icon: Option<Mark<'_>>,
    work: Work,
    text: impl Into<egui::WidgetText>,
) -> Response {
    let lead = tree_lead(tree_arrow_width(ui), false);
    tree_row(ui, selected, icon, work, lead, text)
}

fn tree_row(
    ui: &mut Ui,
    selected: bool,
    icon: Option<Mark<'_>>,
    work: Work,
    lead: f32,
    text: impl Into<egui::WidgetText>,
) -> Response {
    let pad = TREE_PAD;
    let indent = if icon.is_some() {
        2.0 * ICON_HALF + ICON_GAP
    } else {
        0.0
    };
    let dot = if work.dot {
        WORK_GAP + 2.0 * WORK_DOT
    } else {
        0.0
    };
    let galley = text.into().into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (ui.available_width() - 2.0 * pad.x - indent - lead - dot).max(0.0),
        TextStyle::Button,
    );
    let height = touch_row(ui).unwrap_or(galley.size().y + 2.0 * pad.y);
    let size = vec2(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if selected && tree_following(ui.ctx()) {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
    if ui.is_rect_visible(rect) {
        let visuals = ui.visuals();
        let pane = ui
            .ctx()
            .data(|d| d.get_temp::<(egui::Rangef, bool)>(tree_pane_id()))
            .map_or_else(|| rect.x_range(), |(span, _)| span);
        // On a touch screen the bar ends where a + as tall as it starts.
        let right = touch_row(ui).map_or(pane.max, |_| rect.right());
        let bar = Rect::from_x_y_ranges(pane.min..=right, rect.y_range());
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
        let lit = if selected { colour } else { theme.accent_ink };
        let ink = if work.running { lit } else { colour };
        let c = pos2(rect.left() + lead + pad.x + ICON_HALF, rect.center().y);
        match icon {
            Some(Mark::Icon(icon)) => paint_icon(ui.painter(), c, icon, ink),
            Some(Mark::Picture(picture)) => {
                paint_picture(ui.painter(), c, ICON_HALF, picture, ink);
            }
            None => {}
        }
        let at = pos2(
            tree_text_x(rect.left(), lead, indent),
            rect.center().y - galley.size().y / 2.0,
        );
        if work.dot {
            let x = at.x + galley.size().x + WORK_GAP + WORK_DOT;
            let c = pos2(x, rect.center().y);
            ui.painter().circle_filled(c, WORK_DOT, lit);
        }
        ui.painter().galley(at, galley, colour);
    }
    response
}

/// Draws `icon` at the right end of the left-pane entry `row`, in the
/// entry's text colour: a mark after its name (a shared collection).
pub fn tree_trailing_icon(ui: &Ui, row: &Response, icon: Icon) {
    if !ui.is_rect_visible(row.rect) {
        return;
    }
    let colour = if row.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let c = pos2(
        row.rect.right() - TREE_PAD.x - ICON_HALF,
        row.rect.center().y,
    );
    paint_icon(ui.painter(), c, icon, colour);
}

/// The share of a meter lit at `level`: 48 dB from its start to full scale.
pub fn meter_share(level: f32) -> f32 {
    let db = 20.0 * level.max(1e-6).log10();
    ((db + 48.0) / 48.0).clamp(0.0, 1.0)
}

/// A level meter rising in `length` points, one 4-point bar per level.
pub fn meter(ui: &mut Ui, levels: &[f32], length: f32) -> Response {
    meter_along(ui, levels, length, (false, 4.0, 2.0))
}

/// The meter with bars `bar` points thick (a phone's strip).
pub fn meter_wide(ui: &mut Ui, levels: &[f32], length: f32, bar: f32) -> Response {
    meter_along(ui, levels, length, (false, bar, 2.0))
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
        let lit = (meter_share(level) * segments as f32).ceil() as usize;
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
    let text = column_head_text(&theme::get(ui.ctx()), name, sorted);
    ui.add(egui::Label::new(text).selectable(false))
}

/// The text of a column header, as [`column_head`] draws it.
pub fn column_head_text(t: &theme::Theme, name: &str, sorted: Sorted) -> RichText {
    let (arrow, color) = match sorted {
        Sorted::First(true) => (" ▲", crate::toolkit::ink::Ink::Accent.color()),
        Sorted::First(false) => (" ▼", crate::toolkit::ink::Ink::Accent.color()),
        Sorted::Then(true) => (" △", t.text_dim),
        Sorted::Then(false) => (" ▽", t.text_dim),
        Sorted::No => ("", t.text_dim),
    };
    RichText::new(format!("{}{arrow}", name.to_uppercase()))
        .size(Type::SMALL)
        .strong()
        .color(color)
}

/// A section caption of the browser's left pane that folds its section: a
/// click on the arrow or the caption opens or closes it, kept between runs.
/// Returns whether the section is open, and the caption (a drop target).
pub fn fold_caption(ui: &mut Ui, key: &str, icon: Icon, text: &str) -> (bool, Response) {
    fold_caption_forced(ui, key, icon, text, None)
}

/// [`fold_caption`] that a controller may have opened or closed (`forced`).
pub fn fold_caption_forced(
    ui: &mut Ui,
    key: &str,
    icon: Icon,
    text: &str,
    forced: Option<bool>,
) -> (bool, Response) {
    // One row whatever the layout it is drawn in: in a top-down one its
    // arrow, icon and text would each take a line of their own.
    ui.horizontal(|ui| {
        let id = fold_id(key);
        let mut open = fold_state(ui, id, forced);
        let (arrow, hit) = arrow_slot(ui);
        ui.add_space(TREE_PAD.x);
        // The ink of the pane's other rows.
        let ink = ui.visuals().text_color();
        let response = caption_with(ui, icon, text, ink).interact(Sense::click());
        if hit.clicked() || response.clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_persisted(id, open));
        }
        paint_fold_arrow(ui, arrow, open);
        (
            open,
            response.on_hover_text(crate::i18n::tr("Click to open or close")),
        )
    })
    .inner
}

/// `icon` in its slot (as a row's), then the caption `text`; the icon in
/// the caption's ink. Returns the caption's text.
fn caption_with(ui: &mut Ui, icon: Icon, text: &str, ink: Color32) -> Response {
    let spacing = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 0.0;
    let (slot, _) = ui.allocate_exact_size(
        vec2(2.0 * ICON_HALF + ICON_GAP, FOLD_ARROW_HEIGHT),
        Sense::hover(),
    );
    ui.spacing_mut().item_spacing.x = spacing;
    let label = hud_label(ui, text, 10.0, ink);
    let c = pos2(slot.left() + ICON_HALF, label.rect.center().y);
    paint_icon(ui.painter(), c, icon, ink);
    label
}

/// A row of the browser's left pane with a + at its right end, as the
/// Collection, PLAYLISTS and FOLDERS rows have it: `left` fills the row up
/// to the +, whose click is its own. `hint` names the + (none: no + at all).
pub fn plus_row<R>(
    ui: &mut Ui,
    hint: Option<&str>,
    left: impl FnOnce(&mut Ui) -> R,
) -> (R, Option<Response>) {
    let row = touch_row(ui);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let add = |ui: &mut Ui, hint| match row {
                // On a touch screen the + is as tall as its row.
                Some(row) => crate::toolkit::button::fill_size(ui, egui::Vec2::splat(row), |ui| {
                    crate::toolkit::add_button(ui, hint)
                }),
                None => crate::toolkit::add_button(ui, hint),
            };
            let plus = hint.map(|hint| theme::accent_hover(ui, |ui| add(ui, hint)));
            let inner = ui
                .with_layout(egui::Layout::left_to_right(egui::Align::Center), left)
                .inner;
            (inner, plus)
        })
        .inner
    })
    .inner
}

/// The fold arrow alone, for a row whose label does something else: only
/// a click on the arrow opens or closes the section (kept between runs).
/// Returns whether the section is open, and the arrow's hit area.
pub fn fold_arrow(ui: &mut Ui, key: &str, forced: Option<bool>) -> (bool, Response) {
    let id = fold_id(key);
    let mut open = fold_state(ui, id, forced);
    let (arrow, hit) = arrow_slot(ui);
    if hit.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_persisted(id, open));
    }
    paint_fold_arrow(ui, arrow, open);
    (
        open,
        hit.on_hover_text(crate::i18n::tr("Click to open or close")),
    )
}

/// The height of a fold arrow's hit area.
const FOLD_ARROW_HEIGHT: f32 = 10.0;

/// The slot of a fold arrow on a row: [`tree_arrow_width`] wide, with
/// nothing between it and what follows.
fn arrow_slot(ui: &mut Ui) -> (Rect, Response) {
    let height = touch_row(ui).unwrap_or(FOLD_ARROW_HEIGHT);
    let size = vec2(tree_arrow_width(ui), height);
    let spacing = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 0.0;
    let slot = ui.allocate_exact_size(size, Sense::click());
    ui.spacing_mut().item_spacing.x = spacing;
    slot
}

fn fold_id(key: &str) -> egui::Id {
    egui::Id::unique(("fold_caption", key))
}

/// A fold's saved state (open when never saved); `forced` replaces it and
/// is saved.
fn fold_state(ui: &mut Ui, id: egui::Id, forced: Option<bool>) -> bool {
    let mut open = ui.data_mut(|d| *d.get_persisted_mut_or(id, true));
    if let Some(now) = forced {
        open = now;
        ui.data_mut(|d| d.insert_persisted(id, open));
    }
    open
}

/// The arrow of a fold in `slot`: down while open, right while closed.
fn paint_fold_arrow(ui: &Ui, slot: Rect, open: bool) {
    paint_arrow_in(ui, slot, open, ui.visuals().text_color());
}

/// The arrow of a fold that egui draws left of a header sits under the
/// selected bar of the header's row: this draws it again on top, in the
/// selected row's ink. `row` is the header's row, which starts right after
/// the arrow's slot.
pub fn arrow_over_selected_bar(ui: &Ui, row: &Response, open: bool, selected: bool) {
    let slot = Rect::from_min_max(
        pos2(row.rect.left() - tree_arrow_width(ui), row.rect.top()),
        pos2(row.rect.left(), row.rect.bottom()),
    );
    arrow_over_selected_bar_in(ui, slot, open, selected);
}

/// [`arrow_over_selected_bar`] for an arrow whose slot is known (`slot`),
/// as a toggle button's. The bar is lit only while the pane shows its lists.
pub fn arrow_over_selected_bar_in(ui: &Ui, slot: Rect, open: bool, selected: bool) {
    if selected && tree_lists(ui) {
        paint_arrow_in(ui, slot, open, ui.visuals().strong_text_color());
    }
}

/// The triangle egui draws left of a collapsing header, at its size and
/// place in `slot`: every arrow of the pane is this one.
fn paint_arrow_in(ui: &Ui, slot: Rect, open: bool, ink: Color32) {
    let side = ui.spacing().icon_width_inner * 0.75;
    let rect = Rect::from_center_size(slot.center(), egui::Vec2::splat(side));
    let turn = if open {
        0.0
    } else {
        -std::f32::consts::FRAC_PI_2
    };
    ui.painter()
        .add(egui::Shape::rotated_triangle(rect, turn, ink));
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
    let lit = crate::toolkit::ink::Ink::Accent.color();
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

/// A mode button with a running time in its text: as wide as with the text
/// `widest`, so nothing beside it moves.
pub fn toggle_steady(
    ui: &mut Ui,
    (text, widest): (&str, &str),
    on: bool,
    color: Color32,
) -> Response {
    let wide = crate::toolkit::button::width(ui, widest, TOGGLE_TEXT);
    ui.add(
        crate::toolkit::Button::new(text)
            .steady(widest)
            .lit(on)
            .color(color)
            .text_size(TOGGLE_TEXT)
            .size(vec2(wide, TOGGLE_HEIGHT)),
    )
}

/// A mode button showing an icon, the size of the bar's other icon
/// buttons.
pub fn icon_toggle(ui: &mut Ui, icon: crate::toolkit::Icon, on: bool, color: Color32) -> Response {
    ui.add(
        crate::toolkit::Button::icon(icon)
            .lit(on)
            .color(color)
            .size(vec2(30.0, TOGGLE_HEIGHT)),
    )
}

/// A mode button of a given width.
pub fn toggle_sized(ui: &mut Ui, text: &str, on: bool, color: Color32, width: f32) -> Response {
    ui.add(
        crate::toolkit::Button::new(text)
            .state(if on { Lit::On } else { Lit::Off })
            .color(color)
            .text_size(TOGGLE_TEXT)
            .size(vec2(width, TOGGLE_HEIGHT)),
    )
}

/// A mode button in the toolkit look (see `toolkit::Button`).
pub fn toggle_lit(ui: &mut Ui, text: &str, lit: Lit, color: Color32) -> Response {
    let size = vec2(
        crate::toolkit::button::width(ui, text, TOGGLE_TEXT),
        TOGGLE_HEIGHT,
    );
    ui.add(
        crate::toolkit::Button::new(text)
            .state(lit)
            .color(color)
            .text_size(TOGGLE_TEXT)
            .size(size),
    )
}

const TOGGLE_TEXT: f32 = 11.5;
/// The height of a mode button (`toggle`, `icon_toggle`, `toggle_sized`).
pub const TOGGLE_HEIGHT: f32 = 22.0;

/// The `T` let go over `response` this frame. Every drop target takes its
/// payload through here: egui's own `dnd_release_payload` throws away a
/// payload of another type, so the target it was meant for gets nothing.
pub fn released<T: std::any::Any + Send + Sync>(response: &Response) -> Option<Arc<T>> {
    egui::DragAndDrop::has_payload_of_type::<T>(&response.ctx)
        .then(|| response.dnd_release_payload::<T>())
        .flatten()
}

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

const CELL: Vec2 = if cfg!(target_os = "ios") {
    vec2(30.0, 30.0)
} else {
    vec2(19.0, 17.0)
};
/// How wide `toggle_grid` is, and how tall each of its rows.
pub const TOGGLE_GRID_WIDTH: f32 = CELL.x * 2.0;
pub const TOGGLE_GRID_ROW: f32 = CELL.y;

/// Where cell `n` of a `toggle_grid` drawn at `grid` is: two to a row,
/// left to right, then down.
pub fn toggle_grid_cell(grid: Rect, n: usize) -> Rect {
    Rect::from_min_size(
        grid.min + vec2(CELL.x * (n % 2) as f32, CELL.y * (n / 2) as f32),
        CELL,
    )
}

/// A grid of numbered toggles, two to a row; the one clicked, and where
/// the grid was drawn (its cells: [`toggle_grid_cell`]).
pub fn toggle_grid(
    ui: &mut Ui,
    states: &[bool],
    color: Color32,
    hint: &str,
) -> (Option<usize>, Rect) {
    let p = crate::toolkit::palette();
    let rows = states.len().div_ceil(2);
    let (rect, area) =
        ui.allocate_exact_size(vec2(CELL.x * 2.0, CELL.y * rows as f32), Sense::hover());
    let painter = ui.painter_at(rect.expand(1.0));
    painter.rect_filled(rect, 0.0, p.well);
    let mut clicked = None;
    for (n, &on) in states.iter().enumerate() {
        let cell = toggle_grid_cell(rect, n);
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
            crate::toolkit::digits(Type::CAPTION),
            ink,
        );
        if response.clicked() {
            clicked = Some(n);
        }
    }
    (clicked, rect)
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
    // A finger is wider than the lamp: the touch area reaches past it.
    let reach = if cfg!(target_os = "ios") {
        DOT * 0.4
    } else {
        0.0
    };
    let response = ui.interact(rect.expand(reach), ui.next_auto_id(), Sense::click());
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
    let radius = if cfg!(target_os = "ios") {
        DOT * 0.4
    } else {
        DOT * 0.3
    };
    ui.painter().circle_filled(rect.center(), radius, fill);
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
    let mut job =
        LayoutJob::simple_singleline(text.to_owned(), FontId::monospace(Type::SMALL), color);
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

/// A divider the user drags sideways to resize the pane on its left: the
/// width it gives back, kept within `range`.
/// `covered`: a part of the edge other controls stand on (its own clicks
/// are theirs): the edge neither lights up nor starts a drag there.
pub fn resize_handle(
    ui: &mut Ui,
    width: f32,
    range: std::ops::RangeInclusive<f32>,
    covered: Option<Rect>,
) -> f32 {
    let t = theme::get(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        vec2(DIVIDER_WIDTH, ui.available_height()),
        Sense::click_and_drag(),
    );
    let pointer = ui.ctx().pointer_latest_pos();
    let under_cover = pointer.is_some_and(|p| covered.is_some_and(|c| c.contains(p)));
    let started_under_cover = ui
        .ctx()
        .input(|i| i.pointer.press_origin())
        .is_some_and(|p| covered.is_some_and(|c| c.contains(p)));
    let dragged = response.dragged() && !started_under_cover;
    let active = (response.hovered() && !under_cover) || dragged;
    if active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let colour = if active { t.accent } else { t.border };
    ui.painter().line_segment(
        [rect.center_top(), rect.center_bottom()],
        Stroke::new(1.0, colour),
    );
    if dragged {
        (width + response.drag_delta().x).clamp(*range.start(), *range.end())
    } else {
        width
    }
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
    fn a_row_without_an_arrow_starts_its_text_where_one_with_an_arrow_does() {
        let (left, arrow) = (10.0, 18.0);
        let with_arrow = tree_text_x(left + arrow, tree_lead(arrow, true), 0.0);
        let without = tree_text_x(left, tree_lead(arrow, false), 0.0);
        assert_eq!(with_arrow, without);
        let marked = tree_text_x(left + arrow, tree_lead(arrow, true), 14.0);
        assert_eq!(marked, tree_text_x(left, tree_lead(arrow, false), 14.0));
        assert_eq!(tree_arrow_centre_gap(arrow), 32.0);
    }

    #[test]
    fn a_fold_caption_is_one_row_in_a_top_down_layout() {
        let ctx = egui::Context::default();
        let (mut caption, mut drawn, mut row) = (Rect::NOTHING, Rect::NOTHING, 0.0);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                row = ui.spacing().interact_size.y;
                let shown =
                    ui.vertical(|ui| fold_caption(ui, "test caption", Icon::Folder, "CAPTION"));
                caption = shown.inner.1.rect;
                drawn = shown.response.rect;
            });
        });
        out.textures_delta.clear();
        assert!(
            drawn.height() <= row.max(caption.height()) + 0.5,
            "the caption takes {} for a text {} tall in rows {row} tall",
            drawn.height(),
            caption.height()
        );
        assert!(
            caption.left() > drawn.left() + 1.0,
            "the arrow and icon come before the text"
        );
    }

    #[test]
    fn toggle_grid_cells_go_two_to_a_row_and_fill_the_grid() {
        let grid = Rect::from_min_size(pos2(10.0, 20.0), vec2(TOGGLE_GRID_WIDTH, CELL.y * 2.0));
        let cells: Vec<Rect> = (0..4).map(|n| toggle_grid_cell(grid, n)).collect();
        assert_eq!(cells[0].min, grid.min);
        assert_eq!(cells[1].left(), cells[0].right());
        assert_eq!(cells[1].top(), cells[0].top());
        assert_eq!(cells[2].left(), cells[0].left());
        assert_eq!(cells[2].top(), cells[0].bottom());
        assert_eq!(cells[3].max, grid.max);
    }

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
