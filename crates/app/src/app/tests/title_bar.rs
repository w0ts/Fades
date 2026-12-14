//! The app's bar stands in for the window's title bar: a drag on its empty
//! band moves the window, a drag on one of its controls moves the control.

use super::Harness;
use eframe::egui;

/// The main volume knob's size in the bar: a 20-point dial and the room a
/// knob without a caption keeps under it, as tall as the bar's buttons.
const MAIN_KNOB: egui::Vec2 = egui::vec2(
    crate::toolkit::knob::width(20.0),
    crate::widgets::TOGGLE_HEIGHT,
);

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

/// Every control of the bar, as drawn with the app's fonts and theme, with
/// every optional control shown (Link, the MIDI clock out and its offset,
/// REC, RT STEM): its rect. The grab band is left out.
fn bar_controls() -> Vec<egui::Rect> {
    bar_at(1500.0).1
}

/// The bar's top margin in the top panel.
fn bar_margin() -> f32 {
    f32::from(crate::app::bar_rows::MARGIN)
}

/// Where the bar's controls end, with the bar's rows of this frame.
fn bar_bottom(h: &Harness) -> f32 {
    bar_margin() + crate::app::bar_rows::height(h.app.bar_rows)
}

/// The bar in a window `width` wide, with every optional control shown:
/// the harness and the bar's controls (see [`bar_controls`]).
fn bar_at(width: f32) -> (Harness, Vec<egui::Rect>) {
    let mut h = super::layout::themed("title-bar-row");
    h.screen.x = width;
    h.app.settings.clock_source_link = true;
    h.app.settings.midi_clock_send = true;
    for _ in 0..4 {
        h.frame();
    }
    let bottom = bar_bottom(&h);
    let all: Vec<egui::Rect> = h.ctx.viewport(|v| {
        let rects = &v.prev_pass.widgets;
        rects
            .layer_ids()
            .flat_map(|layer| rects.get_layer(layer).copied().collect::<Vec<_>>())
            .filter(|w| w.rect.top() < bottom && w.rect.width() < h.screen.x * 0.9)
            .filter(|w| w.sense.senses_click() || w.sense.senses_drag())
            .map(|w| w.rect)
            .collect()
    });
    // A part of a control (the knob's − and +, at its top corners) is not
    // a control of its own.
    let part_of =
        |r: &egui::Rect, o: &egui::Rect| o.area() > r.area() && o.expand(3.0).contains_rect(*r);
    let controls = all
        .iter()
        .filter(|r| !all.iter().any(|o| part_of(r, o)))
        .copied()
        .collect();
    (h, controls)
}

/// The controls' sizes, rounded to a point, sorted: what the bar holds.
fn sizes(controls: &[egui::Rect]) -> Vec<(i32, i32)> {
    let mut sizes: Vec<_> = controls
        .iter()
        .map(|r| (r.width().round() as i32, r.height().round() as i32))
        .collect();
    sizes.sort_unstable();
    sizes
}

/// The pairs of controls that cover each other.
fn overlapping(controls: &[egui::Rect]) -> Vec<(egui::Rect, egui::Rect)> {
    let mut pairs = Vec::new();
    for (i, a) in controls.iter().enumerate() {
        for b in &controls[i + 1..] {
            if a.intersect(*b).is_positive() && a.intersect(*b).area() > 1.0 {
                pairs.push((*a, *b));
            }
        }
    }
    pairs
}

/// The centre lines the controls sit on, 0.5 points apart at most.
fn centre_lines(controls: &[egui::Rect]) -> Vec<f32> {
    let mut lines: Vec<f32> = Vec::new();
    for r in controls {
        let y = r.center().y;
        if !lines.iter().any(|line| (line - y).abs() <= 0.5) {
            lines.push(y);
        }
    }
    lines.sort_by(f32::total_cmp);
    lines
}

