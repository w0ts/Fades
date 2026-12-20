//! The lists an add-on keeps under its entry of the left pane: they open in
//! the track list as playlists do, with the tracks the library has not.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use eframe::egui::{self, Color32, Pos2, Rect};
use fades_control::{Action, Trigger};

use super::Harness;
use super::cues::{frame_with, texts};
use crate::addon::{self, Addon, Host, Icon, ListEntry, ListKey, ListRow, Page, PageKey, RowMark};
use crate::browser::{LoadOf, Source};
use crate::columns::BrowserColumn;

/// The add-on's list and what came of it.
struct State {
    rows: Option<Arc<[ListRow]>>,
    /// The places the panel was opened on, and the entry picked.
    picked: Option<(Vec<usize>, usize)>,
    /// The next tick shows the list.
    asks: bool,
}

struct Lists(Rc<RefCell<State>>);

impl Addon for Lists {
    fn name(&self) -> String {
        "lists".into()
    }

    fn pages(&self) -> Vec<Page> {
        let gone = self.0.borrow().rows.is_none();
        let list = ListEntry {
            id: "a".into(),
            name: "Linked list".into(),
            marks: vec![("−1".into(), Color32::RED)],
            ..ListEntry::default()
        };
        vec![Page {
            id: "page".into(),
            title: "My Lists".into(),
            lists: Some((!gone).then_some(list).into_iter().collect()),
            add_hint: "Link a list".into(),
            ..Page::default()
        }]
    }

    fn list_rows(&mut self, page: &str, list: &str) -> Option<Arc<[ListRow]>> {
        assert_eq!((page, list), ("page", "a"));
        self.0.borrow().rows.clone()
    }

    fn tick(&mut self, _: &egui::Context, host: &mut dyn Host) {
        if std::mem::take(&mut self.0.borrow_mut().asks) {
            host.show_list("lists", "page", "a");
        }
    }

    fn rows_menu(&mut self, _: &str, _: &str, rows: &[usize]) -> Vec<(Icon, String)> {
        vec![(Icon::Wave, format!("Measure row {rows:?}"))]
    }

    fn rows_picked(&mut self, _: &str, _: &str, rows: &[usize], entry: usize) {
        self.0.borrow_mut().picked = Some((rows.to_vec(), entry));
    }
}

fn key() -> ListKey {
    ListKey {
        page: PageKey {
            addon: "lists".into(),
            page: "page".into(),
        },
        list: "a".into(),
    }
}

fn row(file: String, title: &str, sync: &str, order: f64) -> ListRow {
    let mark = |text: &str| RowMark {
        text: text.into(),
        colour: Color32::WHITE,
        tip: String::new(),
        order,
    };
    ListRow {
        file,
        title: title.into(),
        sync: mark(sync),
        quality: mark(&format!("quality {order}")),
        ..ListRow::default()
    }
}

/// A library of three tracks, and the add-on's list shown over it: its last,
/// a missing one, and its first.
fn opened(name: &str) -> (Harness, Rc<RefCell<State>>, Vec<i64>) {
    addon::unregister_all();
    let mut h = Harness::new(name);
    h.big_view_in_decks();
    let ids = h.tracks(&["One", "Two", "Three"]);
    h.frame();
    let path = |id| h.app.browser.library_track(id).expect("there").path;
    let state = Rc::new(RefCell::new(State {
        rows: Some(Arc::from([
            row(path(ids[2]), "Three", "in folder", 3.0),
            row(String::new(), "Wanted", "missing", 1.0),
            row(path(ids[0]), "One", "in folder", 2.0),
        ])),
        picked: None,
        asks: false,
    }));
    addon::register(vec![Box::new(Lists(state.clone()))]);
    h.app.browser.show_source(Source::Addon(key()));
    h.frame();
    h.frame();
    (h, state, ids)
}

fn browse(h: &mut Harness, steps: f32) {
    let state = h.app.engine_state();
    h.app
        .execute(Action::BrowserUpDown, Trigger::Delta(steps), &state);
    h.frame();
}

