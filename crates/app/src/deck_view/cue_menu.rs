//! The menu of one cue point, the same from a hotcue pad, a mark on the
//! waveforms and a row of the cue list: its name, its type, the pad it is
//! on, delete. Like the app's other right-click panels it shows every
//! choice at once, in columns side by side, one button with an icon per
//! choice, no submenus. Each choice is one edit (one undo step); a name
//! typed in is taken on Enter or when the menu closes (Escape drops it).

use eframe::egui::{
    self, Align, Align2, Id, Key, Layout, Popup, PopupAnchor, PopupCloseBehavior, PopupKind, Pos2,
    Rect, Response, TextEdit, Ui, pos2, vec2,
};
use fades_engine::{CueKind, HOTCUES};
use fades_library::CuePoint;

use super::DeckView;
use super::layout_menu::{GROUP_GAP, MIN_COLUMN, ROW, ROW_GAP, TEXT};
use crate::cue_list::CueEdit;
use crate::i18n::tr;
use crate::toolkit::button::{ICON_GAP, ICON_HALF, PADDING};
use crate::toolkit::{self, Icon, Lit};
use crate::{cue_look, theme, waveform};

/// The open menu: which cue, where, and the name being typed.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CueMenu {
    id: u32,
    at: Pos2,
    name: String,
    /// The name the cue had, or the one last taken.
    taken: String,
}

impl DeckView {
    /// Opens the menu of cue `id` (in the deck's list) at the pointer.
    pub(super) fn open_cue_menu(&mut self, ctx: &egui::Context, id: u32) {
        let Some(cue) = self.cues().and_then(|l| l.get(id)) else {
            return;
        };
        let at = ctx
            .pointer_interact_pos()
            .or_else(|| ctx.pointer_hover_pos())
            .unwrap_or_default();
        self.cue_menu = Some(CueMenu {
            id,
            at,
            name: cue.name.clone(),
            taken: cue.name.clone(),
        });
        Popup::open_id(ctx, self.cue_menu_id());
    }

    /// The cue whose menu is open.
    #[cfg(test)]
    pub(crate) fn cue_menu_for(&self) -> Option<u32> {
        self.cue_menu.as_ref().map(|m| m.id)
    }

    /// The edits the cue menu made since the last call.
    /// Counts one more hotcue set sent to the engine: its number.
    pub(crate) fn next_hotcue_set(&mut self) -> u64 {
        self.hotcue_sets += 1;
        self.hotcue_sets
    }

    /// The number of the last hotcue set sent to the engine.
    pub(crate) fn hotcue_sets(&self) -> u64 {
        self.hotcue_sets
    }

    pub(crate) fn take_cue_edits(&mut self) -> Vec<(u32, CueEdit)> {
        std::mem::take(&mut self.cue_edits)
    }

    fn cue_menu_id(&self) -> Id {
        Id::unique(("cue menu", self.index))
    }

    /// Draws the open cue menu over the deck.
    pub(super) fn cue_menu(&mut self, ui: &Ui) {
        let Some(mut menu) = self.cue_menu.take() else {
            return;
        };
        let popup = self.cue_menu_id();
        let Some(cue) = self.cues().and_then(|l| l.get(menu.id)).cloned() else {
            Popup::close_id(ui.ctx(), popup);
            return;
        };
        let mut edit = None;
        let mut entered = false;
        let shown = Popup::new(
            popup,
            ui.ctx().clone(),
            PopupAnchor::Position(menu.at),
            ui.layer_id(),
        )
        .kind(PopupKind::Menu)
        .layout(Layout::top_down_justified(Align::Min))
        .style(egui::containers::menu::menu_style)
        .open_memory(None)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| entered = contents(ui, &cue, &mut menu.name, &mut edit));
        let closing = shown.as_ref().is_none_or(|s| s.response.should_close());
        // Escape closes the menu and drops the name typed.
        let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
        let name = menu.name.trim().to_owned();
        if (entered || closing) && !cancelled && name != menu.taken {
            self.cue_edits
                .push((menu.id, CueEdit::Rename(name.clone())));
            menu.taken = name;
        }
        if let Some(edit) = edit {
            self.cue_edits.push((menu.id, edit));
        }
        if entered {
            Popup::close_id(ui.ctx(), popup);
        } else if !closing {
            self.cue_menu = Some(menu);
        }
    }
}