#[test]
fn a_narrow_bar_wraps_onto_two_rows_with_every_control_whole() {
    let wide = sizes(&bar_at(1920.0).1);
    for width in [1186.0, 1000.0] {
        let (h, controls) = bar_at(width);
        assert_eq!(h.app.bar_rows, 2, "{width} wide");
        assert_eq!(sizes(&controls), wide, "{width} wide: the same controls");
        assert!(
            overlapping(&controls).is_empty(),
            "{width} wide: {:?}",
            overlapping(&controls)
        );
        let bottom = bar_bottom(&h);
        for r in &controls {
            assert!(
                r.left() >= 0.0 && r.right() <= width && r.top() >= 0.0 && r.bottom() <= bottom,
                "{width} wide: {r:?} outside the bar (bottom {bottom})"
            );
        }
        let lines = centre_lines(&controls);
        assert_eq!(lines.len(), 2, "{width} wide: two centre lines, {lines:?}");
        assert!(
            (lines[1] - lines[0] - crate::app::bar_rows::ROW - crate::app::bar_rows::ROW_GAP).abs()
                < 0.5,
            "{width} wide: the rows one row and the gap apart, {lines:?}"
        );
    }
}

#[test]
fn the_first_row_of_a_wrapped_bar_leaves_the_window_buttons_room() {
    let (h, controls) = bar_at(1186.0);
    let room = super::super::full_screen::window_buttons_room(false, 72.0);
    let first = centre_lines(&controls)[0];
    let margin = 12.0;
    for r in controls
        .iter()
        .filter(|r| (r.center().y - first).abs() <= 0.5)
    {
        assert!(
            r.left() >= margin + room - 0.5,
            "{r:?} under the window buttons"
        );
    }
    assert_eq!(h.app.bar_rows, 2);
}

#[test]
fn everything_under_a_wrapped_bar_starts_below_it() {
    let (h, _) = bar_at(1186.0);
    assert!(
        h.app.decks_top >= bar_bottom(&h) + bar_margin(),
        "the decks start at {} under a bar ending at {}",
        h.app.decks_top,
        bar_bottom(&h)
    );
}

#[test]
fn a_wide_bar_is_one_row_with_nothing_covered() {
    for width in [1500.0, 1920.0] {
        let (h, controls) = bar_at(width);
        assert_eq!(h.app.bar_rows, 1, "{width} wide");
        assert!(
            overlapping(&controls).is_empty(),
            "{width} wide: {:?}",
            overlapping(&controls)
        );
        assert!(controls.iter().all(|r| r.right() <= width), "{width} wide");
    }
}

#[test]
fn every_control_of_the_bar_sits_on_one_centre_line() {
    let controls = bar_controls();
    assert!(controls.len() >= 12, "the bar's controls: {controls:?}");
    let line = controls[0].center().y;
    let off: Vec<_> = controls
        .iter()
        .filter(|r| (r.center().y - line).abs() > 0.5)
        .collect();
    assert!(
        off.is_empty(),
        "off the centre line {line}: {:?}",
        off.iter()
            .map(|r| (r.left(), r.size(), r.center().y - line))
            .collect::<Vec<_>>()
    );
}

#[test]
fn the_buttons_of_the_bar_are_all_as_tall() {
    // The meter's dynamics line is a slim bar, not a button.
    let buttons = bar_controls()
        .into_iter()
        .filter(|r| r.height() <= crate::widgets::TOGGLE_HEIGHT + 0.5 && r.width() < 200.0)
        .collect::<Vec<_>>();
    assert!(buttons.len() >= 10, "the bar's buttons: {buttons:?}");
    for button in buttons {
        assert!(
            (button.height() - crate::widgets::TOGGLE_HEIGHT).abs() < 0.5,
            "a button {} tall at x {}",
            button.height(),
            button.left()
        );
    }
}

/// The texts painted in the bar `width` wide, with every option shown.
fn bar_texts(width: f32) -> (Harness, Vec<(String, egui::Rect)>) {
    let (mut h, _) = bar_at(width);
    let bottom = bar_bottom(&h);
    let shapes = super::cues::frame_with(&mut h, vec![]);
    let texts = super::cues::texts(&shapes)
        .into_iter()
        .filter(|(_, r)| r.center().y < bottom)
        .collect();
    (h, texts)
}

