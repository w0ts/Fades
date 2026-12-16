//! The DVS panel's signal band and input meter, through the whole app: the
//! band under the Input row, the Signal text on its left, the scope and the
//! meter (as tall, at the panel's right edge) beside it; the meter's clip
//! light lit once the chosen pair reaches full scale. And the band at its
//! longest texts, locked with a steadiness, stays clear of the scope.

use eframe::egui::{self, Color32, Rect, Shape, epaint::ClippedShape};

use super::Harness;
use super::cues::{click, frame_with, texts};
use super::layout::themed;
use crate::deck_view::{DVS_PANEL_SCOPE as PANEL_SCOPE, DVS_PANEL_WIDTH as PANEL_WIDTH};
use crate::status::DeckType;

/// Every filled rectangle painted in `fill`.
fn rects(shapes: &[ClippedShape], fill: Color32) -> Vec<Rect> {
    fn walk(shape: &Shape, fill: Color32, out: &mut Vec<Rect>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, fill, out)),
            Shape::Rect(r) if r.fill == fill => out.push(r.rect),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, fill, &mut out);
    }
    out
}

fn sized(rects: Vec<Rect>, w: f32, h: f32) -> Vec<Rect> {
    rects
        .into_iter()
        .filter(|r| (r.width() - w).abs() < 0.01 && (r.height() - h).abs() < 0.01)
        .collect()
}

/// Frames for the panel to fade in, so its colours are its own.
const FADE_IN_FRAMES: usize = 20;

/// The device's input peaks the next frame's DVS panel reads (the offline
/// engine has no inputs: the frame copies them before the mixer clears
/// them).
fn peaks(h: &mut Harness, peaks: &[f32]) -> Vec<ClippedShape> {
    h.app.mixer.input_peaks = peaks.to_vec();
    frame_with(h, Vec::new())
}

/// The one text `text` drawn left of `x` (the panel's labels and the
/// signal's readout, not the rest of the app's).
fn left_text(shapes: &[ClippedShape], text: &str, near_left: f32) -> Rect {
    let found: Vec<Rect> = texts(shapes)
        .into_iter()
        .filter(|(t, r)| t == text && (r.left() - near_left).abs() < 1.0)
        .map(|(_, r)| r)
        .collect();
    assert_eq!(found.len(), 1, "{text}: {found:?}");
    found[0]
}

/// The panel's labels, in its label column.
const LABELS: [&str; 8] = [
    "Record",
    "Speed",
    "Input",
    "Signal",
    "Input Level",
    "Polarity",
    "Needle Lifted",
    "Absolute Mode",
];

/// The signal band in the panel's two columns, under the Input row and
/// above Input Level: the Signal label alone in the label column, aligned
/// with the other labels and on the baseline of the first text line; in
/// the value column the text stacked on the left, the scope and the meter
/// right of it, top aligned with the first line, the meter against the
/// panel's right edge; the texts beside the scope end before it.
fn band_layout(shapes: &[ClippedShape], scope: Rect, meter: Rect) {
    let left = meter.right() - PANEL_WIDTH;
    let labels: Vec<Rect> = LABELS.iter().map(|l| left_text(shapes, l, left)).collect();
    let [input, signal, level] = [labels[2], labels[3], labels[4]];
    let label_column = labels.iter().map(Rect::right).fold(f32::MIN, f32::max);
    let values = label_column + crate::deck_view::DVS_COLUMN_GAP;
    assert!(signal.top() > input.bottom(), "under the Input row");
    assert!(level.top() > scope.bottom(), "Input Level under the band");
    // The panel's own shapes: from its first label on (the popup is
    // painted after the app behind it).
    let first_label = shapes
        .iter()
        .position(|s| {
            texts(std::slice::from_ref(s))
                .iter()
                .any(|(t, r)| t == "Record" && (r.left() - left).abs() < 1.0)
        })
        .expect("the panel's first label");
    let panel = &shapes[first_label..];
    let beside: Vec<(String, Rect)> = texts(panel)
        .into_iter()
        .filter(|(_, r)| {
            r.center().y > scope.top() - 2.0
                && r.center().y < scope.bottom()
                && r.left() >= left - 0.5
                && r.right() <= meter.right() + 0.5
        })
        .collect();
    for (text, r) in &beside {
        if r.left() < values - 1.0 {
            // The label, and Auto under it (`dvs_calibration`).
            let below = text == "Auto" && r.top() > signal.bottom();
            assert!(
                text == "Signal" || below,
                "{text}: only the label and Auto under it in the label column"
            );
        } else {
            assert!(r.right() <= scope.left(), "{text} runs into the scope");
        }
    }
    let first = beside
        .iter()
        .filter(|(_, r)| r.left() >= values - 1.0)
        .map(|(_, r)| *r)
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("the signal's first line");
    assert!(
        first.left() >= values - 1.0 && first.left() < values + 30.0,
        "the text at the value column: {first:?}, values at {values}"
    );
    assert!(
        (first.bottom() - signal.bottom()).abs() < 0.5,
        "the label on the first line's baseline: {first:?} {signal:?}"
    );
    assert!(
        (first.top() - scope.top()).abs() < 1.0,
        "the scope top aligned with the first line: {first:?} {scope:?}"
    );
    assert!(scope.left() > first.right(), "the scope right of the text");
}

