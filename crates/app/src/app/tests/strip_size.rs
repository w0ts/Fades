//! The waveforms above the decks are dragged taller and shorter on the
//! bottom edge of each row's lowest one (`app::strip_size`).

use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2};

use super::Harness;
use super::layout::{check_rows, set_row_at, themed};
use crate::deck_view::BigWave::{self, Above, InDeck, Interleaved};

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
    drag_from(h, from, by);
}

fn drag_from(h: &mut Harness, from: Pos2, by: f32) {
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

/// On the edge between A and B's strips and C and D's.
fn middle_edge(h: &Harness) -> Pos2 {
    let strip = h.app.decks[1].strip_rect().expect("B's strip");
    pos2(h.screen.x * 0.7, strip.bottom() - 2.0)
}

fn with_strips(name: &str, count: usize, rows: [BigWave; 2]) -> Harness {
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
    let mut h = with_strips("strip-size-two", 2, [Above, InDeck]);
    let (cards, browser, y) = (card_heights(&h), h.app.browser_top, edge(&h).y);
    drag_edge(&mut h, 60.0);
    assert_eq!(heights(&h), [Some(121.0); 2]);
    assert!((edge(&h).y - y - 60.0).abs() < 0.5, "the edge follows");
    assert_eq!(card_heights(&h), cards, "the decks keep their size");
    assert!((h.app.browser_top - browser - 60.0).abs() < 0.5);
    check_rows(&h, "taller strips");
    drag_edge(&mut h, -500.0);
    assert_eq!(heights(&h), [Some(35.0); 2], "never under the least");
}

#[test]
fn with_four_decks_each_row_has_its_own_edge() {
    for wave in [Above, Interleaved] {
        let mut h = with_strips("strip-size-four", 4, [wave; 2]);
        let (cards, low, middle) = (card_heights(&h), edge(&h).y, middle_edge(&h));
        drag_from(&mut h, middle, 40.0);
        assert_eq!(
            heights(&h),
            [Some(111.0), Some(111.0), Some(91.0), Some(91.0)],
            "the line between B and C is A and B's"
        );
        assert!((middle_edge(&h).y - middle.y - 40.0).abs() < 0.5);
        assert!((edge(&h).y - low - 40.0).abs() < 0.5, "C and D move down");
        drag_edge(&mut h, -20.0);
        assert_eq!(
            heights(&h),
            [Some(111.0), Some(111.0), Some(81.0), Some(81.0)],
            "the line over C and D's decks is theirs"
        );
        assert_eq!(card_heights(&h), cards, "the decks keep their size");
        check_rows(&h, "each row its own height");
    }
}

#[test]
fn a_row_without_strips_leaves_one_edge_for_the_other() {
    let mut h = with_strips("strip-size-one-row", 4, [Above, InDeck]);
    drag_edge(&mut h, 40.0);
    assert_eq!(heights(&h), [Some(111.0), Some(111.0), None, None]);
    let mut h = with_strips("strip-size-other-row", 4, [InDeck, Above]);
    drag_edge(&mut h, 40.0);
    assert_eq!(heights(&h), [None, None, Some(111.0), Some(111.0)]);
}

#[test]
fn without_room_the_row_dragged_stops_and_the_other_stays_as_it_shows() {
    let mut h = with_strips("strip-size-rows-room", 4, [Above, Above]);
    drag_edge(&mut h, 2000.0);
    let tall = heights(&h)[2].expect("C's strip");
    assert!(tall > 91.0);
    // No room left: A and B's cannot grow, C and D's stay.
    let middle = middle_edge(&h);
    drag_from(&mut h, middle, 100.0);
    assert_eq!(
        heights(&h),
        [Some(91.0), Some(91.0), Some(tall), Some(tall)]
    );
    // A shorter window takes from C and D's; a drag of A and B's then
    // starts from what shows, and nothing jumps.
    h.screen.y -= 40.0;
    settle(&mut h);
    let less = heights(&h)[2].expect("C's strip");
    assert!(less < tall);
    let middle = middle_edge(&h);
    drag_from(&mut h, middle, -20.0);
    assert_eq!(
        heights(&h),
        [Some(81.0), Some(81.0), Some(less), Some(less)]
    );
}

#[test]
fn interleaved_strips_are_dragged_the_same_way() {
    let mut h = with_strips("strip-size-interleaved", 2, [Interleaved, InDeck]);
    drag_edge(&mut h, 60.0);
    let strips = [0, 1].map(|d| h.app.decks[d].strip_rect().expect("a strip"));
    assert_eq!(strips[0], strips[1], "one strip for both");
    assert!((strips[0].height() - 243.0).abs() < 0.5, "{strips:?}");
}

#[test]
fn the_drag_stops_where_the_library_would_get_too_small() {
    let mut h = with_strips("strip-size-room", 2, [Above, InDeck]);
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
    let kept = h.app.settings.strip_scales;
    h.screen.y -= 60.0;
    settle(&mut h);
    assert!(heights(&h)[0].expect("a strip") < tall - 10.0);
    assert_eq!(card_heights(&h), cards);
    h.screen.y += 60.0;
    settle(&mut h);
    assert_eq!(heights(&h)[0], Some(tall - 10.0));
    assert_eq!(h.app.settings.strip_scales, kept);
}

#[test]
fn a_double_click_goes_back_and_the_height_is_saved() {
    let mut h = with_strips("strip-size-double", 4, [Above, Above]);
    drag_edge(&mut h, 34.0);
    let middle = middle_edge(&h);
    drag_from(&mut h, middle, 40.0);
    assert_eq!(
        heights(&h),
        [Some(111.0), Some(111.0), Some(108.0), Some(108.0)]
    );
    let text = serde_json::to_string(&h.app.settings).unwrap();
    let (back, rejected) = crate::prefs::Settings::from_json(&text);
    assert_eq!(rejected, Vec::<String>::new());
    assert_eq!(back.strip_scales, h.app.settings.strip_scales);
    let at = edge(&h);
    frame_with(&mut h, vec![Event::PointerMoved(at)]);
    for pressed in [true, false, true, false] {
        frame_with(&mut h, vec![button(at, pressed)]);
    }
    settle(&mut h);
    assert_eq!(
        heights(&h),
        [Some(111.0), Some(111.0), Some(91.0), Some(91.0)],
        "only the row double-clicked"
    );
}

#[test]
fn without_strips_there_is_no_edge_to_drag() {
    let mut h = with_strips("strip-size-none", 2, [InDeck, InDeck]);
    drag_edge(&mut h, 60.0);
    assert_eq!(h.app.settings.strip_scales, [1.0; 2]);
}

/// Dragged shorter than its stems' controls need, the strip hands them to
/// the deck, and back when it is taller again; the height stays where the
/// drag left it, with two decks (the strips over the decks) and four (A and
/// B's under theirs).
#[test]
fn a_strip_too_short_for_the_stems_controls_hands_them_to_the_deck_and_back() {
    for count in [2, 4] {
        let mut h = with_strips("strip-size-controls", count, [Above, Above]);
        let ids = h.tracks(&["a", "b"]);
        for (deck, id) in ids.into_iter().enumerate() {
            h.app.load_from_library(deck, id);
        }
        h.until("both decks loaded", |app| {
            app.decks[..2]
                .iter()
                .all(|d| d.track_id().is_some() && !d.is_busy())
        });
        for deck in &mut h.app.decks[..2] {
            deck.give_stems();
        }
        settle(&mut h);
        let drag = |h: &mut Harness, by: f32| {
            let from = if count == 2 { edge(h) } else { middle_edge(h) };
            drag_from(h, from, by);
            let at = heights(h)[0].expect("a strip");
            for _ in 0..5 {
                h.frame();
                assert_eq!(heights(h)[0], Some(at), "{count} decks: it stays");
            }
            check_rows(h, "dragged");
            (at, h.app.decks[0].stems_on_strip())
        };
        assert!(h.app.decks[0].stems_on_strip(), "{count} decks: at first");
        assert_eq!(drag(&mut h, -60.0), (61.0, false), "{count} decks: shorter");
        assert_eq!(drag(&mut h, 60.0), (91.0, true), "{count} decks: taller");
    }
}