/// A button of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    /// Gives the cue this type.
    Type(CueKind),
    /// Puts the cue on this pad; `None` makes it a memory cue.
    Pad(Option<usize>),
    Delete,
}

/// How a group lays its buttons out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// One button under the other, as wide as the column.
    Down,
    /// Small buttons side by side, in rows: the pad numbers.
    Across,
}

/// A part of a column.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    /// The field to type the cue's name in, under its caption.
    Name,
    /// Buttons, under their caption if they have one.
    Group {
        caption: Option<&'static str>,
        flow: Flow,
        choices: Vec<Choice>,
    },
}

/// What a button shows before its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Icon(Icon),
    /// The type's own tag, in its colour, as the pads, the marks and the
    /// cue list show it.
    Tag(CueKind),
}

/// The width of the name field's column.
const NAME_WIDTH: f32 = 150.0;
/// The width of a pad number's button.
const SMALL: f32 = 22.0;
/// The pad numbers in a row: two rows, like the pads.
const PADS_ACROSS: usize = 4;
/// The side of a type's tag.
const TAG: f32 = 10.0;

fn group(caption: Option<&'static str>, flow: Flow, choices: Vec<Choice>) -> Part {
    Part::Group {
        caption,
        flow,
        choices,
    }
}

/// The menu's columns, left to right, for a cue of type `kind`: its name
/// and delete, its type, its pad. A grid marker's type shows first, lit
/// but off: it is not offered.
fn columns(kind: CueKind) -> Vec<Vec<Part>> {
    let grid = (kind == CueKind::Grid).then_some(Choice::Type(CueKind::Grid));
    let types = grid
        .into_iter()
        .chain(cue_look::OFFERED.map(Choice::Type))
        .collect();
    let pads = (0..HOTCUES).map(|slot| Choice::Pad(Some(slot))).collect();
    vec![
        vec![
            Part::Name,
            group(Some("Cue"), Flow::Down, vec![Choice::Delete]),
        ],
        vec![group(Some("Type"), Flow::Down, types)],
        vec![
            group(Some("Pad"), Flow::Down, vec![Choice::Pad(None)]),
            group(None, Flow::Across, pads),
        ],
    ]
}

impl Choice {
    fn label(self) -> String {
        match self {
            Self::Type(kind) => cue_look::type_name(kind).to_owned(),
            Self::Pad(None) => tr("None (memory cue)").to_owned(),
            Self::Pad(Some(slot)) => (slot + 1).to_string(),
            Self::Delete => tr("Delete").to_owned(),
        }
    }

    /// What shows before the text; a pad number has nothing.
    fn mark(self) -> Option<Mark> {
        match self {
            Self::Type(kind) => Some(Mark::Tag(kind)),
            Self::Pad(None) => Some(Mark::Icon(Icon::Off)),
            Self::Pad(Some(_)) => None,
            Self::Delete => Some(Mark::Icon(Icon::Trash)),
        }
    }

    /// Whether it is what the cue of type `kind` on pad `pad` is now.
    fn lit(self, kind: CueKind, pad: Option<usize>) -> bool {
        match self {
            Self::Type(k) => k == kind,
            Self::Pad(p) => p == pad,
            Self::Delete => false,
        }
    }

    /// The edit a click makes; none for a grid marker's type.
    fn edit(self) -> Option<CueEdit> {
        match self {
            Self::Type(CueKind::Grid) => None,
            Self::Type(kind) => Some(CueEdit::Type(kind)),
            Self::Pad(pad) => Some(CueEdit::Pad(pad)),
            Self::Delete => Some(CueEdit::Delete),
        }
    }
}

