//! The waveforms above the decks are dragged taller and shorter on the
//! bottom edge of the lowest one (`app::strip_size`).

use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2};

use super::Harness;
use super::layout::{check_rows, set_row_at, themed};
use crate::deck_view::WaveAbove::{self, Big, Off, Small};

fn frame_with(h: &mut Harness, events: Vec<Event>) {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, h.screen)),
        events,
        ..RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// Presses the edge, drags it by `by` in two moves and lets go.
fn drag_edge(h: &mut Harness, by: f32) {
    let from = edge(h);
    let to = |share: f32| pos2(from.x, from.y + by * share);
    frame_with(h, vec![Event::PointerMoved(from)]);
    frame_with(h, vec![button(from, true)]);
    frame_with(h, vec![Event::PointerMoved(to(0.5))]);
    frame_with(h, vec![Event::PointerMoved(to(1.0))]);
    frame_with(h, vec![]);
    frame_with(h, vec![button(to(1.0), false)]);
    settle(h);
}

fn settle(h: &mut Harness) {
    for _ in 0..3 {
        h.frame();
    }
}

/// On the edge between the lowest strip and the decks under it, two points
/// off its line.
fn edge(h: &Harness) -> Pos2 {
    let row = h.app.drawn_rows.last().expect("rows drawn");
    let card = row.mixer.expect("a mixer").card;
    pos2(h.screen.x * 0.7, card.top() - 2.0)
}

fn with_strips(name: &str, count: usize, rows: [WaveAbove; 2]) -> Harness {
    let mut h = themed(name);
    h.app.settings.deck_count = count;
    for (row, wave) in rows.into_iter().enumerate() {
        set_row_at(&mut h, row, wave);
    }
    settle(&mut h);
    h
}

fn heights(h: &Harness) -> Vec<Option<f32>> {
    h.app.decks[..h.app.settings.deck_count]
        .iter()
        .map(crate::deck_view::DeckView::parallel_strip)
        .collect()
}

fn card_heights(h: &Harness) -> Vec<f32> {
    let cards = h.app.drawn_rows.iter().filter_map(|r| r.mixer);
    cards.map(|m| m.card.height()).collect()
}

#[test]
fn two_decks_grow_together_and_the_library_gives_the_room() {
    let mut h = with_strips("strip-size-two", 2, [Big, Off]);
    let (cards, browser, y) = (card_heights(&h), h.app.browser_top, edge(&h).y);
    drag_edge(&mut h, 60.0);
    assert_eq!(heights(&h), [Some(121.0); 2]);
    assert!((edge(&h).y - y - 60.0).abs() < 0.5, "the edge follows");
    assert_eq!(card_heights(&h), cards, "the decks keep their size");
    assert!((h.app.browser_top - browser - 60.0).abs() < 0.5);
    check_rows(&h, "taller strips");
    drag_edge(&mut h, -500.0);
    assert_eq!(heights(&h), [Some(68.0); 2], "never under the least");
}

#[test]
fn four_decks_grow_together_from_the_edge_over_c_and_d() {
    let mut h = with_strips("strip-size-four", 4, [Big, Big]);
    let (cards, y) = (card_heights(&h), edge(&h).y);
    drag_edge(&mut h, 40.0);
    assert_eq!(heights(&h), [Some(101.0); 4]);
    assert!((edge(&h).y - y - 40.0).abs() < 0.5, "the edge follows");
    assert_eq!(card_heights(&h), cards);
    check_rows(&h, "four taller strips");
}

#[test]
fn interleaved_strips_are_dragged_the_same_way() {
    let mut h = with_strips("strip-size-interleaved", 2, [Big, Off]);
    for deck in &mut h.app.decks[..2] {
        deck.set_parts(deck.parts().with_paired_lanes(true));
    }
    settle(&mut h);
    drag_edge(&mut h, 60.0);
    let strips = [0, 1].map(|d| h.app.decks[d].strip_rect().expect("a strip"));
    assert_eq!(strips[0], strips[1], "one strip for both");
    assert!((strips[0].height() - 243.0).abs() < 0.5, "{strips:?}");
}

#[test]
fn the_drag_stops_where_the_library_would_get_too_small() {
    let mut h = with_strips("strip-size-room", 2, [Big, Off]);
    h.screen.y = 860.0;
    settle(&mut h);
    let cards = card_heights(&h);
    drag_edge(&mut h, 800.0);
    let tall = heights(&h)[0].expect("a strip");
    assert!(tall > 91.0);
    let library = h.screen.y - h.app.browser_top;
    assert!(library >= super::super::layout::BROWSER_MIN, "{library}");
    assert_eq!(card_heights(&h), cards, "the decks keep their size");
    // What is kept is what showed: the way back starts at once.
    drag_edge(&mut h, -20.0);
    assert_eq!(heights(&h)[0], Some(tall - 10.0));
    // A shorter window takes from the strips, a taller one gives it back.
    let kept = h.app.settings.strip_scale;
    h.screen.y -= 60.0;
    settle(&mut h);
    assert!(heights(&h)[0].expect("a strip") < tall - 10.0);
    assert_eq!(card_heights(&h), cards);
    h.screen.y += 60.0;
    settle(&mut h);
    assert_eq!(heights(&h)[0], Some(tall - 10.0));
    assert!((h.app.settings.strip_scale - kept).abs() < f32::EPSILON);
}

#[test]
fn a_double_click_goes_back_and_the_height_is_saved() {
    let mut h = with_strips("strip-size-double", 4, [Big, Small]);
    drag_edge(&mut h, 126.0);
    assert_eq!(
        heights(&h),
        [Some(136.0), Some(136.0), Some(52.0), Some(52.0)],
        "both sizes by the same share"
    );
    let text = serde_json::to_string(&h.app.settings).unwrap();
    let (back, rejected) = crate::prefs::Settings::from_json(&text);
    assert_eq!(rejected, Vec::<String>::new());
    assert!((back.strip_scale - 1.5).abs() < 0.001);
    let at = edge(&h);
    frame_with(&mut h, vec![Event::PointerMoved(at)]);
    for pressed in [true, false, true, false] {
        frame_with(&mut h, vec![button(at, pressed)]);
    }
    settle(&mut h);
    assert_eq!(
        heights(&h),
        [Some(91.0), Some(91.0), Some(35.0), Some(35.0)]
    );
}

#[test]
fn without_strips_there_is_no_edge_to_drag() {
    let mut h = with_strips("strip-size-none", 2, [Off, Off]);
    drag_edge(&mut h, 60.0);
    assert!((h.app.settings.strip_scale - 1.0).abs() < f32::EPSILON);
}
