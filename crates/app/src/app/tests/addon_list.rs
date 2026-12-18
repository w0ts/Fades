//! An add-on's page with a list of the library's tracks: its rows load,
//! drag and open the right-click panel as the track list's do.

use std::cell::RefCell;
use std::rc::Rc;

use eframe::egui::{self, Pos2, Rect, vec2};
use fades_control::{Action, Trigger};

use super::Harness;
use super::cues::{frame_with, texts};
use crate::addon::{self, Addon, Host, Icon, Page, PageKey, PageTracks};

/// The page's list and what came of it.
#[derive(Default)]
struct State {
    /// The rows: a library track, or one that is missing.
    rows: Vec<Option<i64>>,
    /// The row picked.
    at: Option<usize>,
    /// Where each row was drawn.
    places: Vec<Rect>,
    picked: Option<usize>,
}

struct Lists(Rc<RefCell<State>>);

impl State {
    fn tracks(&self) -> PageTracks {
        let before = |row: usize| self.rows[..row].iter().flatten().count();
        let cursor = self.at.filter(|&r| self.rows[r].is_some()).map(before);
        PageTracks {
            ids: self.rows.iter().flatten().copied().collect(),
            selected: cursor.into_iter().collect(),
            cursor,
            next: self.at.map_or(0, before),
        }
    }
}

impl Addon for Lists {
    fn name(&self) -> String {
        "lists".into()
    }

    fn pages(&self) -> Vec<Page> {
        vec![Page {
            id: "list".into(),
            title: "A List".into(),
            ..Page::default()
        }]
    }

    fn page_ui(&mut self, _: &str, ui: &mut egui::Ui, host: &mut dyn Host) {
        let mut state = self.0.borrow_mut();
        if let Some(to) = host.list_tracks(state.tracks()) {
            let mut with_track = (0..state.rows.len()).filter(|&r| state.rows[r].is_some());
            let row = with_track.nth(to);
            state.at = row;
        }
        state.places.clear();
        for (n, id) in state.rows.clone().into_iter().enumerate() {
            let size = vec2(300.0, 24.0);
            let (rect, row) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
            state.places.push(rect);
            if row.secondary_clicked() {
                state.at = Some(n);
            }
            if let Some(id) = id.filter(|_| row.drag_started()) {
                addon::drag_tracks(&row, id, "Dragged".into(), vec![id]);
            }
            let own = [(Icon::Wave, "Measure it".to_owned())];
            if let Some(entry) = host.track_menu(&row, id, "The page", &own) {
                state.picked = Some(entry);
            }
        }
    }
}

/// The page open over a library of three tracks; its list is the last, a
/// missing one, and the first.
fn opened(name: &str) -> (Harness, Rc<RefCell<State>>, Vec<i64>) {
    addon::unregister_all();
    let mut h = Harness::new(name);
    let ids = h.tracks(&["One", "Two", "Three"]);
    h.frame();
    h.app.browser.jump_to_track(ids[1]);
    let state = Rc::new(RefCell::new(State {
        rows: vec![Some(ids[2]), None, Some(ids[0])],
        ..State::default()
    }));
    addon::register(vec![Box::new(Lists(state.clone()))]);
    h.app.browser.open_addon_page(PageKey {
        addon: "lists".into(),
        page: "list".into(),
    });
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

#[test]
fn a_controller_walks_and_loads_the_pages_tracks_not_the_list_behind() {
    let (mut h, state, ids) = opened("addon-list-load");
    browse(&mut h, 1.0);
    assert_eq!(state.borrow().at, Some(0), "the page follows");
    h.press(Action::LoadSelected { deck: 0 });
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(ids[2])
    });
    browse(&mut h, 1.0);
    assert_eq!(state.borrow().at, Some(2), "past the missing one");

    state.borrow_mut().at = Some(1);
    h.frame();
    assert_eq!(h.app.browser.selected(), None, "nothing to load there");
    browse(&mut h, -1.0);
    assert_eq!(state.borrow().at, Some(0), "up from the missing one");

    h.app.browser.close_addon_page();
    h.frame();
    addon::unregister_all();
    assert_eq!(h.app.browser.selected(), Some(ids[1]), "as it was left");
    assert_eq!(h.app.browser.view_ids().len(), 3);
}

/// What the right-click on the page's row `row` shows.
fn menu_on(h: &mut Harness, state: &Rc<RefCell<State>>, row: usize) -> Vec<(String, Rect)> {
    let at = state.borrow().places[row].center();
    let secondary = egui::PointerButton::Secondary;
    let events = vec![egui::Event::PointerMoved(at), button(at, secondary, true)];
    frame_with(h, events);
    frame_with(h, vec![button(at, secondary, false)]);
    frame_with(h, Vec::new());
    texts(&frame_with(h, Vec::new()))
}

#[test]
fn a_right_click_opens_the_track_lists_panel_with_the_pages_entries() {
    let (mut h, state, ids) = opened("addon-list-menu");
    let shown = menu_on(&mut h, &state, 0);
    let place = |text: &str| shown.iter().find(|(t, _)| t == text).map(|(_, r)| *r);
    assert!(place("Add to playlist…").is_some(), "{shown:?}");
    assert_eq!(h.app.browser.selected(), Some(ids[2]), "it acts on the row");
    let own = place("Measure it").expect("the page's entry").center();
    let primary = egui::PointerButton::Primary;
    let events = vec![egui::Event::PointerMoved(own), button(own, primary, true)];
    frame_with(&mut h, events);
    frame_with(&mut h, vec![button(own, primary, false)]);
    addon::unregister_all();
    assert_eq!(state.borrow().picked, Some(0));
}

#[test]
fn a_missing_tracks_right_click_has_the_pages_entries_only() {
    let (mut h, state, _) = opened("addon-list-menu-missing");
    let shown = menu_on(&mut h, &state, 1);
    addon::unregister_all();
    let has = |text: &str| shown.iter().any(|(t, _)| t == text);
    assert!(has("Measure it") && !has("Add to playlist…"), "{shown:?}");
}

#[test]
fn a_row_dragged_onto_a_deck_loads_there() {
    let (mut h, state, ids) = opened("addon-list-drag");
    let from = state.borrow().places[2].center();
    let to = h.app.decks[1]
        .card_rect()
        .expect("deck B was drawn")
        .center();
    let primary = egui::PointerButton::Primary;
    let events = vec![egui::Event::PointerMoved(from), button(from, primary, true)];
    frame_with(&mut h, events);
    for step in [0.3, 0.7, 1.0] {
        let at = from + (to - from) * step;
        frame_with(&mut h, vec![egui::Event::PointerMoved(at)]);
    }
    frame_with(&mut h, vec![button(to, primary, false)]);
    addon::unregister_all();
    h.until("deck B loads", |app| {
        app.decks[1].track_id() == Some(ids[0])
    });
}
