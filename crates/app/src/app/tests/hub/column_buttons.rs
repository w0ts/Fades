//! The right column's buttons as drawn on an iPad and an iPhone: their
//! edges.

use std::path::PathBuf;

use eframe::egui::{self, Rect, Shape};
use egui::epaint::ClippedShape;

use super::super::section_lanes::cut;
use super::{Harness, tablet};
use crate::app::PhoneColumn;
use crate::features::Feature;

/// How far from each other two edges that should meet may be: half a
/// device's pixel.
const SAME: f32 = 0.25;

/// The boxes as big as a button in the column, as the eye sees them (an
/// outline drawn inside a box is dark, and not part of it).
fn boxes(h: &Harness, shapes: &[ClippedShape]) -> Vec<Rect> {
    fn walk(shape: &Shape, out: &mut Vec<Rect>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT => {
                let outline = match r.stroke_kind {
                    egui::StrokeKind::Inside => r.stroke.width,
                    egui::StrokeKind::Middle => r.stroke.width / 2.0,
                    egui::StrokeKind::Outside => 0.0,
                };
                out.push(r.rect.shrink(outline));
            }
            _ => {}
        }
    }
    let left = h.app.prefs.beside.expect("the column was drawn") - 4.0;
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, &mut out);
    }
    out.retain(|r| {
        r.left() >= left && r.right() < left + 160.0 && r.height() >= 35.0 && r.width() >= 25.0
    });
    out
}

/// The boxes' rows, top to bottom, each from the left.
fn rows(mut boxes: Vec<Rect>) -> Vec<Vec<Rect>> {
    boxes.sort_by(|a, b| {
        (a.top(), a.left())
            .partial_cmp(&(b.top(), b.left()))
            .unwrap()
    });
    let mut rows: Vec<Vec<Rect>> = Vec::new();
    for b in boxes {
        match rows.last_mut() {
            Some(row) if (row[0].top() - b.top()).abs() < SAME => row.push(b),
            _ => rows.push(vec![b]),
        }
    }
    rows
}

/// A frame on a screen of `pixels` to a point: an iPad's 2, an iPhone's 3
/// (egui puts its own buttons on whole pixels).
fn frame(h: &mut Harness, pixels: f32) -> Vec<ClippedShape> {
    let mut input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        ..egui::RawInput::default()
    };
    if let Some(window) = input.viewports.get_mut(&egui::ViewportId::ROOT) {
        window.native_pixels_per_point = Some(pixels);
    }
    let app = &mut h.app;
    let output = h.ctx.run_ui(input, |ui| app.frame(ui));
    h.keep_textures(output.textures_delta);
    output.shapes
}

fn drawn(h: &mut Harness, pixels: f32) -> Vec<Rect> {
    for _ in 0..4 {
        frame(h, pixels);
    }
    let shapes = frame(h, pixels);
    boxes(h, &shapes)
}

#[test]
fn an_ipads_small_buttons_stand_on_one_grid_and_the_gear_across_the_column() {
    for screen in [egui::vec2(1180.0, 820.0), egui::vec2(820.0, 1180.0)] {
        for tools in [
            (true, false, true),
            (true, true, true),
            (false, false, true),
            (false, false, false),
        ] {
            let mut h = ipad("column-ipad");
            h.screen = screen;
            with_tools(&mut h, tools);
            let rows = rows(drawn(&mut h, 2.0));
            let column = rows[0][0].x_range();
            assert!(rows.len() >= 9, "{rows:?}");
            for row in &rows {
                let (first, last) = (row[0], row[row.len() - 1]);
                assert!(
                    (first.left() - column.min).abs() < SAME
                        && (last.right() - column.max).abs() < SAME,
                    "{screen} {tools:?}: a row from edge to edge: {row:?}"
                );
                assert!(
                    row.iter().all(|b| (b.width() - first.width()).abs() < SAME
                        && (b.height() - first.height()).abs() < SAME),
                    "{screen} {tools:?}: one size in a row: {row:?}"
                );
            }
            assert!(
                (h.app.hub_gear.x_range().min - column.min).abs() < SAME
                    && (h.app.hub_gear.width() - column.span()).abs() < SAME,
                "the gear across the column: {:?}",
                h.app.hub_gear
            );
        }
    }
}