/// The menu for `cue`, its columns side by side with a line between them:
/// whether Enter took the `name` typed.
fn contents(ui: &mut Ui, cue: &CuePoint, name: &mut String, edit: &mut Option<CueEdit>) -> bool {
    let kind = CueKind::from(cue.kind);
    let mut entered = false;
    ui.horizontal_top(|ui| {
        for (n, column) in columns(kind).iter().enumerate() {
            if n > 0 {
                ui.separator();
            }
            ui.vertical(|ui| entered |= show_column(ui, column, cue, name, edit));
        }
    });
    entered
}

fn show_column(
    ui: &mut Ui,
    column: &[Part],
    cue: &CuePoint,
    name: &mut String,
    edit: &mut Option<CueEdit>,
) -> bool {
    ui.spacing_mut().item_spacing = vec2(ROW_GAP, ROW_GAP);
    let width = column_width(ui, column);
    ui.set_width(width);
    let mut entered = false;
    for (n, part) in column.iter().enumerate() {
        match part {
            Part::Name => entered = name_field(ui, CueKind::from(cue.kind), name),
            Part::Group {
                caption,
                flow,
                choices,
            } => {
                if let Some(caption) = caption {
                    if n > 0 {
                        ui.add_space(GROUP_GAP);
                    }
                    crate::toolkit::text::caption(ui, tr(caption));
                }
                show_group(ui, *flow, choices, cue, width, edit);
            }
        }
    }
    entered
}

