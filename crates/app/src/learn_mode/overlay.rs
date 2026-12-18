//! Learn mode drawn over the whole window at the end of the frame: the
//! interface in black and white, an outline on every control that can be
//! mapped (yellow when mapped), a bar at the bottom with what to do next
//! and the modifier picker, the pointer's hint and the right-click mapping
//! panel. The overlay takes every click and drag, so nothing under it
//! moves while learning; the buttons that change the page get theirs back
//! ([`live`]), and Done glows in the settings button's place.

use eframe::egui::{
    self, Align, Id, Key, Layout, Modifiers, Order, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    vec2,
};
use fades_control::Action;
use fades_control::modifier::MAX;
use fades_control::screen_learn::{ModifierPick, Stage};

use super::details::{self, Edit};
use super::{Target, YELLOW, grey, live, look, outline, target_at};
use crate::controls::Controls;
use crate::deck_view::layout_menu::{ROW_GAP, panel_button};
use crate::i18n::tr;
use crate::select::select;
use crate::toolkit::Icon;
use crate::{menu_columns, repaint, theme, toolkit, widgets};

/// What the overlay keeps from one frame to the next.
#[derive(Debug, Default)]
pub(crate) struct View {
    /// The control whose mapping panel is open.
    details: Option<Action>,
    /// Which of its mappings the panel shows.
    shown: usize,
    /// The script typed for the mapping shown.
    draft: Option<details::Draft>,
    /// The controls named in the last frame drawn in learn mode.
    #[cfg(test)]
    pub targets: Vec<Target>,
}

/// The bar's height and its room from the window's bottom edge.
const BAR_HEIGHT: f32 = 30.0;
const BAR_MARGIN: f32 = 4.0;
/// The widest the bar gets.
const BAR_WIDTH: f32 = 900.0;

/// How long Done's glow takes to come and go, in seconds.
const GLOW_PERIOD: f64 = 1.6;
/// How far Done's glow reaches.
const GLOW_REACH: u8 = 16;

/// The line in the bar: what to do now; a `touch` screen has no Esc and no
/// right-click.
pub(crate) fn status(stage: &Stage, touch: bool) -> String {
    match stage {
        Stage::Picking if touch => tr("Tap a control to map it · hold it: its mapping").to_owned(),
        Stage::Picking => {
            tr("Click a control to map it · right-click: its mapping · Esc: leave").to_owned()
        }
        Stage::Armed(learn) => format!(
            "{} {} · {}",
            tr("Move a control on the controller for"),
            learn.action.label(),
            if touch {
                tr("tap it again: cancel")
            } else {
                tr("Esc: cancel")
            }
        ),
        Stage::Captured { action, input } => format!(
            "{input} → {} · {}",
            action.label(),
            if touch {
                tr("tap another control")
            } else {
                tr("click another control")
            }
        ),
    }
}

/// The modifier picker's text for `pick`.
pub(crate) fn pick_text(pick: ModifierPick) -> String {
    match pick {
        ModifierPick::Auto => tr("Modifier: as held").to_owned(),
        ModifierPick::None => tr("No modifier").to_owned(),
        ModifierPick::Layer(m, 0) => format!("M{} {}", m + 1, tr("not held")),
        ModifierPick::Layer(m, MAX) => format!("M{} {}", m + 1, tr("held")),
        ModifierPick::Layer(m, v) => format!("M{} {} {v}", m + 1, tr("at")),
    }
}