#[test]
fn the_dvs_panel_s_input_meter_stands_by_the_scope_and_lights_on_a_clip() {
    let mut h = themed("dvs-meter");
    let mut picked = [None; fades_engine::DECKS];
    picked[0] = Some(DeckType::Timecode);
    h.app.apply_deck_types(picked);
    h.app.settings.input_routing.decks[0] = Some((0, 1));
    h.frame();
    h.frame();
    let button = super::dvs_transport::dvs_button_rect("dvs meter button");
    click(&mut h, button.center(), egui::PointerButton::Primary);

    let t = crate::theme::get(&h.ctx);
    let (lit, unlit) = (t.danger, t.danger.gamma_multiply(0.15));
    let light = (crate::clip_meter::WIDTH, crate::clip_meter::LIGHT);

    // A timecode level: the meter is drawn, its light out (once the
    // panel has faded in).
    for _ in 0..FADE_IN_FRAMES {
        peaks(&mut h, &[0.3, 0.25]);
    }
    let shapes = peaks(&mut h, &[0.3, 0.25]);
    let scope = sized(rects(&shapes, t.well), PANEL_SCOPE, PANEL_SCOPE);
    assert_eq!(scope.len(), 1, "the scope: {scope:?}");
    let scope = scope[0];
    let out = sized(rects(&shapes, unlit), light.0, light.1);
    assert_eq!(out.len(), 1, "the clip light, out: {out:?}");
    assert_eq!(sized(rects(&shapes, lit), light.0, light.1), [], "not lit");
    let meter = out[0];
    assert!(meter.left() > scope.right(), "beside the scope");
    assert!((meter.top() - scope.top()).abs() < 0.5, "its top");
    band_layout(&shapes, scope, meter);
    let bars: Vec<Rect> = t
        .meter
        .iter()
        .flat_map(|&c| rects(&shapes, c))
        .filter(|r| r.left() >= meter.left() - 0.5 && r.right() <= meter.right() + 0.5)
        .collect();
    assert!(!bars.is_empty(), "the level lights its bars");
    let bottom = bars.iter().map(Rect::bottom).fold(f32::MIN, f32::max);
    assert!(
        (bottom - scope.bottom()).abs() < 0.5,
        "as tall as the scope"
    );

    // One side at full scale: the light is lit, and holds.
    let shapes = peaks(&mut h, &[1.0, 0.4]);
    assert_eq!(sized(rects(&shapes, lit), light.0, light.1), [meter]);
    let shapes = peaks(&mut h, &[0.3, 0.25]);
    assert_eq!(
        sized(rects(&shapes, lit), light.0, light.1),
        [meter],
        "held"
    );
    // A second and more later (frames of 1/60 s): out again.
    for _ in 0..70 {
        peaks(&mut h, &[0.3, 0.25]);
    }
    let shapes = peaks(&mut h, &[0.3, 0.25]);
    assert_eq!(sized(rects(&shapes, lit), light.0, light.1), [], "out");
}

