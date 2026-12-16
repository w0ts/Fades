//! The library's left pane on an iPhone and an iPad: its rows as far apart
//! as each other, a + no taller than its row, and the desktop's rows where
//! they were. Drawn with a touch screen's sizes and forms, which a Mac test
//! does not take by itself.

use eframe::egui::{self, Pos2, Rect, Shape, vec2};
use egui::epaint::{ClippedShape, MarginF32};

use super::super::Harness;
use super::super::cues::{click, texts};
use super::super::tree_rows;
use super::{phone, settle, tablet, tap};
use crate::browser::TreeNode;

/// The pane's top-level rows, top to bottom, all of them closed.
const TOP: [&str; 7] = [
    "Next",
    "Collections",
    "Recordings",
    "Sets",
    "History",
    "PLAYLISTS",
    "FOLDERS",
];
/// Hidden in these tests, as a person may have them.
const HIDDEN: [TreeNode; 3] = [TreeNode::Music, TreeNode::SampleSets, TreeNode::Loops];
const FOLDS: [&str; 3] = ["Collections", "PLAYLISTS", "FOLDERS"];

/// The library of an iPhone (`true`) or an iPad, as the device draws it.
fn library(name: &str, on_phone: bool) -> Harness {
    let mut h = if on_phone { phone(name) } else { tablet(name) };
    crate::theme::apply_for(&h.ctx, true);
    crate::app::hub::draw_as_touch_screen(&h.ctx);
    tree_rows::setup(&mut h);
    settle(&mut h);
    tap(&mut h, "Library");
    h.app.settings.hidden_tree_nodes = HIDDEN.to_vec();
    settle(&mut h);
    h
}

/// Hides what stands above the sections, so that their open rows are in
/// sight on a phone too (a row scrolled away is not painted).
fn sections_only(h: &mut Harness) {
    let more = [TreeNode::Recordings, TreeNode::Sets, TreeNode::History];
    h.app.settings.hidden_tree_nodes.extend(more);
    fold(h, "Collections");
}

/// One frame with the device's safe area, at `density` pixels per native
/// point.
fn drawn(h: &mut Harness, density: f32) -> Vec<ClippedShape> {
    let mut input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, h.screen)),
        ..egui::RawInput::default()
    };
    if crate::phone::on(&h.ctx) {
        let zoom = h.ctx.zoom_factor();
        input.safe_area_insets = Some(egui::SafeAreaInsets(MarginF32 {
            left: 62.0 / zoom,
            right: 62.0 / zoom,
            top: 0.0,
            bottom: 21.0 / zoom,
        }));
    }
    if let Some(view) = input.viewports.get_mut(&egui::ViewportId::ROOT) {
        view.native_pixels_per_point = Some(density);
    }
    let app = &mut h.app;
    let output = h.ctx.run_ui(input, |ui| app.frame(ui));
    h.keep_textures(output.textures_delta);
    output.shapes
}

fn pane(h: &mut Harness) -> Vec<ClippedShape> {
    for _ in 0..4 {
        drawn(h, 1.0);
    }
    drawn(h, 1.0)
}

/// Where the pane's row starting with `start` has its text. (The list right
/// of the pane may show the same words.)
fn text_of(shapes: &[ClippedShape], start: &str) -> Rect {
    texts(shapes)
        .into_iter()
        .filter(|(t, _)| t.starts_with(start))
        .map(|(_, r)| r)
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("no row {start}"))
}

fn centres(shapes: &[ClippedShape], rows: &[&str]) -> Vec<f32> {
    rows.iter().map(|r| text_of(shapes, r).center().y).collect()
}

fn steps(at: &[f32]) -> Vec<f32> {
    at.windows(2).map(|w| w[1] - w[0]).collect()
}

fn fold(h: &mut Harness, row: &str) {
    let shapes = pane(h);
    let text = text_of(&shapes, row);
    let gap = crate::widgets::tree_arrow_centre_gap(h.ctx.global_style().spacing.indent);
    let at = Pos2::new(text.left() - gap, text.center().y);
    click(h, at, egui::PointerButton::Primary);
    // The fold opens or closes over a few frames.
    for _ in 0..20 {
        drawn(h, 1.0);
    }
}

fn filled(shape: &Shape, out: &mut Vec<Rect>) {
    match shape {
        Shape::Vec(v) => v.iter().for_each(|s| filled(s, out)),
        Shape::Rect(r) => out.push(r.rect),
        _ => {}
    }
}

/// The fill of the + on the row of `text`.
fn plus_of(shapes: &[ClippedShape], text: Rect) -> Rect {
    let mut found = Vec::new();
    for s in shapes {
        filled(&s.shape, &mut found);
    }
    found
        .into_iter()
        .filter(|r| {
            r.y_range().contains(text.center().y)
                && r.left() > text.right()
                && (r.width() - r.height()).abs() < 0.5
                && r.height() > 15.0
        })
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("a + on the row")
}

/// The bar of the selected row.
fn bar_of(shapes: &[ClippedShape]) -> Rect {
    let blue = crate::theme::DARK.accent;
    shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Rect(r) if r.fill == blue && r.rect.width() > 100.0 => Some(r.rect),
            _ => None,
        })
        .expect("a selected row")
}