/// Draws learn mode over the frame and answers its clicks and keys;
/// nothing while it is off.
pub(crate) fn show(
    ctx: &egui::Context,
    controls: &mut Controls,
    view: &mut View,
    targets: &[Target],
) {
    if !controls.learning() {
        view.details = None;
        return;
    }
    // Esc closes an open list or panel first.
    if !egui::Popup::is_any_open(ctx)
        && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
    {
        controls.learn_escape();
        if !controls.learning() {
            return;
        }
    }
    #[cfg(test)]
    {
        view.targets = targets.to_vec();
    }
    grey::grey_frame(ctx);
    // The whole screen, past a phone's safe area: controls reach there too.
    let screen = ctx.viewport_rect();
    egui::Area::new(Id::unique("learn mode overlay"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .constrain_to(screen)
        .fade_in(false)
        .show(ctx, |ui| {
            let blocker = ui.interact(
                screen,
                ui.auto_id_with("learn blocker"),
                Sense::click_and_drag(),
            );
            let pointer = blocker.hover_pos().or(blocker.interact_pointer_pos());
            let hovered = pointer.and_then(|p| target_at(targets, p));
            paint_targets(ui, controls, targets, hovered);
            if blocker.clicked()
                && !pointer.is_some_and(|at| live::hand_on(ctx, at))
                && let Some(t) = hovered
            {
                controls.learn_click(t.action);
            }
            if blocker.secondary_clicked() {
                view.details = hovered.map(|t| t.action);
                view.shown = 0;
                view.draft = None;
            }
            let menu = mapping_panel(&blocker, controls, view, hovered.is_some());
            if !menu && let Some(t) = hovered {
                blocker
                    .clone()
                    .on_hover_ui_at_pointer(|ui| hint(ui, controls, t.action));
            }
            let done = live::done(ctx);
            let room = bar_room(ctx.content_rect(), done);
            let rect = bar_place(room, targets, crate::phone::on(ctx));
            bar(
                ui,
                controls,
                rect,
                done.is_some_and(|d| d.touch),
                done.is_none(),
            );
            if done.is_some_and(|d| done_button(ui, d.rect)) {
                controls.set_learning(false);
            }
        });
}

/// How strong Done's glow is at `seconds`: from 0 to 1 and back.
fn glow(seconds: f64) -> f32 {
    let turn = (seconds / GLOW_PERIOD).fract() as f32 * std::f32::consts::TAU;
    0.5 - 0.5 * turn.cos()
}

/// Done in the settings button's place, glowing: the way out of learn mode.
/// Returns whether it was pressed.
fn done_button(ui: &mut Ui, rect: Rect) -> bool {
    let accent = theme::get(ui.ctx()).accent;
    let glow = glow(ui.input(|i| i.time));
    let shadow = egui::Shadow {
        offset: [0, 0],
        blur: GLOW_REACH,
        spread: GLOW_REACH / 4,
        color: accent.gamma_multiply(0.25 + 0.75 * glow),
    };
    ui.painter()
        .add(shadow.as_shape(rect, toolkit::button::RADIUS));
    let button = toolkit::Button::new(tr("Done"))
        .lit(true)
        .color(accent.lerp_to_gamma(egui::Color32::WHITE, 0.3 * glow))
        .size(rect.size());
    repaint::Pace::After(repaint::SEPARATING_FRAME).request(ui.ctx());
    ui.put(rect, button)
        .on_hover_text(tr("Leave learn mode (Esc)"))
        .clicked()
}

/// The outline of every control: yellow when mapped, white and thick
/// while armed, a light line when free.
fn paint_targets(ui: &Ui, controls: &Controls, targets: &[Target], hovered: Option<Target>) {
    let armed = controls
        .learn_session()
        .and_then(fades_control::screen_learn::Session::armed);
    let painter = ui.painter();
    for t in targets {
        let look = look(controls.is_mapped(t.action), armed == Some(t.action));
        let (stroke, fill) = outline(look, hovered == Some(*t));
        painter.rect(t.rect, 0.0, fill, stroke, StrokeKind::Inside);
    }
}

/// The pointer's hint over a control: its name and what drives it.
fn hint(ui: &mut Ui, controls: &Controls, action: Action) {
    crate::toolkit::text::caption(ui, &action.label());
    let mappings = controls.mappings_of(action);
    if mappings.is_empty() {
        ui.label(tr(
            "Not mapped: click, then move a control on the controller",
        ));
    }
    for m in mappings.iter().filter_map(|&at| controls.mapping(at)) {
        ui.label(details::summary(m));
    }
}

/// The right-click panel of the control in `view`, opened by a
/// right-click on a control (`on_control`); returns whether it is open.
fn mapping_panel(
    blocker: &egui::Response,
    controls: &mut Controls,
    view: &mut View,
    on_control: bool,
) -> bool {
    let open = if blocker.secondary_clicked() {
        Some(egui::SetOpenCommand::Bool(on_control))
    } else if blocker.clicked() {
        Some(egui::SetOpenCommand::Bool(false))
    } else {
        None
    };
    let shown = egui::Popup::context_menu(blocker)
        .open_memory(open)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            if let Some(action) = view.details {
                mapping_columns(ui, controls, view, action);
            }
        });
    shown.is_some()
}

