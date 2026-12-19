//! A loaded deck's header (cover and names) drags its track: into a
//! playlist, the Track Editor or another deck. A click on the cover opens
//! no file picker on the desktop.

use eframe::egui::{self, Pos2, Rect, vec2};
use fades_library::{NodeKind, TextField};

use super::cues::{frame_with, texts};
use super::{Harness, silent_wav};
use crate::sample_view::DeckDrag;

const TITLE: &str = "A Very Long Track Title That Goes On And On (Extended Remix Remastered)";
const ARTIST: &str = "An Artist With A Long Name";
/// A wide window and a laptop's.
const WINDOWS: [(f32, f32); 2] = [(2576.0, 1400.0), (1440.0, 900.0)];

fn press(at: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn loaded_deck_a(h: &mut Harness) -> i64 {
    let id = h.tracks(&["Drag"])[0];
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| app.decks[0].track_id() == Some(id));
    h.frame();
    h.frame();
    id
}

/// Presses at `from` and slides away from it, in small steps.
fn drag_from(h: &mut Harness, from: Pos2) {
    frame_with(h, vec![egui::Event::PointerMoved(from), press(from, true)]);
    for step in 1..=4 {
        let at = from + vec2(12.0 * step as f32, 6.0 * step as f32);
        frame_with(h, vec![egui::Event::PointerMoved(at)]);
    }
}

#[test]
fn dragging_a_loaded_decks_cover_starts_a_deck_drag() {
    let mut h = Harness::new("deck-drag-cover");
    loaded_deck_a(&mut h);
    let card = h.app.decks[0].card_rect().expect("deck A was drawn");
    drag_from(&mut h, card.min + vec2(40.0, 40.0));
    let drag = egui::DragAndDrop::payload::<DeckDrag>(&h.ctx);
    assert_eq!(drag.map(|d| d.0), Some(0), "the header carries deck A");
}

#[test]
fn an_empty_deck_offers_no_drag() {
    let mut h = Harness::new("deck-drag-empty");
    h.frame();
    let card = h.app.decks[0].card_rect().expect("deck A was drawn");
    drag_from(&mut h, card.min + vec2(40.0, 40.0));
    assert!(egui::DragAndDrop::payload::<DeckDrag>(&h.ctx).is_none());
}

#[test]
fn a_deck_dropped_on_another_loads_its_track_there() {
    let mut h = Harness::new("deck-drag-drop");
    let id = loaded_deck_a(&mut h);
    h.app.load_from_deck(1, 0);
    h.until("deck B loads the track", |app| {
        app.decks[1].track_id() == Some(id)
    });
}

#[test]
fn a_file_outside_the_library_loads_on_the_other_deck_too() {
    let mut h = Harness::new("deck-drag-file");
    let file = silent_wav(&h.dir, "Outside");
    h.app.load_dropped_file(0, file.clone());
    h.until("deck A loads the file", |app| app.decks[0].cues().is_some());
    let on_a = h.app.decks[0].loaded_names().map(|n| n.2.to_path_buf());
    assert_eq!(on_a, Some(file));
    h.app.load_from_deck(1, 0);
    h.until("deck B loads it", |app| app.decks[1].cues().is_some());
    assert_eq!(h.app.decks[1].track_id(), None);
}

#[test]
fn a_deck_does_not_copy_itself() {
    let mut h = Harness::new("deck-drag-self");
    let id = loaded_deck_a(&mut h);
    h.app.load_from_deck(0, 0);
    h.frame();
    assert_eq!(h.app.decks[0].track_id(), Some(id));
}

/// A window of `size` with deck A holding a long-named track, and an empty
/// playlist in the tree: the track and the playlist.
fn staged(h: &mut Harness, (width, height): (f32, f32)) -> (i64, i64) {
    h.screen = vec2(width, height);
    h.big_view_in_decks();
    let id = h.tracks(&["Drag"])[0];
    let lib = h.app.browser.library().unwrap();
    lib.set_text(id, TextField::Title, TITLE).unwrap();
    lib.set_text(id, TextField::Artist, ARTIST).unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Friday", None)
        .unwrap();
    h.app.browser.refresh();
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| app.decks[0].track_id() == Some(id));
    for _ in 0..3 {
        h.frame();
    }
    (id, list)
}

fn card(h: &Harness, deck: usize) -> Rect {
    h.app.decks[deck].card_rect().expect("the deck was drawn")
}

/// Where a text starting with `start` is painted.
fn painted(h: &mut Harness, start: &str) -> Vec<Rect> {
    let shapes = frame_with(h, Vec::new());
    texts(&shapes)
        .into_iter()
        .filter(|(text, _)| text.starts_with(start))
        .map(|(_, rect)| rect)
        .collect()
}

