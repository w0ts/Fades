//! Learn mode through the whole app: the controls on screen are named, a
//! click arms one, the next control moved on a controller drives it, Esc
//! steps back then leaves, a SHIFT held learns in its layer, and the
//! right-click panel edits the mapping. Mappings live in memory only
//! (`Controls::detached_with`): nothing is written to disk.

use eframe::egui::{self, Color32, Pos2, Rect, Shape, epaint::ClippedShape};
use fades_control::modifier::{Condition, MAX};
use fades_control::{Action, Input, InputEvent, Interaction, Mapping, MappingSet, MidiKind};

use super::Harness;
use super::cues::{click, frame_with, text_at};
use super::layout::themed;
use crate::controls::Controls;
use crate::learn_mode::YELLOW;

pub(super) const PORT: &str = "Test Box";

pub(super) fn cc(number: u8) -> Input {
    Input::Midi {
        channel: 0,
        kind: MidiKind::Cc,
        number,
    }
}

pub(super) fn note(number: u8) -> Input {
    Input::Midi {
        channel: 0,
        kind: MidiKind::Note,
        number,
    }
}

pub(super) fn turned(number: u8, raw: u8) -> InputEvent {
    InputEvent {
        input: cc(number),
        value: f32::from(raw) / 127.0,
        raw,
        pressed: None,
    }
}

pub(super) fn pressed(number: u8, down: bool) -> InputEvent {
    InputEvent {
        input: note(number),
        value: if down { 1.0 } else { 0.0 },
        raw: if down { 127 } else { 0 },
        pressed: Some(down),
    }
}

pub(super) fn controls(h: &mut Harness) -> &mut Controls {
    h.app.controls.as_mut().expect("the app's controls")
}

/// The app with `mappings` (plus the keyboard's), drawn, learn mode on.
pub(super) fn learning(name: &str, mappings: Vec<Mapping>) -> Harness {
    let mut h = themed(name);
    let mut all = MappingSet::default_keyboard();
    all.extend(mappings);
    h.app.controls = Some(Controls::detached_with(MappingSet {
        mappings: all,
        ..MappingSet::default()
    }));
    h.frame();
    h.frame();
    controls(&mut h).set_learning(true);
    h.frame();
    h.frame();
    h
}

/// Where the control doing `action` was drawn in the last frame.
pub(super) fn target(h: &Harness, action: Action) -> Rect {
    h.app
        .learn_view
        .targets
        .iter()
        .find(|t| t.action == action)
        .unwrap_or_else(|| panic!("{action:?} is not named on screen"))
        .rect
}

pub(super) fn send(h: &mut Harness, event: InputEvent) {
    controls(h).send(PORT, event);
    h.frame();
}

fn armed(h: &mut Harness) -> Option<Action> {
    controls(h)
        .learn_session()
        .and_then(fades_control::screen_learn::Session::armed)
}

/// The outline colour painted exactly over `rect`, if one is.
fn outline_at(shapes: &[ClippedShape], rect: Rect) -> Option<Color32> {
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Rect(r) if r.rect == rect && r.stroke.width > 0.0 => Some(r.stroke.color),
        _ => None,
    })
}