fn mapping_columns(ui: &mut Ui, controls: &mut Controls, view: &mut View, action: Action) {
    crate::toolkit::text::caption(ui, &action.label());
    let indices = controls.mappings_of(action);
    view.shown = view.shown.min(indices.len().saturating_sub(1));
    let (columns, edits) = {
        let mappings: Vec<_> = indices
            .iter()
            .filter_map(|&at| controls.mapping(at))
            .collect();
        details::columns(&mappings, view.shown, action.is_continuous())
    };
    let at = indices.get(view.shown).copied();
    let clicked = ui
        .horizontal_top(|ui| {
            let clicked = menu_columns::show(ui, &columns);
            if let Some(at) = at {
                ui.separator();
                ui.vertical(|ui| script_column(ui, controls, view, at));
            }
            clicked
        })
        .inner;
    let Some((c, i)) = clicked else {
        return;
    };
    match (edits[c][i], at) {
        (Edit::Show(n), _) => {
            view.shown = n;
            view.draft = None;
        }
        (Edit::Learn, _) => controls.learn_click(action),
        (Edit::Remove, Some(at)) => {
            controls.remove_mapping(at);
            view.draft = None;
        }
        (_, None) => {}
        (edit, Some(at)) => controls.edit_mapping(at, |m| details::apply(m, edit)),
    }
}

/// The width of the script box.
const SCRIPT_WIDTH: f32 = 300.0;

/// The Script column: No script, the box the script is typed in (checked
/// as it is typed, kept when it compiles) and the line under it.
fn script_column(ui: &mut Ui, controls: &mut Controls, view: &mut View, at: usize) {
    let saved = controls
        .mapping(at)
        .map_or_else(String::new, |m| m.script.clone());
    let draft = match &mut view.draft {
        Some(d) if d.at == at => d,
        slot => slot.insert(details::Draft::of(at, &saved)),
    };
    ui.spacing_mut().item_spacing.y = ROW_GAP;
    ui.set_width(SCRIPT_WIDTH);
    crate::toolkit::text::caption(ui, tr("Script"));
    let none = saved.is_empty() && draft.text.trim().is_empty();
    let clear = ui
        .add(panel_button(Icon::Off, tr("No script"), none, SCRIPT_WIDTH))
        .on_hover_text(tr("The mapping plays as set in the other columns"))
        .clicked();
    if clear {
        draft.text.clear();
    }
    let t = theme::get(ui.ctx());
    let typed = ui
        .add(
            egui::TextEdit::multiline(&mut draft.text)
                .id_salt("learn-script")
                .code_editor()
                .desired_rows(7)
                .desired_width(SCRIPT_WIDTH)
                .hint_text(tr("Rhai script, e.g. set(1.0 - event.value);")),
        )
        .changed();
    if (typed || clear)
        && let Some(keep) = draft.typed(|s| controls.check_script(s))
    {
        controls.set_script(at, &keep);
    }
    let (note, error) = details::script_note(draft, controls.script_error(at));
    let colour = if error { t.danger } else { t.text_dim };
    ui.add(egui::Label::new(egui::RichText::new(note).size(10.5).color(colour)).wrap());
}

/// Where the bar may stand: left of the column Done stands in.
fn bar_room(screen: Rect, done: Option<live::Done>) -> Rect {
    done.map_or(screen, |d| screen.with_max_x(d.rect.left() - BAR_MARGIN))
}

/// The bar's place in `room`: at the bottom, and on a phone, where it would
/// cover a whole row of controls, at the top, unless more of the `targets`
/// are there.
fn bar_place(room: Rect, targets: &[Target], phone: bool) -> Rect {
    let size = vec2(BAR_WIDTH.min(room.width() - 2.0 * BAR_MARGIN), BAR_HEIGHT);
    let from_edge = BAR_MARGIN + BAR_HEIGHT / 2.0;
    let at = |y| Rect::from_center_size(egui::pos2(room.center().x, y), size);
    let (top, bottom) = (at(room.top() + from_edge), at(room.bottom() - from_edge));
    let covered = |bar: Rect| targets.iter().filter(|t| bar.intersects(t.rect)).count();
    if phone && covered(top) <= covered(bottom) {
        top
    } else {
        bottom
    }
}

