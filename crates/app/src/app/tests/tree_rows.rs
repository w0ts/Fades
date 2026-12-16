//! The browser's left pane as drawn: the rows' text x, colours, pluses and
//! the single selected entry.

use eframe::egui::{self, Pos2, Rect};
use egui::epaint::{ClippedShape, Shape};
use fades_library::NodeKind;

use super::Harness;
use super::cues::{click, frame_with};
use super::layout::themed;

fn pane(h: &mut Harness) -> Vec<ClippedShape> {
    h.frame();
    frame_with(h, Vec::new())
}

fn walk(shape: &Shape, start: &str, whole: Rect, out: &mut Vec<(Rect, egui::Color32)>) {
    match shape {
        Shape::Vec(shapes) => {
            for s in shapes {
                walk(s, start, whole, out);
            }
        }
        Shape::Text(t) if t.galley.text().starts_with(start) => {
            let rect = t.galley.rect.translate(t.pos.to_vec2());
            let ink = t.galley.job.sections.first().map_or(t.fallback_color, |s| {
                if s.format.color == egui::Color32::PLACEHOLDER {
                    t.fallback_color
                } else {
                    s.format.color
                }
            });
            if whole.contains(rect.center()) {
                out.push((rect, ink));
            }
        }
        _ => {}
    }
}

fn plus_walk(shape: &Shape, y: f32, best: &mut f32) {
    if let Shape::Vec(v) = shape {
        for s in v {
            plus_walk(s, y, best);
        }
        return;
    }
    let r = shape.visual_bounding_rect();
    if r.is_positive() && r.width() < 30.0 && (r.center().y - y).abs() < 6.0 {
        *best = best.max(r.right());
    }
}

/// The one painted text starting with `start`, with its colour.
fn row(h: &Harness, shapes: &[ClippedShape], start: &str) -> (Rect, egui::Color32) {
    // The left pane only: the list's title may name the same.
    let pane = Rect::from_min_max(
        Pos2::ZERO,
        Pos2::new(h.app.browser.kept_left_width(), h.screen.y),
    );
    let mut found = Vec::new();
    for s in shapes {
        walk(&s.shape, start, pane, &mut found);
    }
    assert_eq!(found.len(), 1, "{start}: {found:?}");
    found[0]
}

fn text_left(h: &Harness, shapes: &[ClippedShape], start: &str) -> f32 {
    row(h, shapes, start).0.left()
}

/// A playlist folder with a playlist in it, and a music folder with folders
/// in it (one of them with a folder of its own).
pub(super) fn setup(h: &mut Harness) {
    let lib = h.app.browser.library().unwrap();
    let folder = lib
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .unwrap();
    lib.create_node(Some(folder), NodeKind::Playlist, "Inner", None)
        .unwrap();
    lib.create_node(None, NodeKind::Playlist, "Plain", None)
        .unwrap();
    let root = h.dir.join("Music");
    for dir in ["Mixing/Deep", "Newest", "Okay"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    h.app.set_music_folders(std::slice::from_ref(&root));
    h.app.browser.set_folders(vec![root]);
    h.app.browser.refresh();
    // (After the first frame, which reads the sets folder.)
    h.frame();
    h.app.browser.fill_empty_items();
}

fn open_arrow(h: &mut Harness, start: &str) {
    let shapes = pane(h);
    let at = text_left(h, &shapes, start);
    let gap = crate::widgets::tree_arrow_centre_gap(h.ctx.global_style().spacing.indent);
    let y = row(h, &shapes, start).0.center().y;
    click(h, Pos2::new(at - gap, y), egui::PointerButton::Primary);
}

#[test]
fn leaf_and_folder_rows_of_a_level_start_alike_and_a_child_is_one_step_in() {
    let mut h = themed("tree-rows-indent");
    setup(&mut h);
    open_arrow(&mut h, "Gigs");
    open_arrow(&mut h, "Music");
    open_arrow(&mut h, "Mixing");
    let s = pane(&mut h);
    let step = h.ctx.global_style().spacing.indent;
    let near = |a: f32, b: f32, what: &str| assert!((a - b).abs() < 0.5, "{what}: {a} vs {b}");
    let (plain, sets, loops) = (
        text_left(&h, &s, "Plain"),
        text_left(&h, &s, "Gigs"),
        text_left(&h, &s, "Loops"),
    );
    near(plain, sets, "a playlist and a playlist folder");
    near(
        plain,
        loops + step,
        "a playlist is one step in from its PLAYLISTS caption",
    );
    near(
        text_left(&h, &s, "Inner"),
        sets + step,
        "a playlist in a folder",
    );
    let music = text_left(&h, &s, "Music");
    near(music, sets, "a music folder and a playlist folder");
    let (mixing, newest) = (text_left(&h, &s, "Mixing"), text_left(&h, &s, "Newest"));
    near(mixing, music + step, "a folder in a folder");
    near(newest, mixing, "a folder with an arrow and one without");
    near(text_left(&h, &s, "Deep"), mixing + step, "two levels in");
}

#[test]
fn the_rows_of_the_pane_share_their_ink() {
    let mut h = themed("tree-rows-ink");
    setup(&mut h);
    open_arrow(&mut h, "Music");
    let s = pane(&mut h);
    let reference = row(&h, &s, "Loops").1;
    for start in ["Plain", "Gigs", "Music", "Mixing", "PLAYLISTS", "FOLDERS"] {
        assert_eq!(row(&h, &s, start).1, reference, "{start}");
    }
}

#[test]
fn the_pluses_sit_at_the_right_end_of_their_rows() {
    let mut h = themed("tree-rows-plus");
    setup(&mut h);
    let s = pane(&mut h);
    let right = h.app.browser.kept_left_width();
    let plus = |s: &[ClippedShape], y: f32| -> f32 {
        let mut best = f32::MIN;
        for c in s {
            plus_walk(&c.shape, y, &mut best);
        }
        best
    };
    for start in ["Collections", "PLAYLISTS", "FOLDERS"] {
        let y = row(&h, &s, start).0.center().y;
        let at = plus(&s, y);
        assert!(
            at > right - 30.0,
            "{start}: the + ends at {at}, pane {right}"
        );
    }
}

#[test]
fn a_right_click_on_a_playlist_folder_offers_rename() {
    let mut h = themed("tree-rows-folder-menu");
    setup(&mut h);
    let shapes = pane(&mut h);
    let sets = row(&h, &shapes, "Gigs").0;
    click(&mut h, sets.center(), egui::PointerButton::Secondary);
    let shapes = frame_with(&mut h, Vec::new());
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    let mut found = Vec::new();
    for s in &shapes {
        walk(&s.shape, "Rename", whole, &mut found);
    }
    assert_eq!(found.len(), 1, "the folder menu offers Rename: {found:?}");
}