#[test]
fn a_clicked_fader_learns_the_cc_moved_and_turns_yellow() {
    let mut h = learning("learn-mode-cc", Vec::new());
    let volume = Action::Volume { channel: 0 };
    for named in [
        Action::PlayPause { deck: 0 },
        Action::Cue { deck: 1 },
        Action::Sync { deck: 0 },
        Action::Tempo { deck: 1 },
        Action::Hotcue { deck: 0, slot: 0 },
        volume,
        Action::Gain { channel: 1 },
        Action::Eq {
            channel: 0,
            band: 2,
        },
        Action::Filter { channel: 1 },
        Action::MonitorCue { channel: 0 },
        Action::Crossfader,
        Action::FxDryWet { unit: 0 },
        Action::FxOn { unit: 1 },
    ] {
        target(&h, named);
    }
    let fader = target(&h, volume);
    let before = h.app.mixer.status().fader[0];

    // A free control: a grey line. PLAY A has the keyboard's W: yellow.
    let shapes = frame_with(&mut h, Vec::new());
    let free = outline_at(&shapes, fader).expect("the fader is outlined");
    assert_eq!((free.r(), free.g()), (free.g(), free.b()), "grey");
    let play = target(&h, Action::PlayPause { deck: 0 });
    assert_eq!(outline_at(&shapes, play), Some(YELLOW));

    click(&mut h, fader.center(), egui::PointerButton::Primary);
    assert_eq!(armed(&mut h), Some(volume));
    assert!(
        (h.app.mixer.status().fader[0] - before).abs() < f32::EPSILON,
        "the click under the overlay does not move the fader"
    );

    send(&mut h, turned(70, 64));
    assert_eq!(armed(&mut h), None, "learned");
    let learned: Vec<&Mapping> = controls(&mut h)
        .set
        .mappings
        .iter()
        .filter(|m| m.input == cc(70))
        .collect();
    assert_eq!(learned.len(), 1);
    assert_eq!(learned[0].action, volume);
    assert_eq!(learned[0].port.as_deref(), Some(PORT));
    assert_eq!(learned[0].interaction, Interaction::Direct);
    let shapes = frame_with(&mut h, Vec::new());
    assert_eq!(outline_at(&shapes, target(&h, volume)), Some(YELLOW));

    // Mapped: the controller drives the fader, learn mode on or off.
    send(&mut h, turned(70, 0));
    assert!(h.app.mixer.status().fader[0] < 0.01);
    controls(&mut h).set_learning(false);
    h.frame();
    send(&mut h, turned(70, 127));
    assert!(h.app.mixer.status().fader[0] > 0.99);
}