#[test]
fn the_bar_has_no_tap_button_no_tick_text_and_no_offset_box() {
    for width in [1186.0, 1920.0] {
        let (_, texts) = bar_texts(width);
        let names: Vec<&str> = texts.iter().map(|(t, _)| t.as_str()).collect();
        assert!(
            names.contains(&"AUTO"),
            "{width} wide: the bar's texts {names:?}"
        );
        for gone in ["TAP", "TICK"] {
            assert!(!names.contains(&gone), "{width} wide: {gone} in {names:?}");
        }
        assert!(
            !names.iter().any(|t| t.ends_with(" ms")),
            "{width} wide: an offset box in {names:?}"
        );
    }
}

/// The tempo box's number in the bar, and where it is.
fn tempo_number(texts: &[(String, egui::Rect)]) -> egui::Rect {
    texts
        .iter()
        .find(|(t, _)| t.parse::<f64>().is_ok() && t.contains('.'))
        .expect("the tempo in the bar")
        .1
}

#[test]
fn the_tempo_box_sits_tight_around_its_number() {
    let (_, texts) = bar_texts(1920.0);
    let number = tempo_number(&texts);
    let (_, controls) = bar_at(1920.0);
    let tempo_box = controls
        .iter()
        .find(|r| r.contains(number.center()))
        .expect("the tempo box");
    assert!(
        tempo_box.width() - number.width() <= 8.0,
        "{tempo_box:?} around {number:?}"
    );
    assert!(
        (tempo_box.height() - crate::widgets::TOGGLE_HEIGHT).abs() < 0.5,
        "{tempo_box:?}: as tall as the bar's buttons"
    );
}

#[test]
fn a_click_on_the_tempo_box_taps_the_tempo() {
    let (mut h, texts) = bar_texts(1920.0);
    let at = tempo_number(&texts).center();
    let before = h.app.clock_bpm;
    assert!(!h.app.tap.engaged());
    super::cues::frame_with(&mut h, vec![egui::Event::PointerMoved(at)]);
    super::cues::frame_with(&mut h, vec![button(at, true)]);
    super::cues::frame_with(&mut h, vec![button(at, false)]);
    assert!(h.app.tap.engaged(), "the click counted as a tap");
    assert!(
        (h.app.clock_bpm - before).abs() < 1e-9,
        "one tap sets no tempo"
    );
}

/// The bar's clickable controls in the left part of the bar, left to right.
fn left_buttons(widgets: &[egui::WidgetRect]) -> Vec<egui::Rect> {
    let mut found: Vec<_> = widgets
        .iter()
        .filter(|w| w.sense.senses_click() && !w.sense.senses_drag() && w.rect.width() < 40.0)
        .map(|w| w.rect)
        .collect();
    found.sort_by(|a, b| a.left().total_cmp(&b.left()));
    found
}

#[test]
fn sync_and_share_open_the_tools_group_with_a_break_after_them() {
    let (_, widgets) = bar_with_master();
    let icons = left_buttons(&widgets);
    assert!(icons.len() >= 3, "{icons:?}");
    let (sync, share) = (icons[0], icons[1]);
    assert!((sync.width() - 30.0).abs() < 0.5 && (share.width() - 30.0).abs() < 0.5);
    assert!(sync.right() < share.left(), "Sync, then Share");
    let next = icons[2];
    assert!(
        next.left() - share.right() > sync_gap(sync, share) + 4.0,
        "a break sets the group apart: {sync:?} {share:?} {next:?}"
    );
}

fn sync_gap(a: egui::Rect, b: egui::Rect) -> f32 {
    b.left() - a.right()
}

/// One frame at `time` seconds with `events`.
fn frame_at(h: &mut Harness, time: f64, events: Vec<egui::Event>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        time: Some(time),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
}

/// A press and release at `at`, the press at `time`.
fn tap_at(h: &mut Harness, at: egui::Pos2, time: f64) {
    frame_at(h, time, vec![egui::Event::PointerMoved(at)]);
    frame_at(h, time + 0.02, vec![button(at, true)]);
    frame_at(h, time + 0.05, vec![button(at, false)]);
}