/// The name field under its caption: whether Enter took the name typed.
fn name_field(ui: &mut Ui, kind: CueKind, name: &mut String) -> bool {
    crate::toolkit::text::caption(ui, tr("Name"));
    let field = ui.add(
        TextEdit::singleline(name)
            .hint_text(cue_look::type_word(kind))
            .desired_width(NAME_WIDTH),
    );
    field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

fn show_group(
    ui: &mut Ui,
    flow: Flow,
    choices: &[Choice],
    cue: &CuePoint,
    width: f32,
    edit: &mut Option<CueEdit>,
) {
    match flow {
        Flow::Down => {
            for &choice in choices {
                choice_button(ui, choice, cue, width, edit);
            }
        }
        Flow::Across => {
            for row in choices.chunks(PADS_ACROSS) {
                ui.horizontal(|ui| {
                    for &choice in row {
                        choice_button(ui, choice, cue, SMALL, edit);
                    }
                });
            }
        }
    }
}

/// One choice's button; a click makes its edit and closes the menu.
fn choice_button(
    ui: &mut Ui,
    choice: Choice,
    cue: &CuePoint,
    width: f32,
    edit: &mut Option<CueEdit>,
) {
    let label = choice.label();
    let lit = choice.lit(CueKind::from(cue.kind), cue.hotcue.map(usize::from));
    let size = vec2(width, ROW);
    let clicked = ui
        .add_enabled_ui(choice.edit().is_some(), |ui| match choice.mark() {
            Some(Mark::Tag(kind)) => tag_button(ui, kind, &label, lit, size),
            Some(Mark::Icon(icon)) => ui.add(
                toolkit::Button::icon_text(icon, &label)
                    .lit(lit)
                    .text_size(TEXT)
                    .size(size),
            ),
            None => ui.add(
                toolkit::Button::new(&label)
                    .lit(lit)
                    .text_size(TEXT)
                    .size(size),
            ),
        })
        .inner
        .clicked();
    if clicked && let Some(choice) = choice.edit() {
        *edit = Some(choice);
        ui.close();
    }
}

/// A button with a type's tag where an icon goes, then `label`, in the
/// ink a toolkit button gives its text.
fn tag_button(ui: &mut Ui, kind: CueKind, label: &str, lit: bool, size: egui::Vec2) -> Response {
    let response = ui.add(toolkit::Button::new("").lit(lit).size(size));
    let p = toolkit::palette();
    let hovered = response.hovered();
    let ink = if !ui.is_enabled() {
        p.text_faint
    } else if lit {
        let pressed = response.is_pointer_button_down_on();
        toolkit::ink_on(toolkit::button::fill(Lit::On, p.lit, hovered, pressed))
    } else if hovered {
        p.text
    } else {
        p.text_dim
    };
    let rect = response.rect;
    let at = pos2(rect.left() + PADDING + ICON_HALF, rect.center().y);
    let painter = ui.painter_at(rect);
    let tag = Rect::from_center_size(at, vec2(TAG, TAG));
    waveform::paint_tag(&painter, tag, (kind, None), theme::cue_type(kind));
    let after = pos2(at.x + ICON_HALF + ICON_GAP, at.y);
    painter.text(after, Align2::LEFT_CENTER, label, toolkit::sans(TEXT), ink);
    response
}

/// The width of `column`: its widest button, or the name field.
fn column_width(ui: &Ui, column: &[Part]) -> f32 {
    column
        .iter()
        .map(|part| match part {
            Part::Name => NAME_WIDTH,
            Part::Group {
                flow: Flow::Down,
                choices,
                ..
            } => choices
                .iter()
                .map(|c| toolkit::button::icon_text_width(ui, &c.label(), TEXT))
                .fold(0.0, f32::max),
            Part::Group {
                flow: Flow::Across,
                choices,
                ..
            } => {
                let across = choices.len().min(PADS_ACROSS) as f32;
                across * SMALL + (across - 1.0).max(0.0) * ROW_GAP
            }
        })
        .fold(MIN_COLUMN, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices(column: &[Part]) -> Vec<Choice> {
        column
            .iter()
            .flat_map(|part| match part {
                Part::Group { choices, .. } => choices.clone(),
                Part::Name => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn every_choice_shows_at_once_in_three_columns() {
        let columns = columns(CueKind::Cue);
        assert_eq!(columns.len(), 3, "name, type, pad");
        assert_eq!(columns[0][0], Part::Name);
        assert_eq!(choices(&columns[0]), [Choice::Delete]);
        let types: Vec<Choice> = cue_look::OFFERED.map(Choice::Type).to_vec();
        assert_eq!(choices(&columns[1]), types);
        let pads: Vec<Choice> = std::iter::once(None)
            .chain((0..HOTCUES).map(Some))
            .map(Choice::Pad)
            .collect();
        assert_eq!(choices(&columns[2]), pads);
    }

    #[test]
    fn a_grid_marker_shows_its_type_but_cannot_pick_it_back() {
        let types = choices(&columns(CueKind::Grid)[1]);
        assert_eq!(types[0], Choice::Type(CueKind::Grid));
        assert!(types[0].lit(CueKind::Grid, None));
        assert_eq!(types[0].edit(), None);
        assert_eq!(types.len(), cue_look::OFFERED.len() + 1);
    }

    #[test]
    fn every_button_but_a_pad_number_has_an_icon() {
        for choice in columns(CueKind::Loop).iter().flat_map(|c| choices(c)) {
            let number = matches!(choice, Choice::Pad(Some(_)));
            assert_eq!(choice.mark().is_none(), number, "{choice:?}");
        }
    }

    #[test]
    fn the_cue_s_type_and_pad_are_lit_and_each_choice_is_its_edit() {
        let (kind, pad) = (CueKind::Loop, Some(2));
        assert!(Choice::Type(CueKind::Loop).lit(kind, pad));
        assert!(!Choice::Type(CueKind::Cue).lit(kind, pad));
        assert!(Choice::Pad(Some(2)).lit(kind, pad));
        assert!(!Choice::Pad(None).lit(kind, pad));
        assert!(Choice::Pad(None).lit(kind, None));
        assert!(!Choice::Delete.lit(kind, pad));
        assert_eq!(
            Choice::Type(CueKind::Drop).edit(),
            Some(CueEdit::Type(CueKind::Drop))
        );
        assert_eq!(Choice::Pad(Some(7)).edit(), Some(CueEdit::Pad(Some(7))));
        assert_eq!(Choice::Pad(None).edit(), Some(CueEdit::Pad(None)));
        assert_eq!(Choice::Delete.edit(), Some(CueEdit::Delete));
        assert_eq!(Choice::Pad(Some(0)).label(), "1");
    }
}
