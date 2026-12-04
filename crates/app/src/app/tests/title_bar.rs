//! The app's bar stands in for the window's title bar: a drag on its empty
//! band moves the window, a drag on one of its controls moves the control.

use super::Harness;
use eframe::egui;

/// The main volume knob's size in the bar: a 30-point knob, no caption.
const MAIN_KNOB: egui::Vec2 = egui::vec2(crate::toolkit::knob::width(30.0), 32.0);

/// One frame with `events`; whether it asked the system to move the window.
fn frame_with(h: &mut Harness, events: Vec<egui::Event>) -> bool {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    output.viewport_output.values().any(|viewport| {
        viewport
            .commands
            .contains(&egui::ViewportCommand::StartDrag)
    })
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Presses at `from`, drags 40 points up, releases. Whether any frame
/// asked the system to move the window.
fn drag_up(h: &mut Harness, from: egui::Pos2) -> bool {
    let to = from - egui::vec2(0.0, 40.0);
    let mut moved = frame_with(h, vec![egui::Event::PointerMoved(from)]);
    moved |= frame_with(h, vec![button(from, true)]);
    for step in 1..=4u8 {
        let at = from.lerp(to, f32::from(step) / 4.0);
        moved |= frame_with(h, vec![egui::Event::PointerMoved(at)]);
    }
    moved | frame_with(h, vec![button(to, false)])
}

/// The bar with the master section in it, and the widgets drawn there.
fn bar_with_master() -> (Harness, Vec<egui::WidgetRect>) {
    bar_with_fx_row(false)
}

/// The bar, with the FX row shown or not, and the widgets drawn there.
fn bar_with_fx_row(show_fx: bool) -> (Harness, Vec<egui::WidgetRect>) {
    let mut h = Harness::new("title-bar");
    h.app.settings.show_fx = show_fx;
    for _ in 0..3 {
        h.frame();
    }
    let widgets = h.ctx.viewport(|v| {
        let rects = &v.prev_pass.widgets;
        rects
            .layer_ids()
            .flat_map(|layer| rects.get_layer(layer).copied().collect::<Vec<_>>())
            .filter(|w| w.rect.top() < 40.0)
            .collect()
    });
    (h, widgets)
}

#[test]
fn the_master_section_is_in_the_bar_with_the_fx_row_shown_or_hidden() {
    for show_fx in [false, true] {
        let (h, widgets) = bar_with_fx_row(show_fx);
        assert!(h.app.master_in_bar(), "show_fx {show_fx}");
        assert!(
            widgets
                .iter()
                .any(|w| w.sense.senses_drag() && (w.rect.size() - MAIN_KNOB).length() < 0.5),
            "the main knob is in the bar with show_fx {show_fx}"
        );
    }
}

#[test]
fn dragging_the_main_knob_in_the_bar_turns_it_and_does_not_move_the_window() {
    let (mut h, widgets) = bar_with_master();
    let knob = widgets
        .iter()
        .find(|w| w.sense.senses_drag() && (w.rect.size() - MAIN_KNOB).length() < 0.5)
        .expect("the main knob is in the bar")
        .rect;
    let before = h.app.mixer.status().master_volume;
    let moved = drag_up(&mut h, knob.center());
    let after = h.app.mixer.status().master_volume;
    assert!(!moved, "a drag on the knob asked to move the window");
    assert!(
        after > before + 0.1,
        "the knob did not turn: {before} -> {after}"
    );
}

#[test]
fn no_drag_on_a_control_in_the_bar_moves_the_window() {
    let (mut h, widgets) = bar_with_master();
    let controls: Vec<_> = widgets
        .iter()
        .filter(|w| w.sense.senses_drag() && w.rect.width() < h.screen.x * 0.9)
        .map(|w| w.rect)
        .collect();
    assert!(controls.len() >= 2, "the main knob and the dynamics line");
    for control in controls {
        assert!(
            !drag_up(&mut h, control.center()),
            "a drag on the control at {control:?} asked to move the window"
        );
    }
}

#[test]
fn dragging_the_bar_where_nothing_is_moves_the_window() {
    let (mut h, widgets) = bar_with_master();
    let grab = widgets
        .iter()
        .find(|w| w.sense.senses_drag() && w.rect.width() > h.screen.x * 0.9)
        .expect("the grab band")
        .rect;
    // A point of the band no other widget covers.
    let empty = (0..u16::MAX)
        .map(f32::from)
        .take_while(|x| *x < grab.width())
        .map(|x| egui::pos2(grab.left() + x, grab.top() + 4.0))
        .find(|p| {
            widgets
                .iter()
                .filter(|w| w.rect != grab && (w.sense.senses_click() || w.sense.senses_drag()))
                .all(|w| !w.interact_rect.contains(*p))
        })
        .expect("an empty spot in the bar");
    assert!(
        drag_up(&mut h, empty),
        "a drag on the empty bar did not ask to move the window"
    );
}