/// Frames until `until`, idle.
fn idle_until(h: &mut Harness, from: f64, until: f64) {
    let mut t = from;
    while t < until {
        t += 0.05;
        frame_at(h, t, vec![]);
    }
}

#[test]
fn a_click_on_sync_or_share_switches_it_after_the_double_click_time_and_opens_nothing() {
    use crate::prefs::Section;
    let (mut h, widgets) = bar_with_master();
    let icons = left_buttons(&widgets);
    assert!(!h.app.settings.fades_sync.flowing());
    tap_at(&mut h, icons[0].center(), 1.0);
    idle_until(&mut h, 1.07, 1.2);
    assert!(
        !h.app.settings.fades_sync.flowing(),
        "waits for a second click"
    );
    idle_until(&mut h, 1.2, 1.6);
    assert!(h.app.settings.fades_sync.flowing(), "then switches on");
    assert!(!h.app.prefs.open);
    tap_at(&mut h, icons[0].center(), 3.0);
    idle_until(&mut h, 3.07, 3.6);
    assert!(!h.app.settings.fades_sync.flowing(), "and off again");

    assert!(!crate::prefs::receiving(&h.app.settings));
    tap_at(&mut h, icons[1].center(), 5.0);
    idle_until(&mut h, 5.07, 5.6);
    assert!(crate::prefs::receiving(&h.app.settings), "Share on");
    assert!(!h.app.prefs.open);
    tap_at(&mut h, icons[1].center(), 7.0);
    idle_until(&mut h, 7.07, 7.6);
    assert!(!crate::prefs::receiving(&h.app.settings), "Share off");
    assert!(!h.app.prefs.shows(Section::FadesShare));
}

#[test]
fn a_double_click_opens_the_page_and_does_not_switch() {
    use crate::prefs::Section;
    let (mut h, widgets) = bar_with_master();
    let icons = left_buttons(&widgets);
    tap_at(&mut h, icons[0].center(), 1.0);
    tap_at(&mut h, icons[0].center(), 1.15);
    idle_until(&mut h, 1.3, 2.0);
    assert!(h.app.prefs.shows(Section::FadesSync));
    assert!(!h.app.settings.fades_sync.flowing(), "not switched");
    // Fresh: the open window would cover the bar here.
    let (mut h, _) = bar_with_master();
    tap_at(&mut h, icons[1].center(), 1.0);
    tap_at(&mut h, icons[1].center(), 1.15);
    idle_until(&mut h, 1.3, 2.0);
    assert!(h.app.prefs.shows(Section::FadesShare));
    assert!(!crate::prefs::receiving(&h.app.settings), "not switched");
}

#[test]
fn the_buttons_tell_their_state_and_what_a_click_does() {
    use crate::app::bar_icons::Look;
    use crate::sync_host::settings::Music;
    let (mut h, _) = bar_with_master();
    let (look, tip) = h.app.sync_look_and_tip();
    assert_eq!(look, Look::Off);
    assert!(
        tip.starts_with("Fades Sync:") && tip.contains("Click to switch on"),
        "{tip}"
    );
    assert!(tip.contains("double-click for settings"), "{tip}");
    h.app.settings.fades_sync = h.app.settings.fades_sync.with_music(Music::NoAudio);
    let (look, tip) = h.app.sync_look_and_tip();
    assert_ne!(look, Look::Off, "on is another look than off");
    assert!(tip.contains("Click to switch off"), "{tip}");
    let (look, tip) = h.app.share_look_and_tip();
    assert_eq!(look, Look::Off);
    assert!(tip.starts_with("Fades Share: off."), "{tip}");
    crate::prefs::switch_receive(&mut h.app.settings, true);
    let (look, tip) = h.app.share_look_and_tip();
    assert_eq!(look, Look::Ready);
    assert!(
        tip.contains("on, off in") && tip.contains("Click to switch off"),
        "{tip}"
    );
}