/// A point on deck A's header: its cover, its title or its artist.
fn handle(h: &mut Harness, which: &str) -> Pos2 {
    let a = card(h, 0);
    let text = match which {
        "cover" => return a.min + vec2(40.0, 40.0),
        "title" => TITLE,
        _ => ARTIST,
    };
    let rect = painted(h, text)
        .into_iter()
        .find(|r| a.contains(r.min))
        .expect("the header names the track");
    rect.left_center() + vec2(20.0, 0.0)
}

/// Presses at `from`, slides to `to` and holds there.
fn hold_over(h: &mut Harness, from: Pos2, to: Pos2) {
    frame_with(h, vec![egui::Event::PointerMoved(from)]);
    frame_with(h, vec![press(from, true)]);
    for step in 1..=10 {
        let at = from.lerp(to, step as f32 / 10.0);
        frame_with(h, vec![egui::Event::PointerMoved(at)]);
    }
}

fn drag_and_drop(h: &mut Harness, from: Pos2, to: Pos2) {
    hold_over(h, from, to);
    frame_with(h, vec![press(to, false)]);
    h.frame();
}

#[test]
fn a_decks_header_dropped_anywhere_on_the_other_deck_loads_it() {
    for window in WINDOWS {
        for from in ["cover", "title", "artist"] {
            for to in ["header", "middle", "bottom"] {
                let mut h = Harness::new("deck-drag-onto-deck");
                let (id, _) = staged(&mut h, window);
                let b = card(&h, 1);
                let target = match to {
                    "header" => b.min + vec2(200.0, 30.0),
                    "middle" => b.center(),
                    _ => b.center_bottom() - vec2(0.0, 20.0),
                };
                let start = handle(&mut h, from);
                drag_and_drop(&mut h, start, target);
                h.until(&format!("{window:?} {from} to {to}"), |app| {
                    app.decks[1].track_id() == Some(id)
                });
            }
        }
    }
}

#[test]
fn a_decks_header_dropped_on_a_playlist_adds_the_track() {
    for window in WINDOWS {
        for from in ["cover", "title", "artist"] {
            let mut h = Harness::new("deck-drag-onto-list");
            let (id, list) = staged(&mut h, window);
            let row = painted(&mut h, "Friday")[0];
            let start = handle(&mut h, from);
            drag_and_drop(&mut h, start, row.center());
            let tracks = h.app.browser.library().unwrap().node_tracks(list).unwrap();
            assert_eq!(tracks, [id], "{window:?} from the {from}");
        }
    }
}

#[test]
fn a_decks_header_dropped_on_the_track_editor_opens_it() {
    for window in WINDOWS {
        for from in ["cover", "title"] {
            let mut h = Harness::new("deck-drag-onto-editor");
            h.app.settings.show_track_editor = true;
            staged(&mut h, window);
            let entry = painted(&mut h, "Track Editor")[0];
            let start = handle(&mut h, from);
            drag_and_drop(&mut h, start, entry.center());
            assert!(
                h.app.browser.editor_page_open(),
                "{window:?} from the {from}"
            );
        }
    }
}

#[test]
fn a_dragged_deck_shows_its_title_at_the_pointer() {
    let mut h = Harness::new("deck-drag-preview");
    staged(&mut h, WINDOWS[1]);
    let start = handle(&mut h, "cover");
    let at = card(&h, 1).center();
    hold_over(&mut h, start, at);
    let chip = painted(&mut h, "♫  ");
    // Just under the pointer (egui keeps it inside the window).
    assert!(
        chip.iter().any(|r| r.top() > at.y && r.top() < at.y + 40.0),
        "{chip:?}"
    );
}

#[test]
fn a_deck_dropped_back_on_itself_stays_as_it_was() {
    let mut h = Harness::new("deck-drag-back");
    let (id, _) = staged(&mut h, WINDOWS[1]);
    let start = handle(&mut h, "cover");
    let own = card(&h, 0).center();
    drag_and_drop(&mut h, start, own);
    assert_eq!(h.app.decks[0].track_id(), Some(id));
    assert_eq!(h.app.decks[1].track_id(), None);
}

#[test]
fn a_library_row_dropped_on_a_decks_header_loads_it() {
    let mut h = Harness::new("deck-drag-row");
    staged(&mut h, WINDOWS[1]);
    let a = card(&h, 0);
    let row = painted(&mut h, TITLE)
        .into_iter()
        .find(|r| r.top() > a.bottom())
        .expect("the list shows the track");
    let target = card(&h, 1).min + vec2(200.0, 30.0);
    drag_and_drop(&mut h, row.left_center() + vec2(20.0, 0.0), target);
    h.until("deck B loads the row", |app| {
        app.decks[1].track_id().is_some()
    });
}

#[test]
fn a_right_click_on_the_title_offers_the_browser() {
    let mut h = Harness::new("deck-drag-menu");
    staged(&mut h, WINDOWS[1]);
    let at = handle(&mut h, "title");
    for pressed in [true, false] {
        frame_with(
            &mut h,
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    h.frame();
    assert_ne!(painted(&mut h, "Open in library"), []);
}
