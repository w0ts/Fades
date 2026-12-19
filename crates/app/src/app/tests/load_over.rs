//! A load from the touch library onto a playing deck waits for a yes; the
//! desktop library still refuses it, and a free deck just loads.

use fades_control::{Action, Trigger};

use crate::App;
use crate::browser::BrowserAction;

fn playing_on_a() -> App {
    let (mut app, _renderer) = App::offline();
    app.settings.load_only_stopped = true;
    app.playing[0] = true;
    app
}

#[test]
fn the_touch_library_asks_before_loading_over_a_playing_deck() {
    let mut app = playing_on_a();
    app.browser.set_cards(true);
    app.handle_browser_actions(vec![BrowserAction::Load { deck: 0, track: 7 }]);
    assert_eq!(app.load_over.map(|o| (o.deck, o.track)), Some((0, 7)));
    app.answer_load_over(false);
    assert_eq!(app.load_over, None, "Cancel keeps the playing track");
}

#[test]
fn the_desktop_library_and_a_free_deck_do_not_ask() {
    let mut app = playing_on_a();
    app.browser.set_cards(false);
    app.handle_browser_actions(vec![BrowserAction::Load { deck: 0, track: 7 }]);
    assert_eq!(app.load_over, None, "refused, as before");
    app.browser.set_cards(true);
    app.handle_browser_actions(vec![BrowserAction::Load { deck: 1, track: 7 }]);
    assert_eq!(app.load_over, None, "deck B is stopped: it loads at once");
}

/// Deck A still plays, with its channel's fader at `position`.
fn fader_at(app: &mut App, position: f32) {
    let state = app.engine_state();
    let fader = Action::Volume { channel: 0 };
    app.execute(fader, Trigger::Set(position), &state);
}

#[test]
fn a_deck_playing_with_its_fader_down_takes_a_load_on_every_path() {
    for cards in [true, false] {
        let mut app = playing_on_a();
        app.browser.set_cards(cards);
        assert!(app.load_refused(0) && !app.may_load(0), "it is heard");
        fader_at(&mut app, 0.0);
        app.handle_browser_actions(vec![BrowserAction::Load { deck: 0, track: 7 }]);
        assert_eq!(app.load_over, None, "nothing to ask");
        assert!(!app.load_refused(0), "the controllers may load");
        assert!(app.may_load(0), "and so may a drop");
        fader_at(&mut app, 0.5);
        assert!(app.load_refused(0) && !app.may_load(0), "heard again");
    }
}