fn assert_even(steps: &[f32], step: f32, what: &str) {
    assert!(
        steps.iter().all(|s| (s - step).abs() < 0.75),
        "{what}: {steps:?}, each should be {step}"
    );
}

#[test]
fn the_top_rows_of_a_touch_pane_are_equally_far_apart() {
    for on_phone in [true, false] {
        let mut h = library("pane-rows-top", on_phone);
        for row in FOLDS {
            fold(&mut h, row);
        }
        let shapes = pane(&mut h);
        let row = crate::phone::metrics(&h.ctx).row;
        assert_even(&steps(&centres(&shapes, &TOP)), row, "top rows");
        for name in ["Collections", "PLAYLISTS"] {
            let text = text_of(&shapes, name);
            let plus = plus_of(&shapes, text);
            assert!(plus.height() <= row + 0.1, "{name}: {plus:?} in {row}");
            assert!((plus.center().y - text.center().y).abs() < 1.0, "{name}");
            let bar = bar_of(&shapes);
            assert!(!bar.intersects(plus), "{name}: the lit bar covers the +");
        }
    }
}

#[test]
fn the_rows_inside_open_sections_keep_one_step_of_their_own() {
    for on_phone in [true, false] {
        let mut h = library("pane-rows-inside", on_phone);
        sections_only(&mut h);
        let shapes = pane(&mut h);
        let inner = crate::widgets::inner_row(crate::phone::metrics(&h.ctx).row);
        let playlists = centres(&shapes, &["Gigs", "Inner", "Plain"]);
        assert_even(&steps(&playlists), inner, "playlists");
        for row in ["PLAYLISTS", "Music", "Mixing"] {
            fold(&mut h, row);
        }
        let shapes = pane(&mut h);
        let folders = centres(&shapes, &["Music", "Mixing", "Deep", "Newest", "Okay"]);
        assert_even(&steps(&folders), inner, "folders");
    }
}

/// A pointer's pane: plain rows 27 points apart, those with an arrow or a +
/// three points taller.
#[test]
fn the_desktop_rows_stay_where_they_were() {
    let mut h = super::super::layout::themed("pane-rows-desktop");
    crate::theme::apply_for(&h.ctx, false);
    tree_rows::setup(&mut h);
    h.app.settings.hidden_tree_nodes = HIDDEN.to_vec();
    for row in FOLDS {
        fold(&mut h, row);
    }
    let shapes = pane(&mut h);
    let want = [28.5, 28.5, 27.0, 28.5, 30.0, 30.0];
    for (step, want) in steps(&centres(&shapes, &TOP)).into_iter().zip(want) {
        assert!((step - want).abs() < 0.75, "{step}, was {want}");
    }
    let caption = text_of(&shapes, "LIBRARY");
    let first = text_of(&shapes, "Next").center().y - caption.center().y;
    assert!((first - 23.0).abs() < 1.0, "the first row: {first}");
}

#[test]
fn the_search_text_is_in_the_middle_of_its_box() {
    let mut h = library("pane-rows-search", true);
    let shapes = pane(&mut h);
    let text = texts(&shapes)
        .into_iter()
        .find(|(t, _)| t.contains("Search"))
        .expect("the search box's hint")
        .1;
    let field = h.app.browser.drawn.search;
    assert!(
        (text.center().y - field.center().y).abs() < 1.0,
        "{text:?} in {field:?}"
    );
}

#[test]
#[ignore = "writes pictures; set FADES_PANE_SHOTS=<dir>"]
fn pictures_of_the_touch_panes() {
    let dir = std::path::PathBuf::from(
        fades_formats::env::var_os("FADES_PANE_SHOTS").expect("FADES_PANE_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    for (name, on_phone) in [("iphone", true), ("ipad", false)] {
        for open in [false, true] {
            let mut h = library("pane-rows-pictures", on_phone);
            h.textures = Some(crate::test_pictures::Textures::default());
            // Open, the pane as it comes: the sections open.
            let folds: &[&str] = if open { &["History", "Gigs"] } else { &FOLDS };
            for row in folds {
                fold(&mut h, row);
            }
            for _ in 0..10 {
                drawn(&mut h, 2.0);
            }
            let shapes = drawn(&mut h, 2.0);
            let rows: Vec<(String, f32)> = texts(&shapes)
                .into_iter()
                .filter(|(_, r)| r.left() < 320.0)
                .map(|(t, r)| (t, r.center().y))
                .collect();
            println!("{name} open={open} {:?}: {rows:?}", h.screen);
            let ppp = h.ctx.pixels_per_point();
            let size = ((h.screen.x * ppp) as usize, (h.screen.y * ppp) as usize);
            let prims = h.ctx.tessellate(shapes, ppp);
            let mut px = vec![[0.0f32; 4]; size.0 * size.1];
            let textures = h.textures.as_ref().expect("textures kept");
            crate::test_pictures::fill(&mut px, size, &prims, (ppp, textures));
            let whole = crate::test_pictures::image(&px, size);
            let part = Rect::from_min_size(Pos2::ZERO, vec2(460.0, h.screen.y));
            let state = if open { "open" } else { "closed" };
            super::super::section_lanes::cut(&whole, part, ppp)
                .save(dir.join(format!("{name}-{state}.png")))
                .unwrap();
        }
    }
}
