//! The Sets page with the browser: its entry, one page at a time, and what
//! a row's click, Open and Delete ask the app for.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Event, PointerButton, Pos2, Rect, Shape, vec2};

use super::list_ui_tests::{browser, button, click_text, context, frame};
use super::walk::{Page, Stop};
use super::{Browser, BrowserAction, ListPage, SetListing, Source, TreeNode};

fn texts(b: &mut Browser, ctx: &egui::Context) -> Vec<String> {
    frame(b, ctx, Vec::new())
        .into_iter()
        .map(|(t, _)| t)
        .collect()
}

/// Draws the browser once with `events`; the texts on screen with their
/// places, and the actions it gave the app.
fn frame_with_actions(
    b: &mut Browser,
    ctx: &egui::Context,
    events: Vec<Event>,
) -> (Vec<(String, Rect)>, Vec<BrowserAction>) {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1800.0, 700.0))),
        events,
        ..Default::default()
    };
    let mut actions = Vec::new();
    let mut output = ctx.run_ui(input, |ui| {
        actions = b.ui(ui, (2, [false; 4]), None);
    });
    output.textures_delta.clear();
    let texts = output
        .shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect();
    (texts, actions)
}

/// Clicks the `nth` text equal to `text`; the actions of the release.
fn click_nth(b: &mut Browser, ctx: &egui::Context, text: &str, nth: usize) -> Vec<BrowserAction> {
    // The first frame of a table only measures it: places come from the next.
    frame(b, ctx, Vec::new());
    let at = frame(b, ctx, Vec::new())
        .into_iter()
        .filter(|(t, _)| t == text)
        .nth(nth)
        .unwrap_or_else(|| panic!("no {text} #{nth} on screen"))
        .1
        .center();
    frame(b, ctx, vec![Event::PointerMoved(at)]);
    frame(b, ctx, vec![button(at, PointerButton::Primary, true)]);
    frame_with_actions(b, ctx, vec![button(at, PointerButton::Primary, false)]).1
}

fn set(name: &str, missing: usize) -> SetListing {
    SetListing {
        path: PathBuf::from(format!("/s/{name}.fset")),
        title: name.into(),
        length_s: 125.0,
        tracks: 4,
        missing,
    }
}

fn with_sets() -> Browser {
    let mut b = browser();
    b.set_performance_sets(vec![set("Friday", 0), set("Saturday", 1)]);
    b
}

fn opened(actions: &[BrowserAction]) -> Vec<&Path> {
    actions
        .iter()
        .filter_map(|a| match a {
            BrowserAction::OpenPerformanceSet(p) => Some(p.as_path()),
            _ => None,
        })
        .collect()
}

fn deleted(actions: &[BrowserAction]) -> Vec<&Path> {
    actions
        .iter()
        .filter_map(|a| match a {
            BrowserAction::DeletePerformanceSet(p) => Some(p.as_path()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_entry_shows_the_sets_in_place_of_the_track_list() {
    let ctx = context();
    let mut b = with_sets();
    let tree = texts(&mut b, &ctx);
    assert!(tree.iter().any(|t| t == "Sets"), "{tree:?}");
    assert!(tree.iter().any(|t| t == "Ann"), "the track list: {tree:?}");
    assert!(
        !tree.iter().any(|t| t == "Friday"),
        "the sets are not rows of the tree: {tree:?}"
    );
    click_text(&mut b, &ctx, "Sets");
    assert_eq!(b.list_page, Some(ListPage::Sets));
    assert_eq!(b.lit(), super::lit::Lit::Sets);
    assert_eq!(b.lit_source(), None, "no source row lit");
    let page = texts(&mut b, &ctx);
    for shown in [
        "Friday",
        "Saturday",
        "2:05",
        "4",
        "1",
        "Open",
        "Delete",
        "2 recorded sets.",
    ] {
        assert!(page.iter().any(|t| t == shown), "{shown} in {page:?}");
    }
    assert!(!page.iter().any(|t| t == "Ann"), "no track list: {page:?}");
    click_text(&mut b, &ctx, "Collections");
    assert!(b.list_page.is_none(), "a list brings the tracks back");
}

#[test]
fn a_row_click_or_open_plays_the_set_and_delete_asks_the_app() {
    let ctx = context();
    let mut b = with_sets();
    b.open_sets_page();
    let clicked = click_nth(&mut b, &ctx, "Saturday", 0);
    assert_eq!(opened(&clicked), [Path::new("/s/Saturday.fset")]);
    let open = click_nth(&mut b, &ctx, "Open", 0);
    assert_eq!(opened(&open), [Path::new("/s/Friday.fset")]);
    assert_eq!(deleted(&open), Vec::<&Path>::new(), "Open deletes nothing");
    let delete = click_nth(&mut b, &ctx, "Delete", 1);
    assert_eq!(deleted(&delete), [Path::new("/s/Saturday.fset")]);
    assert_eq!(
        opened(&delete),
        Vec::<&Path>::new(),
        "Delete does not open the set"
    );
    assert_eq!(b.list_page, Some(ListPage::Sets), "the page stays");
}

#[test]
fn no_set_shows_the_empty_page() {
    let ctx = context();
    let mut b = browser();
    b.open_sets_page();
    let page = texts(&mut b, &ctx);
    assert!(page.iter().any(|t| t == "No recorded sets yet"), "{page:?}");
}

#[test]
fn one_page_at_a_time() {
    let mut b = with_sets();
    b.open_dupes_page();
    b.open_sets_page();
    assert!(b.list_page == Some(ListPage::Sets) && !b.dupes.page);
    b.open_tagging_page();
    assert!(b.list_page.is_none(), "Tagging closes it");
    b.open_sets_page();
    assert!(!b.tagging_page_shown());
    b.open_editor_page();
    assert!(b.list_page.is_none(), "the editor closes it");
    b.open_sets_page();
    assert!(!b.editor_page_open());
    b.open_dupes_page();
    assert!(b.list_page.is_none(), "Duplicates closes it");
    b.open_sets_page();
    b.show(Source::Loops);
    assert!(b.list_page.is_none(), "a list closes it");
    b.open_sets_page();
    b.set_hidden_nodes(&[TreeNode::Sets]);
    assert!(b.list_page.is_none(), "a hidden entry closes its page");
    assert!(!b.stops().contains(&Stop::Page(Page::Sets)));
}

#[test]
fn the_tree_encoder_opens_the_page_between_recordings_and_loops() {
    let mut b = with_sets();
    b.fill_empty_items();
    b.show(Source::Recordings);
    b.move_source(1);
    assert!(
        b.list_page == Some(ListPage::Sets),
        "the Sets row opens its page"
    );
    b.move_source(1);
    assert!(b.list_page.is_none());
    assert_eq!(b.source, Source::Loops);
    b.move_source(-1);
    assert_eq!(b.list_page, Some(ListPage::Sets));
    b.move_source(-1);
    assert!(b.list_page.is_none());
    assert_eq!(b.source, Source::Recordings);
}