#[test]
fn an_iphones_buttons_have_the_same_edges_on_both_sides_of_the_column() {
    for (w, high) in super::PHONES {
        let mut h = super::phone_of("column-iphone", egui::vec2(w, high));
        let mut column = None;
        for side in [PhoneColumn::Pages, PhoneColumn::Tools] {
            h.app.phone_column = side;
            let boxes = drawn(&mut h, 3.0);
            assert!(boxes.len() >= 6, "{side:?}: {boxes:?}");
            let edges = *column.get_or_insert(boxes[0].x_range());
            let rows = rows(boxes);
            for row in &rows {
                let (first, last) = (row[0], row[row.len() - 1]);
                assert!(
                    (first.left() - edges.min).abs() < SAME
                        && (last.right() - edges.max).abs() < SAME
                        && (first.width() - last.width()).abs() < SAME,
                    "{w}x{high} {side:?}: {row:?} in {edges:?}"
                );
            }
            // Only AUTO and MASTER share a row.
            let shared = rows.iter().filter(|r| r.len() == 2).count();
            let halves = usize::from(side == PhoneColumn::Tools);
            assert_eq!(shared, halves, "{side:?}: {rows:?}");
            assert!(rows.iter().all(|r| r.len() <= 2), "{rows:?}");
        }
    }
}

/// Starts the playback of a set recorded just now.
fn play_a_set(h: &mut Harness) {
    h.app.toggle_set_recording();
    h.until("the set records", |app| app.set.recording.is_some());
    h.app.toggle_set_recording();
    h.until("the set is written", |app| !app.set_saving());
    let Some(Ok(set)) = h.app.set.last.clone() else {
        panic!("no set: {:?}", h.app.set.last);
    };
    h.app.play_set(&set);
    h.until("the set plays", crate::App::set_playing);
}

/// How far the phone's tools reach past where the part that scrolls ends,
/// a gap over the tempo at the column's foot, in points: over 0 it scrolls.
fn overflow(h: &mut Harness) -> f32 {
    for _ in 0..4 {
        frame(h, 3.0);
    }
    let shapes = frame(h, 3.0);
    let boxes = boxes(h, &shapes);
    let texts = super::super::cues::texts(&shapes);
    let holding = |what: &dyn Fn(&str) -> bool| {
        let held = |b: &&Rect| texts.iter().any(|(t, r)| what(t) && b.contains(r.center()));
        *boxes.iter().find(held).expect("the box is drawn")
    };
    let auto = holding(&|t| t == "AUTO");
    let tempo = holding(&|t| t.parse::<f64>().is_ok());
    auto.bottom() + crate::app::hub::PHONE_GAP - tempo.top()
}

/// Each phone with Link's button, with the MIDI clock's as well (one more
/// row), and with a set playing (TAKES takes one more row again).
#[test]
fn an_iphones_tools_fit_without_scrolling_but_for_the_midi_clock_and_takes() {
    const LINK: (bool, bool) = (true, false);
    const LINK_AND_MIDI: (bool, bool) = (true, true);
    // What still scrolls, `(buttons, a set playing)`.
    let one_more = vec![(LINK_AND_MIDI, false), (LINK, true), (LINK_AND_MIDI, true)];
    let scrolling = [one_more.clone(), one_more, vec![(LINK_AND_MIDI, true)]];
    for ((w, high), expected) in super::PHONES.into_iter().zip(scrolling) {
        let mut h = super::phone_of("column-fits", egui::vec2(w, high));
        h.app.phone_column = PhoneColumn::Tools;
        let mut scrolls = Vec::new();
        for playing in [false, true] {
            if playing {
                play_a_set(&mut h);
            }
            for buttons in [(false, false), LINK, LINK_AND_MIDI] {
                with_tools(&mut h, (buttons.0, buttons.1, true));
                if overflow(&mut h) > SAME {
                    scrolls.push((buttons, playing));
                }
            }
        }
        assert_eq!(scrolls, expected, "{w}x{high}");
    }
}

pub(super) fn ipad(name: &str) -> Harness {
    let h = tablet(name);
    crate::app::hub::draw_as_touch_screen(&h.ctx);
    h
}