fn button(at: Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Where `text` is drawn now.
fn place(h: &mut Harness, text: &str) -> Option<Rect> {
    let shown = texts(&frame_with(h, Vec::new()));
    shown.into_iter().find(|(t, _)| t == text).map(|(_, r)| r)
}

fn click(h: &mut Harness, at: Pos2, with: egui::PointerButton) {
    let events = vec![egui::Event::PointerMoved(at), button(at, with, true)];
    frame_with(h, events);
    frame_with(h, vec![button(at, with, false)]);
    frame_with(h, Vec::new());
}

#[test]
fn it_shows_in_the_track_list_under_the_add_ons_entry() {
    let (mut h, state, ids) = opened("addon-list-shown");
    assert_eq!(h.app.browser.view_ids(), [ids[2], -2, ids[0]]);
    let columns = h.app.browser.drawn_columns();
    assert!(columns.ends_with(&BrowserColumn::OF_ADDONS), "{columns:?}");
    for text in ["My Lists", "Linked list−1", "Wanted", "missing"] {
        assert!(place(&mut h, text).is_some(), "{text}");
    }
    let (entry, list) = (
        place(&mut h, "My Lists").expect("entry"),
        place(&mut h, "Linked list−1").expect("list"),
    );
    assert!(list.left() > entry.left() && list.top() > entry.top());

    click(&mut h, entry.center(), egui::PointerButton::Primary);
    assert!(place(&mut h, "Linked list−1").is_none(), "folded");
    assert_eq!(h.app.browser.view_ids().len(), 3, "the list stays");

    state.borrow_mut().rows = None;
    h.frame();
    h.frame();
    addon::unregister_all();
    assert_eq!(h.app.browser.source(), &Source::Collection, "unlinked");
    assert_eq!(h.app.browser.view_ids().len(), 3);
    let columns = h.app.browser.drawn_columns();
    assert!(!columns.contains(&BrowserColumn::Sync), "{columns:?}");
}

#[test]
fn a_controller_loads_its_tracks_and_not_a_missing_one() {
    let (mut h, _, ids) = opened("addon-list-load");
    browse(&mut h, 1.0);
    h.press(Action::LoadSelected { deck: 0 });
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(ids[2])
    });
    browse(&mut h, 1.0);
    let missing = h.app.browser.selected().expect("a row of its own");
    assert_eq!(h.app.browser.load_target(missing), LoadOf::NotHere);
    assert_eq!(h.app.browser.resolve(missing), None, "never added");
    addon::unregister_all();
}

#[test]
fn the_add_on_shows_its_list_unfolded() {
    let (mut h, state, ids) = opened("addon-list-asked");
    let entry = place(&mut h, "My Lists").expect("entry");
    click(&mut h, entry.center(), egui::PointerButton::Primary);
    h.app.browser.show_source(Source::Collection);
    h.frame();
    state.borrow_mut().asks = true;
    h.frame();
    h.frame();
    let listed = place(&mut h, "Linked list−1").is_some();
    addon::unregister_all();
    assert!(listed, "unfolded");
    assert_eq!(h.app.browser.view_ids(), [ids[2], -2, ids[0]]);
}

#[test]
fn it_is_searched_and_sorted_by_the_add_ons_columns() {
    let (mut h, state, ids) = opened("addon-list-sort");
    h.app.browser.set_search("missing");
    assert_eq!(h.app.browser.view_ids(), [-2]);
    h.app.browser.set_search("");
    h.app.browser.sort_by(BrowserColumn::Quality);
    assert_eq!(h.app.browser.view_ids(), [-2, ids[0], ids[2]]);

    // The missing one arrives: the same places, now the library's track.
    let path = h.app.browser.library_track(ids[1]).expect("there").path;
    let mut rows = state.borrow().rows.clone().expect("rows").to_vec();
    rows[1].file = path;
    state.borrow_mut().rows = Some(Arc::from(rows));
    h.frame();
    addon::unregister_all();
    assert_eq!(h.app.browser.view_ids(), [ids[1], ids[0], ids[2]]);
}

#[test]
fn a_right_click_has_the_track_lists_panel_and_the_add_ons_entries() {
    let (mut h, state, _) = opened("addon-list-menu");
    let on = place(&mut h, "Three").expect("the row").center();
    click(&mut h, on, egui::PointerButton::Secondary);
    assert!(place(&mut h, "Add to playlist…").is_some());
    let own = place(&mut h, "Measure row [0]").expect("the add-on's");
    click(&mut h, own.center(), egui::PointerButton::Primary);
    assert_eq!(state.borrow().picked, Some((vec![0], 0)));

    let on = place(&mut h, "Wanted").expect("the row").center();
    click(&mut h, on, egui::PointerButton::Secondary);
    let own = place(&mut h, "Measure row [1]");
    let lists = place(&mut h, "Add to playlist…");
    addon::unregister_all();
    assert!(own.is_some() && lists.is_none(), "no file: its own only");
}

