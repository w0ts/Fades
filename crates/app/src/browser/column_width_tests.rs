//! The track list's column widths drawn for real: a width dragged in one
//! list is kept in the others and through the settings, and a double click
//! on a column's right separator fits the column to its text.

use eframe::egui::{self, Event, PointerButton, Pos2};

use super::list_ui_tests::{browser, button, context, frame, place};
use super::*;
use crate::columns::{BrowserColumn, ColumnLayout};
use crate::prefs::Settings;

use BrowserColumn::{Artist, Bpm, Title};

/// How wide the Title column is drawn: from its header to the next one's.
fn title_width(b: &mut Browser, ctx: &egui::Context) -> f32 {
    frame(b, ctx, Vec::new());
    let spacing = ctx.global_style().spacing.item_spacing.x;
    place(b, ctx, Artist).left() - place(b, ctx, Title).left() - spacing
}

/// Where the separator right of the Title column is.
fn separator(b: &mut Browser, ctx: &egui::Context) -> Pos2 {
    let spacing = ctx.global_style().spacing.item_spacing.x;
    let artist = place(b, ctx, Artist);
    Pos2::new(artist.left() - spacing / 2.0, artist.center().y)
}

fn drag(b: &mut Browser, ctx: &egui::Context, from: Pos2, by: f32) {
    frame(b, ctx, vec![Event::PointerMoved(from)]);
    frame(b, ctx, vec![button(from, PointerButton::Primary, true)]);
    for step in 1..=6 {
        let at = from + egui::vec2(by * step as f32 / 6.0, 0.0);
        frame(b, ctx, vec![Event::PointerMoved(at)]);
    }
    let to = from + egui::vec2(by, 0.0);
    frame(b, ctx, vec![button(to, PointerButton::Primary, false)]);
    frame(b, ctx, Vec::new());
}

fn listed() -> Browser {
    let mut b = browser();
    b.columns = ColumnLayout::from_shown(&[Title, Artist, Bpm]);
    b
}

#[test]
fn a_dragged_width_is_kept_across_lists_and_the_settings() {
    let ctx = context();
    let mut b = listed();
    let first = title_width(&mut b, &ctx);
    let from = separator(&mut b, &ctx);
    drag(&mut b, &ctx, from, -80.0);
    let dragged = title_width(&mut b, &ctx);
    assert!(
        (dragged - (first - 80.0)).abs() < 2.0,
        "{first} to {dragged}"
    );
    let kept = b.columns.kept_width(Title).expect("kept");
    assert!((kept - dragged).abs() < 1.0, "{kept} {dragged}");

    // Another list (Next leads with other columns), and back.
    b.toggle_matching();
    let spacing = ctx.global_style().spacing.item_spacing.x;
    frame(&mut b, &ctx, Vec::new());
    let in_next = place(&mut b, &ctx, Artist).left() - place(&mut b, &ctx, Title).left() - spacing;
    assert!((in_next - dragged).abs() < 1.0, "in Next: {in_next}");
    b.toggle_matching();
    assert!((title_width(&mut b, &ctx) - dragged).abs() < 1.0);

    // Through the settings, as at the next start.
    let saved = Settings {
        browser_columns: b.columns.clone(),
        ..Settings::default()
    };
    let (loaded, rejected) = Settings::from_json(&serde_json::to_string(&saved).unwrap());
    assert!(rejected.is_empty(), "{rejected:?}");
    let mut again = browser();
    again.set_columns(&loaded.browser_columns);
    assert!((title_width(&mut again, &ctx) - dragged).abs() < 1.0);
}

#[test]
fn a_double_click_on_a_separator_fits_the_column_to_its_text() {
    let ctx = context();
    let mut b = listed();
    let first = title_width(&mut b, &ctx);
    let texts = frame(&mut b, &ctx, Vec::new());
    let widest = texts
        .iter()
        .filter(|(t, _)| t == "TITLE" || t == "A" || t == "B")
        .map(|(_, r)| r.width())
        .fold(0.0, f32::max);
    let want = Title.width_rule().fit(widest).unwrap();
    assert!(want < first - 50.0, "the titles are short: {want} {first}");

    let at = separator(&mut b, &ctx);
    frame(&mut b, &ctx, vec![Event::PointerMoved(at)]);
    for _ in 0..2 {
        frame(&mut b, &ctx, vec![button(at, PointerButton::Primary, true)]);
        frame(
            &mut b,
            &ctx,
            vec![button(at, PointerButton::Primary, false)],
        );
    }
    frame(&mut b, &ctx, Vec::new());
    let fitted = title_width(&mut b, &ctx);
    assert!((fitted - want).abs() < 1.0, "fitted {fitted}, want {want}");
    assert_eq!(b.columns.kept_width(Title), Some(want.round()));
    assert_eq!(b.sort, [], "a double click on a separator does not sort");
}