/// The bar in `rect`: LEARN, what to do now, the modifier picker and, with
/// `leave` (the screen has no Done in the settings button's place), DONE.
/// A click on it goes to nothing under it.
fn bar(ui: &mut Ui, controls: &mut Controls, rect: Rect, touch: bool, leave: bool) {
    let Some(session) = controls.learn_session() else {
        return;
    };
    let (line, pick) = (status(session.stage(), touch), session.pick);
    let t = theme::get(ui.ctx());
    ui.interact(rect, ui.auto_id_with("learn bar"), Sense::click_and_drag());
    ui.painter().rect(
        rect,
        0.0,
        t.base,
        Stroke::new(theme::BORDER, t.border_strong),
        StrokeKind::Inside,
    );
    let inner = rect.shrink2(vec2(10.0, 4.0));
    let mut row = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 10.0;
    row.label(widgets::hud_job(
        tr("LEARN"),
        11.0,
        widgets::LABEL_TRACKING,
        YELLOW,
    ));
    let mut picked = None;
    let mut done = false;
    row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        done = leave
            && ui
                .add(toolkit::Button::new(tr("DONE")))
                .on_hover_text(tr("Leave learn mode (Esc)"))
                .clicked();
        select("learn-modifier", pick_text(pick))
            .width(150.0)
            .show(ui, |ui| {
                for p in ModifierPick::all() {
                    if widgets::choice(ui, p == pick, pick_text(p)).clicked() {
                        picked = Some(p);
                    }
                }
            })
            .response
            .on_hover_text(tr(
                "The modifier layer the next control learned plays in: as held on the controller, every layer, or one modifier held",
            ));
        ui.add(egui::Label::new(egui::RichText::new(line).color(t.text)).truncate());
    });
    if let Some(p) = picked {
        controls.learn_pick(p);
    }
    if done {
        controls.set_learning(false);
    }
}

#[cfg(test)]
mod tests {
    use fades_control::{Input, Learn, MidiKind};

    use super::*;

    #[test]
    fn the_bar_says_what_to_do_at_each_step() {
        assert!(status(&Stage::Picking, false).starts_with("Click a control"));
        let volume = Action::Volume { channel: 0 };
        let armed = status(&Stage::Armed(Learn::new(volume)), false);
        assert!(armed.contains(&volume.label()), "{armed}");
        assert!(armed.contains("Esc"));
        let input = Input::Midi {
            channel: 0,
            kind: MidiKind::Cc,
            number: 7,
        };
        let captured = Stage::Captured {
            action: volume,
            input,
        };
        let done = status(&captured, false);
        assert!(done.starts_with("Ch01 CC 007 → "), "{done}");
        for stage in [Stage::Picking, Stage::Armed(Learn::new(volume)), captured] {
            let line = status(&stage, true);
            assert!(!line.contains("Esc") && !line.contains("lick"), "{line}");
        }
    }

    #[test]
    fn the_bar_goes_to_the_top_only_on_a_phone_and_where_it_covers_less() {
        let room = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 400.0));
        let target = |y| Target {
            rect: Rect::from_center_size(egui::pos2(400.0, y), vec2(20.0, 20.0)),
            action: Action::Crossfader,
        };
        let (high, low) = (target(20.0), target(380.0));
        let top = |targets: &[Target], phone| {
            let bar = bar_place(room, targets, phone);
            assert!(room.contains_rect(bar));
            bar.center().y < room.center().y
        };
        assert!(top(&[low], true));
        assert!(top(&[], true));
        assert!(!top(&[high, high, low], true));
        assert!(
            !top(&[low], false),
            "a bigger screen keeps it at the bottom"
        );
    }

    #[test]
    fn dones_glow_comes_and_goes() {
        assert!(glow(0.0) < 0.01);
        assert!(glow(GLOW_PERIOD / 2.0) > 0.99);
        assert!(glow(GLOW_PERIOD * 7.0) < 0.01);
    }

    #[test]
    fn every_modifier_choice_has_its_own_text() {
        let texts: Vec<String> = ModifierPick::all().map(pick_text).collect();
        let unique: std::collections::HashSet<&String> = texts.iter().collect();
        assert_eq!(unique.len(), texts.len());
        assert_eq!(pick_text(ModifierPick::Layer(0, MAX)), "M1 held");
        assert_eq!(pick_text(ModifierPick::Layer(2, 0)), "M3 not held");
    }
}
