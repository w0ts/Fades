//! The track list drawn for real: its column headers (order, moving them by
//! dragging or from the menu, kept through the settings) and the rating popup.

use eframe::egui::{self, Event, PointerButton, Pos2, Rect, Shape, vec2};

use super::table::Pending;
use super::*;
use crate::columns::{BrowserColumn, ColumnLayout};
use crate::prefs::Settings;

pub(super) fn browser() -> Browser {
    let mut b = Browser::with_library(Library::open_in_memory().map_err(|e| e.to_string()));
    let paths = [
        PathBuf::from("/m/Ann - A.mp3"),
        PathBuf::from("/m/Bob - B.mp3"),
    ];
    assert_eq!(b.add_files(&paths).len(), 2);
    b
}

pub(super) fn context() -> egui::Context {
    let ctx = egui::Context::default();
    crate::theme::apply(&ctx);
    ctx
}

/// Draws the browser once and returns every text on screen with its place.
pub(super) fn frame(
    b: &mut Browser,
    ctx: &egui::Context,
    events: Vec<Event>,
) -> Vec<(String, Rect)> {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1800.0, 700.0))),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        b.ui(ui, (2, [false; 4]), None);
    });
    output.textures_delta.clear();
    output
        .shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect()
}

/// The column headers drawn, left to right, with their places.
pub(super) fn headers(texts: &[(String, Rect)]) -> Vec<(BrowserColumn, Rect)> {
    let mut found: Vec<(BrowserColumn, Rect)> = texts
        .iter()
        .filter_map(|(text, rect)| {
            let name = text.trim_end_matches([' ', '▲', '▼', '△', '▽']);
            BrowserColumn::ALL
                .into_iter()
                .find(|c| c.name().to_uppercase() == name)
                .map(|c| (c, *rect))
        })
        .collect();
    found.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    found
}

fn drawn(b: &mut Browser, ctx: &egui::Context) -> Vec<BrowserColumn> {
    frame(b, ctx, Vec::new());
    headers(&frame(b, ctx, Vec::new()))
        .into_iter()
        .map(|(c, _)| c)
        .collect()
}

pub(super) fn place(b: &mut Browser, ctx: &egui::Context, column: BrowserColumn) -> Rect {
    headers(&frame(b, ctx, Vec::new()))
        .into_iter()
        .find(|(c, _)| *c == column)
        .map(|(_, r)| r)
        .unwrap()
}

pub(super) fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

use BrowserColumn::{Artist, Bpm, Key, Time, Title};

#[test]
fn a_reordered_layout_draws_its_headers_in_order_and_keeps_it_in_the_settings() {
    let ctx = context();
    let mut b = browser();
    b.columns = ColumnLayout::from_shown(&[Title, Artist, Bpm, Key, Time]);
    assert_eq!(drawn(&mut b, &ctx), [Title, Artist, Bpm, Key, Time]);
    b.columns.move_column(Key, Title, false);
    assert_eq!(drawn(&mut b, &ctx), [Key, Title, Artist, Bpm, Time]);

    let saved = Settings {
        browser_columns: b.columns.clone(),
        ..Settings::default()
    };
    let text = serde_json::to_string(&saved).unwrap();
    let (loaded, rejected) = Settings::from_json(&text);
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(loaded.browser_columns, b.columns);
    let mut again = browser();
    again.columns = loaded.browser_columns;
    assert_eq!(drawn(&mut again, &ctx), [Key, Title, Artist, Bpm, Time]);
}