#[test]
fn the_quality_column_is_offered_in_every_list() {
    let mut h = Harness::new("quality-column");
    let ids = h.tracks(&["One"]);
    h.app.browser.show_column(BrowserColumn::Quality);
    let path = h.app.browser.library_track(ids[0]).expect("there").path;
    let origins = [(path, "FLAC".to_owned())].into_iter().collect();
    addon::Host::came_from(&mut *h.app, origins);
    h.frame();
    let columns = h.app.browser.drawn_columns();
    assert!(columns.contains(&BrowserColumn::Quality), "{columns:?}");
    assert!(!columns.contains(&BrowserColumn::Sync), "{columns:?}");
    let shown = texts(&frame_with(&mut h, Vec::new()));
    assert!(
        shown.iter().any(|(t, _)| t.ends_with("from FLAC")),
        "{shown:?}"
    );
}

/// A page whose list names its own columns, and which shows the page again on asking.
struct OwnColumns {
    rows: Arc<[ListRow]>,
    /// The next tick shows: the list (`Some(true)`) or the page (`Some(false)`).
    asks: Rc<RefCell<Option<bool>>>,
}

impl Addon for OwnColumns {
    fn name(&self) -> String {
        "own".into()
    }

    fn pages(&self) -> Vec<Page> {
        vec![Page {
            id: "soul".into(),
            title: "Searches".into(),
            ..Page::default()
        }]
    }

    fn list_rows(&mut self, _: &str, _: &str) -> Option<Arc<[ListRow]>> {
        Some(self.rows.clone())
    }

    fn list_columns(&mut self, _: &str, _: &str) -> Vec<String> {
        vec!["State".into(), "When".into()]
    }

    fn tick(&mut self, _: &egui::Context, host: &mut dyn Host) {
        match self.asks.borrow_mut().take() {
            Some(true) => host.show_list("own", "soul", "transfers"),
            Some(false) => host.show_page("own", "soul"),
            None => {}
        }
    }
}

#[test]
fn a_list_that_names_its_own_columns_shows_them_in_place_of_sync_and_quality() {
    addon::unregister_all();
    let mut h = Harness::new("addon-own-columns");
    h.big_view_in_decks();
    let ids = h.tracks(&["One", "Two"]);
    h.frame();
    let path = |id| h.app.browser.library_track(id).expect("there").path;
    let mark = |text: &str, order| RowMark {
        text: text.into(),
        order,
        ..RowMark::default()
    };
    let rows: Arc<[ListRow]> = Arc::from([
        ListRow {
            file: path(ids[1]),
            marks: vec![mark("Done", 2.0), mark("4 h ago", 0.0)],
            ..ListRow::default()
        },
        ListRow {
            title: "Wanted".into(),
            // A row may leave its last columns out.
            marks: vec![mark("Not found", 1.0)],
            ..ListRow::default()
        },
    ]);
    let asks = Rc::new(RefCell::new(Some(true)));
    addon::register(vec![Box::new(OwnColumns {
        rows,
        asks: asks.clone(),
    })]);
    h.frame();
    h.frame();
    assert_eq!(
        h.app.browser.view_ids(),
        [ids[1], -2],
        "a library track and a wanted one"
    );
    let columns = h.app.browser.drawn_columns();
    assert!(
        columns.ends_with(&[BrowserColumn::Own1, BrowserColumn::Own2]),
        "{columns:?}"
    );
    assert!(!columns.contains(&BrowserColumn::Sync), "{columns:?}");
    for text in ["STATE", "Done", "Not found"] {
        assert!(place(&mut h, text).is_some(), "{text}");
    }
    assert_eq!(h.app.browser.column_title(BrowserColumn::Own2), "When");
    assert_eq!(h.app.browser.column_title(BrowserColumn::Title), "Title");
    h.app.browser.sort_by(BrowserColumn::Own1);
    h.frame();
    assert_eq!(
        h.app.browser.view_ids(),
        [-2, ids[1]],
        "by the add-on's order"
    );
    h.app.browser.set_search("not found");
    h.frame();
    assert_eq!(
        h.app.browser.view_ids(),
        [-2],
        "the search reads its columns"
    );

    *asks.borrow_mut() = Some(false);
    h.frame();
    assert_eq!(
        h.app.browser.page_label(),
        "the add-on page own/soul",
        "the page again"
    );
    addon::unregister_all();
}
