//! A deck button's panel that stays open while it is used: its switches,
//! and the lists its drop-downs open, change settings without closing it.
//! It closes on a click outside it (not in one of its lists), on Esc when
//! none of its lists is open (Esc closes the list first), or on a second
//! click of its button.
//!
//! Why not egui's menu popup: egui keeps one open popup per window in its
//! memory, so a drop-down opened inside the panel took that place and the
//! panel closed; and a click in the drop-down's list, a layer of its own,
//! counted as a click outside the panel. The panel's open state is kept
//! here instead, and a click counts as outside only when no list of the
//! panel was open when it was pressed.

use eframe::egui::{self, Id, Key, Popup, PopupCloseBehavior, Rect, Response, Ui};

/// What the panel keeps between frames.
#[derive(Debug, Clone, Copy, Default)]
struct Held {
    open: bool,
    /// The panel's rectangle as last drawn.
    rect: Option<Rect>,
    /// The press of the current click came outside the panel and its
    /// button, with none of its lists open.
    outside_press: bool,
}

/// Whether a click pressed at `at` leaves the panel: outside the panel and
/// its button, and no list of the panel open at the press.
fn press_is_outside(at: Option<egui::Pos2>, panel: Option<Rect>, button: Rect, list: bool) -> bool {
    !list && at.is_some_and(|p| !button.contains(p) && panel.is_none_or(|r| !r.contains(p)))
}

/// The panel of `button`, drawn by `add` while open; its result.
pub(crate) fn held_popup<R>(button: &Response, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let ctx = button.ctx.clone();
    let id: Id = button.id.with("held popup");
    let mut held = ctx.data(|d| d.get_temp::<Held>(id)).unwrap_or_default();
    // A list (drop-down) of the panel is open: egui's own popup memory
    // holds it, the panel is not there.
    let list = Popup::is_any_open(&ctx);
    if button.clicked() {
        held.open = !held.open;
    }
    if held.open {
        let (pressed, clicked, at) = ctx.input(|i| {
            (
                i.pointer.any_pressed(),
                i.pointer.any_click(),
                i.pointer.interact_pos(),
            )
        });
        if pressed {
            held.outside_press = press_is_outside(at, held.rect, button.rect, list);
        }
        let escape = !list && ctx.input(|i| i.key_pressed(Key::Escape));
        if (clicked && std::mem::take(&mut held.outside_press)) || escape {
            held.open = false;
        }
    }
    let mut inner = None;
    if held.open {
        crate::escape::menu_shown(&ctx);
        let shown = Popup::menu(button)
            .id(id.with("area"))
            .open(true)
            .close_behavior(PopupCloseBehavior::IgnoreClicks)
            .show(add);
        if let Some(shown) = shown {
            held.rect = Some(shown.response.rect);
            // egui marks the panel closed on every Esc; Esc is decided above
            // (a list first), so only a close asked from inside counts here.
            let esc = ctx.input(|i| i.key_pressed(Key::Escape));
            if shown.response.should_close() && !esc {
                held.open = false;
            }
            inner = Some(shown.inner);
        }
    } else {
        held = Held::default();
    }
    ctx.data_mut(|d| d.insert_temp(id, held));
    inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_leaves_the_panel_only_outside_it_with_no_list_open() {
        let panel = Some(Rect::from_min_max(
            egui::pos2(0.0, 30.0),
            egui::pos2(300.0, 400.0),
        ));
        let button = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(60.0, 22.0));
        let far = Some(egui::pos2(800.0, 800.0));
        assert!(press_is_outside(far, panel, button, false));
        assert!(!press_is_outside(far, panel, button, true), "in a list");
        assert!(!press_is_outside(
            Some(egui::pos2(100.0, 100.0)),
            panel,
            button,
            false
        ));
        assert!(
            !press_is_outside(Some(egui::pos2(10.0, 10.0)), panel, button, false),
            "the button toggles"
        );
        assert!(!press_is_outside(None, panel, button, false));
    }
}