/// Link's button, the MIDI clock's and the stems' change how many small
/// buttons there are.
fn with_tools(h: &mut Harness, (external, midi, stems): (bool, bool, bool)) {
    let s = &mut h.app.settings;
    s.features = s
        .features
        .with(Feature::ExternalSync, external)
        .with(Feature::Stems, stems);
    s.clock_source_link = true;
    s.midi_clock_send = midi;
}

/// The window as drawn after `frames` frames.
pub(super) fn window(h: &mut Harness, pixels: f32, frames: usize) -> image::RgbaImage {
    for _ in 0..frames {
        frame(h, pixels);
    }
    let shapes = frame(h, pixels);
    let ppp = h.ctx.pixels_per_point();
    let prims = h.ctx.tessellate(shapes, ppp);
    let size = ((h.screen.x * ppp) as usize, (h.screen.y * ppp) as usize);
    let mut px = vec![[0.0f32; 4]; size.0 * size.1];
    let textures = h.textures.as_ref().expect("textures kept");
    crate::test_pictures::fill(&mut px, size, &prims, (ppp, textures));
    crate::test_pictures::image(&px, size)
}

#[test]
#[ignore = "writes pictures; set FADES_HUB_SHOTS=<dir>"]
fn pictures_of_the_column() {
    let dir = PathBuf::from(
        fades_formats::env::var_os("FADES_HUB_SHOTS").expect("FADES_HUB_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let shoot = |h: &mut Harness, pixels: f32, name: &str| {
        let whole = window(h, pixels, 8);
        let left = h.app.prefs.beside.unwrap() - 8.0;
        let column = Rect::from_min_max(egui::pos2(left, 0.0), h.screen.to_pos2());
        cut(&whole, column, h.ctx.pixels_per_point())
            .save(dir.join(format!("{name}.png")))
            .unwrap();
    };
    for (name, tools) in [
        ("ipad-link", (true, false, true)),
        ("ipad-link-midi", (true, true, true)),
        ("ipad-no-link", (false, false, true)),
        ("ipad-no-link-no-stems", (false, false, false)),
    ] {
        let mut h = ipad(name);
        h.textures = Some(crate::test_pictures::Textures::default());
        with_tools(&mut h, tools);
        shoot(&mut h, 2.0, name);
    }
    let (big, small) = (egui::vec2(874.0, 402.0), egui::vec2(812.0, 375.0));
    for (name, side, size, midi, playing) in [
        ("iphone-pages", PhoneColumn::Pages, big, false, false),
        ("iphone-tools", PhoneColumn::Tools, big, false, false),
        (
            "iphone-tools-small",
            PhoneColumn::Tools,
            small,
            false,
            false,
        ),
        ("iphone-tools-midi", PhoneColumn::Tools, big, true, false),
        ("iphone-tools-takes", PhoneColumn::Tools, big, false, true),
    ] {
        let mut h = super::themed(name);
        h.textures = Some(crate::test_pictures::Textures::default());
        h.screen = size;
        h.app.settings.compact_hub = true;
        h.app.phone_column = side;
        with_tools(&mut h, (true, midi, true));
        frame(&mut h, 3.0);
        frame(&mut h, 3.0);
        h.screen /= h.ctx.zoom_factor();
        if playing {
            play_a_set(&mut h);
        }
        shoot(&mut h, 3.0, name);
    }
    // SET in each of its states, small in the column and in the desktop's bar.
    for (desktop, name) in [(false, "ipad-set"), (true, "desktop-set")] {
        let mut h = if desktop {
            super::themed(name)
        } else {
            ipad(name)
        };
        h.textures = Some(crate::test_pictures::Textures::default());
        let shoot = |h: &mut Harness, state: &str| {
            let name = format!("{name}-{state}");
            if desktop {
                let whole = window(h, 2.0, 8);
                whole.save(dir.join(format!("{name}.png"))).unwrap();
            } else {
                shoot(h, 2.0, &name);
            }
        };
        if desktop {
            h.screen.y = 860.0;
            h.app.browser.open_sets_page();
            shoot(&mut h, "idle");
        }
        h.app.set.last = Some(Err("The disk is full".to_owned()));
        shoot(&mut h, "failed");
        h.app.toggle_set_recording();
        h.until("the set records", |app| app.set.recording.is_some());
        shoot(&mut h, "recording");
        h.app.toggle_set_recording();
        h.until("the set is written", |app| !app.set_saving());
        play_a_set(&mut h);
        shoot(&mut h, "playing");
    }
}