#[test]
fn settings_without_an_order_or_with_a_removed_column_still_load() {
    let (old, rejected) = Settings::from_json(r#"{"browser_columns":["Title","Bpm"]}"#);
    assert_eq!(rejected, Vec::<String>::new());
    assert_eq!(old.browser_columns.visible(), [Title, Bpm]);
    let (none, _) = Settings::from_json("{}");
    assert_eq!(none.browser_columns, ColumnLayout::default());
    let gone = r#"{"browser_columns":{"order":["Bpm","Gone","Title"],"hidden":[]}}"#;
    let (gone, rejected) = Settings::from_json(gone);
    assert!(rejected.is_empty(), "the layout is kept: {rejected:?}");
    assert_eq!(gone.browser_columns.visible(), [Bpm, Title]);
}

#[test]
fn the_left_pane_width_is_kept_in_the_settings_and_old_files_take_the_first_width() {
    let (old, rejected) = Settings::from_json("{}");
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(old.browser_left_width, LEFT_PANE_WIDTH);
    let (bad, rejected) =
        Settings::from_json(r#"{"browser_left_width":"wide","browser_columns":["Title"]}"#);
    assert_eq!(
        rejected,
        ["browser_left_width"],
        "only that field is refused"
    );
    assert_eq!(bad.browser_left_width, LEFT_PANE_WIDTH);
    assert_eq!(bad.browser_columns.visible(), [Title]);

    let (saved, _) = Settings::from_json(r#"{"browser_left_width":320.0}"#);
    let mut b = browser();
    b.set_left_width(saved.browser_left_width);
    assert_eq!(b.kept_left_width(), 320.0);
    b.set_left_width(9000.0);
    assert_eq!(b.kept_left_width(), 500.0, "inside the drag range");
    b.set_left_width(f32::NAN);
    assert_eq!(b.kept_left_width(), LEFT_PANE_WIDTH);
}

#[test]
fn the_left_pane_width_is_kept_once_the_drag_is_over() {
    let ctx = context();
    let mut b = browser();
    let at = Pos2::new(900.0, 650.0);
    frame(&mut b, &ctx, vec![Event::PointerMoved(at)]);
    frame(&mut b, &ctx, vec![button(at, PointerButton::Primary, true)]);
    b.left_width = 300.0;
    frame(&mut b, &ctx, Vec::new());
    assert_eq!(
        b.kept_left_width(),
        LEFT_PANE_WIDTH,
        "not while the button is down"
    );
    frame(
        &mut b,
        &ctx,
        vec![button(at, PointerButton::Primary, false)],
    );
    frame(&mut b, &ctx, Vec::new());
    assert_eq!(b.kept_left_width(), 300.0);
}

#[test]
fn dragging_a_header_moves_the_column_and_does_not_sort() {
    let ctx = context();
    let mut b = browser();
    b.columns = ColumnLayout::from_shown(&[Title, Artist, Bpm, Key]);
    assert_eq!(drawn(&mut b, &ctx), [Title, Artist, Bpm, Key]);
    let from = place(&mut b, &ctx, Title).center();
    let bpm = place(&mut b, &ctx, Bpm);
    let key = place(&mut b, &ctx, Key);
    // The right half of the BPM header, just before Key: Title lands after it.
    let to = Pos2::new(key.left() - 8.0, bpm.center().y);
    frame(&mut b, &ctx, vec![Event::PointerMoved(from)]);
    frame(
        &mut b,
        &ctx,
        vec![button(from, PointerButton::Primary, true)],
    );
    for step in 1..=8 {
        let at = from + (to - from) * (step as f32 / 8.0);
        frame(&mut b, &ctx, vec![Event::PointerMoved(at)]);
    }
    frame(
        &mut b,
        &ctx,
        vec![button(to, PointerButton::Primary, false)],
    );
    frame(&mut b, &ctx, Vec::new());
    assert_eq!(drawn(&mut b, &ctx), [Artist, Bpm, Title, Key]);
    assert_eq!(b.sort, [], "the end of a drag is not a click");
}

#[test]
fn a_click_on_a_header_still_sorts() {
    let ctx = context();
    let mut b = browser();
    b.columns = ColumnLayout::from_shown(&[Title, Artist, Bpm]);
    drawn(&mut b, &ctx);
    let at = place(&mut b, &ctx, Artist).center();
    frame(&mut b, &ctx, vec![Event::PointerMoved(at)]);
    frame(&mut b, &ctx, vec![button(at, PointerButton::Primary, true)]);
    frame(
        &mut b,
        &ctx,
        vec![button(at, PointerButton::Primary, false)],
    );
    assert_eq!(b.sort, [(Artist, true)]);
    assert_eq!(drawn(&mut b, &ctx), [Title, Artist, Bpm]);
}

pub(super) fn click_text(b: &mut Browser, ctx: &egui::Context, text: &str) {
    let at = frame(b, ctx, Vec::new())
        .into_iter()
        .find(|(t, _)| t == text)
        .unwrap_or_else(|| panic!("no {text} on screen"))
        .1
        .center();
    frame(b, ctx, vec![Event::PointerMoved(at)]);
    frame(b, ctx, vec![button(at, PointerButton::Primary, true)]);
    frame(b, ctx, vec![button(at, PointerButton::Primary, false)]);
}

#[test]
fn the_header_menu_moves_its_column_left_and_right() {
    let ctx = context();
    let mut b = browser();
    b.columns = ColumnLayout::from_shown(&[Title, Artist, Bpm, Key]);
    drawn(&mut b, &ctx);
    let at = place(&mut b, &ctx, Bpm).center();
    frame(&mut b, &ctx, vec![Event::PointerMoved(at)]);
    frame(
        &mut b,
        &ctx,
        vec![button(at, PointerButton::Secondary, true)],
    );
    frame(
        &mut b,
        &ctx,
        vec![button(at, PointerButton::Secondary, false)],
    );
    click_text(&mut b, &ctx, "Move left");
    click_text(&mut b, &ctx, "Move left");
    assert_eq!(b.columns.visible(), [Bpm, Title, Artist, Key]);
    click_text(&mut b, &ctx, "Move right");
    assert_eq!(b.columns.visible(), [Title, Bpm, Artist, Key]);
    assert!(b.columns_menu_at.is_some(), "the menu stays open");
    assert_eq!(b.sort, [], "a right-click does not sort");
}

fn click(b: &mut Browser, ctx: &egui::Context, at: Pos2) {
    frame(b, ctx, vec![Event::PointerMoved(at)]);
    frame(b, ctx, vec![button(at, PointerButton::Primary, true)]);
    frame(b, ctx, vec![button(at, PointerButton::Primary, false)]);
    frame(b, ctx, Vec::new());
}

/// The third small star of the row titled `title`.
fn row_star(b: &mut Browser, ctx: &egui::Context, title: &str) -> Pos2 {
    let rating = place(b, ctx, BrowserColumn::Rating);
    let row = frame(b, ctx, Vec::new())
        .into_iter()
        .find(|(t, _)| t == title)
        .unwrap_or_else(|| panic!("no row {title}"))
        .1;
    Pos2::new(
        rating.left() + crate::star_rating::STAR_WIDTH * 2.5,
        row.center().y,
    )
}

/// The large stars of the open popup, left to right.
fn popup_stars(b: &mut Browser, ctx: &egui::Context) -> Vec<Rect> {
    let mut stars: Vec<Rect> = frame(b, ctx, Vec::new())
        .into_iter()
        .filter(|(t, r)| t == "★" && r.height() > 20.0)
        .map(|(_, r)| r)
        .collect();
    stars.sort_by(|a, b| a.left().total_cmp(&b.left()));
    stars
}

fn ratings(b: &Browser) -> Vec<u8> {
    b.view.iter().map(|&id| b.row(id).unwrap().rating).collect()
}

fn popup_browser(ctx: &egui::Context) -> Browser {
    let mut b = browser();
    let paths = [PathBuf::from("/m/Cid - C.mp3")];
    assert_eq!(b.add_files(&paths).len(), 1);
    b.columns = ColumnLayout::from_shown(&[Title, BrowserColumn::Rating, Bpm]);
    drawn(&mut b, ctx);
    b
}

#[test]
fn a_click_on_stars_opens_the_popup_and_only_a_pick_rates() {
    let ctx = context();
    let mut b = popup_browser(&ctx);
    let star = row_star(&mut b, &ctx, "B");
    click(&mut b, &ctx, star);
    assert_eq!(ratings(&b), [0, 0, 0], "the click itself rates nothing");
    let texts = frame(&mut b, &ctx, Vec::new());
    assert!(texts.iter().any(|(t, _)| t == "Bob - B"), "names the track");
    let stars = popup_stars(&mut b, &ctx);
    assert_eq!(stars.len(), 5);
    click(&mut b, &ctx, stars[3].center());
    assert_eq!(ratings(&b), [0, 204, 0]);
    assert!(b.rating_popup.is_none(), "a pick closes it");

    let star = row_star(&mut b, &ctx, "B");
    click(&mut b, &ctx, star);
    assert!(b.rating_popup.is_some());
    click(&mut b, &ctx, Pos2::new(1700.0, 650.0));
    assert!(b.rating_popup.is_none(), "a click outside closes it");
    assert_eq!(ratings(&b), [0, 204, 0], "and changes nothing");

    let star = row_star(&mut b, &ctx, "B");
    click(&mut b, &ctx, star);
    frame(
        &mut b,
        &ctx,
        vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(b.rating_popup.is_none(), "Escape closes it");
    assert_eq!(ratings(&b), [0, 204, 0]);

    let star = row_star(&mut b, &ctx, "B");
    click(&mut b, &ctx, star);
    click_text(&mut b, &ctx, "No rating");
    assert_eq!(ratings(&b), [0, 0, 0]);
}

#[test]
fn stars_inside_a_selection_rate_the_whole_selection() {
    let ctx = context();
    let mut b = popup_browser(&ctx);
    b.apply(Pending::Click(0, false, false));
    b.apply(Pending::Click(2, false, true));
    let star = row_star(&mut b, &ctx, "C");
    click(&mut b, &ctx, star);
    assert_eq!(b.selected_rows().len(), 2, "the selection is kept");
    let texts = frame(&mut b, &ctx, Vec::new());
    assert!(texts.iter().any(|(t, _)| t == "2 tracks"));
    let stars = popup_stars(&mut b, &ctx);
    click(&mut b, &ctx, stars[0].center());
    assert_eq!(ratings(&b), [51, 0, 51]);
}

/// The User, 2026-12-26 (a friend's report, on a phone): the line showed
/// where the playlist would land, but the finger lifted moved nothing. A
/// finger is gone in the frame it lifts; a mouse stays.
#[test]
fn a_playlist_let_go_by_a_finger_or_the_mouse_moves_to_the_other_folder() {
    for (finger, phone) in [(false, false), (true, false), (true, true)] {
        let case = format!("finger {finger} phone {phone}");
        let mut b = browser();
        b.set_phone(phone);
        let lib = b.library().unwrap();
        let mut node = |parent, kind, name| lib.create_node(parent, kind, name, None).unwrap();
        let from = node(None, NodeKind::Folder, "From");
        let moved = node(Some(from), NodeKind::Playlist, "Moved");
        let to = node(None, NodeKind::Folder, "Zto");
        node(Some(to), NodeKind::Playlist, "Beside");
        b.refresh();
        let ctx = context();
        frame(&mut b, &ctx, vec![]);
        let texts = frame(&mut b, &ctx, vec![]);
        let place = |name: &str| {
            let found = texts.iter().find(|(t, _)| t == name);
            found
                .unwrap_or_else(|| panic!("{case}: no {name} in {texts:?}"))
                .1
        };
        let (start, end) = (place("Moved").center(), place("Beside"));
        let end = end.center() + vec2(0.0, 4.0);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut b, &ctx, vec![Event::PointerMoved(start)]);
        frame(&mut b, &ctx, vec![button(start, true)]);
        for k in 1..=8 {
            let at = start + (end - start) * (k as f32 / 8.0);
            frame(&mut b, &ctx, vec![Event::PointerMoved(at)]);
        }
        let mut lifted = vec![button(end, false)];
        if finger {
            lifted.push(Event::PointerGone);
        }
        frame(&mut b, &ctx, lifted);
        let parent = b.nodes.iter().find(|n| n.id == moved).unwrap().parent;
        assert_eq!(parent, Some(to), "{case}");
    }
}