/// The panel drawn alone for `setup`: its shapes and its width.
fn render(h: &Harness, setup: &crate::deck_view::DvsSetup) -> (Vec<ClippedShape>, f32) {
    let mut edited = (setup.deck.clone(), setup.routing);
    let mut width = 0.0;
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 1200.0),
        )),
        ..egui::RawInput::default()
    };
    let mut output = h.ctx.run_ui(input, |ui| {
        ui.vertical(|ui| {
            crate::deck_view::dvs_setup_panel(ui, setup, 0, &mut edited);
            width = ui.min_rect().width();
        });
    });
    output.textures_delta.clear();
    (output.shapes, width)
}

/// The band at its longest texts (each state at +12.3 %, read in full,
/// inverted, near the label) with a steadiness: every line on one line,
/// every text beside the scope ends before it, the steadiness shows its
/// spread and a bar in its colour, and nothing widens the panel.
#[test]
fn the_signal_band_at_its_longest_texts_keeps_clear_of_the_scope() {
    use crate::timecode::stability::Stability;
    use fades_engine::timecode::{Signal, TimecodeState};
    let h = themed("dvs band texts");
    let mut setup = crate::deck_view::DvsSetup {
        routing: Some((0, 1)),
        inputs: 2,
        peaks: vec![0.3, 0.25],
        ..crate::deck_view::DvsSetup::default()
    };
    setup.monitor.active = true;
    setup.monitor.stability = Some(Stability {
        wobble: 0.07,
        steady: 0.93,
    });
    let t = crate::theme::get(&h.ctx);
    let light = (crate::clip_meter::WIDTH, crate::clip_meter::LIGHT);
    for (signal, state) in [
        (Signal::Ok, "Locked"),
        (Signal::Weak, "Speed only"),
        (Signal::None, "No signal"),
    ] {
        setup.monitor.state = Some(TimecodeState {
            signal,
            pitch: -1.123,
            quality: 1.0,
            level: 1.0,
            inverted: true,
            past_safe: true,
            ..TimecodeState::default()
        });
        let (shapes, width) = render(&h, &setup);
        assert!(
            width <= PANEL_WIDTH + 0.5,
            "{state}: the panel grew to {width} px"
        );
        let scope = sized(rects(&shapes, t.well), PANEL_SCOPE, PANEL_SCOPE);
        assert_eq!(scope.len(), 1, "the scope: {scope:?}");
        let lights = sized(
            rects(&shapes, t.danger.gamma_multiply(0.15)),
            light.0,
            light.1,
        );
        assert_eq!(lights.len(), 1, "the meter: {lights:?}");
        band_layout(&shapes, scope[0], lights[0]);
        let all = texts(&shapes);
        let at = |text: &str| {
            all.iter()
                .find(|(t, _)| t == text)
                .map_or_else(|| panic!("{state}: {text} in {all:?}"), |(_, r)| *r)
        };
        // Every line on one line: no text wraps, the pairs share their line.
        let line = at(state).height();
        for text in [
            state,
            "END",
            "+12.3 %",
            "inverted",
            "100 %",
            "lvl 100 %",
            "±0.07 %",
        ] {
            assert!(at(text).height() < 1.5 * line, "{state}: {text} wraps");
        }
        for (a, b) in [(state, "END"), ("+12.3 %", "inverted")] {
            let (a, b) = (at(a), at(b));
            assert!(
                (a.center().y - b.center().y).abs() < 1.0,
                "{state}: one line"
            );
            assert!(b.left() > a.right(), "{state}: side by side");
        }
        assert!(
            !all.iter()
                .any(|(t, _)| t.starts_with(&format!("{state} +"))),
            "no readout line duplicating the signal text"
        );
        let steady = rects(&shapes, t.play);
        assert!(
            steady
                .iter()
                .any(|r| r.height() <= 8.0 && r.right() < scope[0].left()),
            "the steadiness bar, lit: {steady:?}"
        );
    }
}
