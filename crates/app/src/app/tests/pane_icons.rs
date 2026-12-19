//! Every row and caption of the left pane carries a drawn icon before its
//! text, none an emoji, and a guest drive's row lines up with a computer's.

use eframe::egui::{self, Pos2, Rect};
use egui::epaint::{ClippedShape, Shape};
use fades_library::NodeKind;

use super::Harness;
use super::cues::{frame_with, texts};
use crate::browser::BrowserAction;
use crate::drive_watch::Mounts;
use crate::toolkit::button::{ICON_GAP, ICON_HALF};

/// The glyphs the pane's labels started with before they had drawn icons.
const EMOJI: [char; 12] = [
    '✨', '◉', '⏺', '🕘', '📋', '📁', '🔁', '⏏', '♫', '⚙', '≡', '🗂',
];

/// Every leaf shape but text, with its bounding box.
fn marks(shapes: &[ClippedShape]) -> Vec<Rect> {
    fn walk(shape: &Shape, out: &mut Vec<Rect>) {
        match shape {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            Shape::Text(_) | Shape::Noop => {}
            s => {
                let r = s.visual_bounding_rect();
                if r.is_positive() {
                    out.push(r);
                }
            }
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, &mut out);
    }
    out
}

/// The text starting with `start` inside the pane, alone.
fn label(shapes: &[ClippedShape], pane: Rect, start: &str) -> Rect {
    let found: Vec<Rect> = texts(shapes)
        .into_iter()
        .filter(|(t, r)| t.starts_with(start) && pane.contains(r.center()))
        .map(|(_, r)| r)
        .collect();
    assert_eq!(found.len(), 1, "{start}: {found:?}");
    found[0]
}

/// The shapes on the row of `text` that end left of it, within `reach`.
fn left_of(marks: &[Rect], text: Rect, reach: f32) -> Vec<Rect> {
    marks
        .iter()
        .filter(|m| {
            (m.center().y - text.center().y).abs() < text.height() / 2.0 + 2.0
                && m.right() <= text.left() + 0.5
                && m.left() >= text.left() - reach
                && m.height() < 20.0
        })
        .copied()
        .collect()
}

/// The icon drawn before `text`: the shapes in the icon's slot.
fn icon_of(marks: &[Rect], text: Rect) -> Option<Rect> {
    left_of(marks, text, 2.0 * ICON_HALF + ICON_GAP + 1.0)
        .into_iter()
        .reduce(Rect::union)
}

/// The pane with a playlist, a smartlist, a playlist folder, a music
/// folder, a guest drive (also ticked under Collection) and a person who
/// shared a playlist.
fn full_pane(h: &mut Harness) -> (Vec<ClippedShape>, Rect) {
    h.screen = egui::vec2(1500.0, 2400.0);
    let lib = h.app.browser.library().unwrap();
    let folder = lib
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .unwrap();
    lib.create_node(Some(folder), NodeKind::Playlist, "Inner", None)
        .unwrap();
    lib.create_node(None, NodeKind::Smartlist, "Clever", Some("$RATING < 1"))
        .unwrap();
    let music = h.dir.join("Music");
    std::fs::create_dir_all(music.join("Disco")).unwrap();
    h.app.set_music_folders(std::slice::from_ref(&music));
    h.app.browser.set_folders(vec![music]);
    h.app.browser.refresh();
    h.app.browser.fill_empty_items();
    super::discard_received::given(h);
    let base = h.dir.join("Drives");
    std::fs::create_dir_all(base.join("KEY")).unwrap();
    super::silent_wav(&base.join("KEY"), "Guest - Opener");
    h.app.browser.set_mounts(Mounts::under(&base));
    h.look_at_drives();
    h.until("the guest is read", |app| app.browser.guests_read());
    h.app
        .handle_browser_actions(vec![BrowserAction::GuestCollection {
            name: "KEY".into(),
            on: true,
        }]);
    h.frame();
    let shapes = frame_with(h, Vec::new());
    let pane = Rect::from_min_max(
        Pos2::ZERO,
        egui::pos2(h.app.browser.kept_left_width(), h.screen.y),
    );
    (shapes, pane)
}

#[test]
fn every_row_and_caption_of_the_pane_has_a_drawn_icon_and_none_an_emoji() {
    let mut h = super::layout::themed("pane-icons");
    h.app.settings.show_track_editor = true;
    let (shapes, pane) = full_pane(&mut h);
    let marks = marks(&shapes);
    for start in [
        "Next",
        "Collections",
        "✓  ",
        "All Sample Sets",
        "Recordings",
        "Loops",
        "History",
        "PLAYLISTS",
        "Gigs",
        "Clever",
        "FOLDERS",
        "Music",
        "GUESTS",
        "KEY",
        "RECEIVED",
        "Salim",
        "All tracks",
        "vari bpm",
        "Tagging",
        "Duplicates",
        "Track Editor",
    ] {
        let found: Vec<Rect> = texts(&shapes)
            .into_iter()
            .filter(|(t, r)| t.starts_with(start) && pane.contains(r.center()))
            .map(|(_, r)| r)
            .collect();
        assert!(!found.is_empty(), "{start} is drawn");
        for text in found {
            assert!(icon_of(&marks, text).is_some(), "{start} has an icon");
        }
    }
    let emoji: Vec<String> = texts(&shapes)
        .into_iter()
        .filter(|(t, r)| pane.contains(r.center()) && t.starts_with(EMOJI))
        .map(|(t, _)| t)
        .collect();
    assert!(emoji.is_empty(), "no emoji label: {emoji:?}");
}

#[test]
fn a_guest_drives_row_lines_up_with_a_computers_row() {
    let mut h = super::layout::themed("pane-icons-guest");
    let (shapes, pane) = full_pane(&mut h);
    let marks = marks(&shapes);
    let near = |a: f32, b: f32, what: &str| assert!((a - b).abs() < 0.5, "{what}: {a} vs {b}");
    let (key, salim) = (label(&shapes, pane, "KEY"), label(&shapes, pane, "Salim"));
    near(key.left(), salim.left(), "the names start alike");
    let (key_icon, salim_icon) = (
        icon_of(&marks, key).expect("the drive's icon"),
        icon_of(&marks, salim).expect("the computer's icon"),
    );
    near(key_icon.center().x, salim_icon.center().x, "the icons");
    // The arrow: the shape before the icon on the row.
    let arrow = |text: Rect, icon: Rect| {
        left_of(&marks, text, 60.0)
            .into_iter()
            .filter(|m| m.right() < icon.left())
            .map(|m| m.center().x)
            .reduce(f32::max)
            .expect("an arrow")
    };
    near(
        arrow(key, key_icon),
        arrow(salim, salim_icon),
        "the fold arrows",
    );
    let gigs = label(&shapes, pane, "Gigs");
    let gigs_icon = icon_of(&marks, gigs).expect("the folder's icon");
    near(
        key_icon.center().x - arrow(key, key_icon),
        gigs_icon.center().x - arrow(gigs, gigs_icon),
        "the arrow to icon gap of every folding row",
    );
}