#[test]
fn esc_lets_an_armed_control_go_then_leaves_and_is_never_learned() {
    let mut h = learning("learn-mode-esc", Vec::new());
    let xfader = Action::Crossfader;
    let rect = target(&h, xfader);
    let before = h.app.mixer.crossfader();
    // A drag over the crossfader moves nothing.
    let drag = rect.center();
    frame_with(
        &mut h,
        vec![
            egui::Event::PointerMoved(drag),
            egui::Event::PointerButton {
                pos: drag,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    frame_with(
        &mut h,
        vec![egui::Event::PointerMoved(drag + egui::vec2(60.0, 0.0))],
    );
    frame_with(
        &mut h,
        vec![egui::Event::PointerButton {
            pos: drag + egui::vec2(60.0, 0.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!((h.app.mixer.crossfader() - before).abs() < f32::EPSILON);

    click(&mut h, rect.center(), egui::PointerButton::Primary);
    assert_eq!(armed(&mut h), Some(xfader));
    let mappings = controls(&mut h).set.mappings.len();
    h.tap_key(egui::Key::Escape);
    assert!(
        controls(&mut h).learning(),
        "the first Esc lets the control go"
    );
    assert_eq!(armed(&mut h), None);
    assert_eq!(
        controls(&mut h).set.mappings.len(),
        mappings,
        "Esc is not learned"
    );
    h.tap_key(egui::Key::Escape);
    assert!(!controls(&mut h).learning(), "the second leaves");
}

#[test]
fn a_shift_held_on_the_controller_learns_in_its_layer() {
    let shift = Mapping {
        port: Some(PORT.to_owned()),
        ..Mapping::new(note(1), Action::Modifier { index: 0 }, Interaction::Hold)
    };
    let mut h = learning("learn-mode-shift", vec![shift]);
    let cue = Action::Cue { deck: 0 };
    let at_cue = target(&h, cue).center();
    click(&mut h, at_cue, egui::PointerButton::Primary);
    assert_eq!(armed(&mut h), Some(cue));
    send(&mut h, pressed(1, true));
    assert_eq!(armed(&mut h), Some(cue), "SHIFT is not learned");
    send(&mut h, pressed(5, true));
    send(&mut h, pressed(5, false));
    send(&mut h, pressed(1, false));
    let m = controls(&mut h)
        .set
        .mappings
        .iter()
        .find(|m| m.input == note(5))
        .cloned()
        .expect("learned");
    assert_eq!(m.action, cue);
    assert_eq!(m.interaction, Interaction::Hold);
    assert_eq!(
        m.gate.conditions,
        [Condition {
            modifier: 0,
            value: MAX
        }]
    );
}

/// Where `text` is drawn in the open panel.
pub(super) fn item(shapes: &[ClippedShape], h: &Harness, text: &str) -> Rect {
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    let found = text_at(shapes, text, whole);
    assert!(!found.is_empty(), "{text} is not in the panel");
    found[0]
}

#[test]
fn a_right_click_opens_the_mapping_panel_that_edits_and_removes_it() {
    let volume = Action::Volume { channel: 0 };
    let knob = Mapping {
        port: Some(PORT.to_owned()),
        ..Mapping::new(cc(7), volume, Interaction::Direct)
    };
    let mut h = learning("learn-mode-panel", vec![knob]);
    let at = |h: &mut Harness| controls(h).mappings_of(volume);
    assert_eq!(at(&mut h).len(), 1);
    let at_volume = target(&h, volume).center();
    click(&mut h, at_volume, egui::PointerButton::Secondary);
    assert_eq!(armed(&mut h), None, "a right-click arms nothing");
    let shapes = frame_with(&mut h, Vec::new());
    for text in [
        "Ch01 CC 007",
        "Learn another",
        "Direct",
        "Relative",
        "No modifier",
        "M1",
        "Invert",
        "No script",
    ] {
        item(&shapes, &h, text);
    }
    let mapping = |h: &mut Harness| {
        let i = at(h)[0];
        controls(h).mapping(i).cloned().expect("still mapped")
    };
    for (text, check) in [
        (
            "Relative",
            (|m: &Mapping| m.interaction == Interaction::Relative) as fn(&Mapping) -> bool,
        ),
        ("M1", |m: &Mapping| {
            m.gate.conditions
                == [Condition {
                    modifier: 0,
                    value: MAX,
                }]
        }),
        ("Invert", |m: &Mapping| m.invert),
    ] {
        let shapes = frame_with(&mut h, Vec::new());
        let button = item(&shapes, &h, text).center();
        click(&mut h, button, egui::PointerButton::Primary);
        assert!(check(&mapping(&mut h)), "{text}: {:?}", mapping(&mut h));
    }
    let shapes = frame_with(&mut h, Vec::new());
    let remove = item(&shapes, &h, "Remove").center();
    click(&mut h, remove, egui::PointerButton::Primary);
    assert!(at(&mut h).is_empty(), "removed");
    assert!(controls(&mut h).learning(), "still learning");
}

/// The colours of the shapes painted that have one other than grey or
/// learn mode's yellow (the toolkit's blue, orange, green, red…).
fn other_colours(shapes: &[ClippedShape]) -> Vec<Color32> {
    fn colourful(colour: Color32) -> bool {
        let [red, green, blue, alpha] = colour.to_array();
        let spread = red.max(green).max(blue) - red.min(green).min(blue);
        // Yellow and its tints: red and green well over blue.
        let yellow = red > blue.saturating_add(8) && green > blue.saturating_add(8) && red >= green;
        alpha > 0 && spread > 12 && !yellow
    }
    fn walk(shape: &Shape, out: &mut Vec<Color32>) {
        let colours = match shape {
            Shape::Vec(list) => {
                for s in list {
                    walk(s, out);
                }
                return;
            }
            Shape::Rect(r) => vec![r.fill, r.stroke.color],
            Shape::Circle(c) => vec![c.fill, c.stroke.color],
            Shape::LineSegment { stroke, .. } => vec![stroke.color],
            _ => Vec::new(),
        };
        out.extend(colours.into_iter().filter(|&c| colourful(c)));
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, &mut out);
    }
    out
}

#[test]
fn learn_mode_turns_the_interface_black_and_white() {
    let mut h = learning("learn-mode-grey", Vec::new());
    controls(&mut h).set_learning(false);
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    assert!(!other_colours(&shapes).is_empty(), "in colour while off");
    controls(&mut h).set_learning(true);
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    assert_eq!(other_colours(&shapes), Vec::<Color32>::new());
}
