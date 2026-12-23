//! Esc closes one layer at a time, the topmost. In order: a focused text
//! field keeps Esc for itself (the field and what owns it cancel the
//! typing, as they always did); learn mode takes it (its own lists, then
//! its panel, then leaving); then an open menu, list or drop-down closes;
//! then the topmost popup window or dialog; then the Preferences window;
//! then a preview that is loaded stops and its panel closes (the User,
//! 2026-12-23); last, full screen is left.
//!
//! A popup's own field (the name a rename asks for) belongs to the popup:
//! Esc there cancels the popup, as its Cancel button does.
//!
//! The rule is [`target`]. Each window of the app (the main one and
//! Preferences) asks [`begin`] at the start of its frame and [`end`] at
//! its end; popups and menus that are drawn report themselves
//! ([`popup_shown`], [`menu_shown`]) so the next frame knows they are open.

use eframe::egui::{self, Id, Key, Order};

/// What Esc goes to, topmost first (the order compares them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    /// A focused text field: Esc cancels the typing there.
    Editing,
    /// Learn mode: its lists, its panel, then leaving it.
    Learn,
    /// An open menu, list or drop-down.
    Menu,
    /// A popup window or dialog: the topmost one.
    Popup,
    /// The Preferences window.
    Window,
    /// A loaded preview: it stops and its panel closes.
    Preview,
    /// The app's full screen: left when nothing else takes the Esc.
    FullScreen,
}

/// The one layer an Esc goes to among the `open` ones: the topmost;
/// `None` when nothing is open.
pub fn target(open: impl IntoIterator<Item = Layer>) -> Option<Layer> {
    open.into_iter().min()
}

/// What one window's Esc went to this frame, and the popups and menus
/// drawn in it since.
#[derive(Debug, Clone, Default)]
struct State {
    /// The pass this frame's answer is for.
    pass: Option<u64>,
    target: Option<Layer>,
    /// Esc was pressed this frame.
    pressed: bool,
    /// The popup that answers this frame's Esc.
    popup: Option<Id>,
    /// The popups drawn since the frame began.
    popups: Vec<Id>,
    /// A menu of our own (not egui's) was drawn since the frame began.
    menu: bool,
    /// The text field that had the keyboard when the last frame ended
    /// (egui lets go of it as soon as Esc comes in).
    field: Option<Id>,
}

fn key(ctx: &egui::Context) -> Id {
    Id::unique("fades-escape").with(ctx.viewport_id())
}

fn load(ctx: &egui::Context) -> State {
    let key = key(ctx);
    ctx.data(|d| d.get_temp::<State>(key)).unwrap_or_default()
}

fn store(ctx: &egui::Context, state: State) {
    let key = key(ctx);
    ctx.data_mut(|d| d.insert_temp(key, state));
}

/// Decides where this frame's Esc goes, once per window and frame. `own`
/// names what the caller has open below its menus and popups: `Learn`
/// while learn mode is on, `Window` when the caller is a window Esc closes
/// (Preferences), `Preview` while a preview is loaded, `FullScreen` while
/// the app fills the screen.
/// A second call in the same frame (Preferences drawn inside the main
/// window) only adds the window, when nothing above it took the Esc.
pub fn begin(ctx: &egui::Context, own: &[Layer]) -> Option<Layer> {
    let has = |layer| own.contains(&layer);
    let (learning, window) = (has(Layer::Learn), has(Layer::Window));
    let (preview, full_screen) = (has(Layer::Preview), has(Layer::FullScreen));
    let pass = ctx.cumulative_pass_nr();
    let mut state = load(ctx);
    if state.pass == Some(pass) {
        let free = matches!(state.target, None | Some(Layer::FullScreen));
        if window && state.pressed && free {
            state.target = Some(Layer::Window);
        }
        let target = state.target;
        store(ctx, state);
        return target;
    }
    let pressed = ctx.input(|i| i.key_pressed(Key::Escape));
    let popups = std::mem::take(&mut state.popups);
    let field = state
        .field
        .filter(|id| ctx.memory(|m| m.had_focus_last_frame(*id)));
    // A popup's own field (a name to type) is the popup's: Esc cancels the
    // popup, as its Cancel button does.
    let field_popup = field.and_then(|id| field_popup(ctx, id, &popups));
    let open = [
        (field.is_some() && field_popup.is_none(), Layer::Editing),
        (learning, Layer::Learn),
        (state.menu || egui::Popup::is_any_open(ctx), Layer::Menu),
        (!popups.is_empty(), Layer::Popup),
        (window, Layer::Window),
        (preview, Layer::Preview),
        (full_screen, Layer::FullScreen),
    ];
    let open = open.into_iter().filter_map(|(o, layer)| o.then_some(layer));
    let target = if pressed { target(open) } else { None };
    let popup = (target == Some(Layer::Popup))
        .then(|| field_popup.or_else(|| topmost(ctx, &popups)))
        .flatten();
    store(
        ctx,
        State {
            pass: Some(pass),
            target,
            pressed,
            popup,
            popups: Vec::new(),
            menu: false,
            field: None,
        },
    );
    target
}

/// Where this frame's Esc went, once every window has asked [`begin`].
pub fn went_to(ctx: &egui::Context) -> Option<Layer> {
    let state = load(ctx);
    (state.pass == Some(ctx.cumulative_pass_nr()))
        .then_some(state.target)
        .flatten()
}

/// Where the last frame's Esc went, asked between frames.
#[cfg(test)]
pub fn last_went_to(ctx: &egui::Context) -> Option<Layer> {
    load(ctx).target
}

/// Whether a popup window, a dialog or a menu was open when the last frame
/// ended; asked before [`begin`].
pub fn popup_open(ctx: &egui::Context) -> bool {
    let state = load(ctx);
    state.menu || !state.popups.is_empty() || egui::Popup::is_any_open(ctx)
}

/// The frame of a window [`begin`] was asked for ends: remembers the text
/// field that has the keyboard, for the next frame's Esc.
pub fn end(ctx: &egui::Context) {
    let field = ctx
        .text_edit_focused()
        .then(|| ctx.memory(egui::Memory::focused))
        .flatten();
    let mut state = load(ctx);
    state.field = field;
    store(ctx, state);
}

/// The popup of `popups` the text field `field` is in.
fn field_popup(ctx: &egui::Context, field: Id, popups: &[Id]) -> Option<Id> {
    let layer = ctx.read_response(field)?.layer_id;
    let window = ctx
        .memory(|m| m.areas().parent_layer(layer))
        .unwrap_or(layer);
    popups.contains(&window.id).then_some(window.id)
}

/// The topmost of `popups`: the window in front, else the last drawn.
fn topmost(ctx: &egui::Context, popups: &[Id]) -> Option<Id> {
    let front = ctx.memory(|m| m.areas().top_layer_id(Order::Middle));
    front
        .map(|layer| layer.id)
        .filter(|id| popups.contains(id))
        .or_else(|| popups.last().copied())
}

/// A popup window `id` was drawn: the next frame's Esc may close it.
pub fn popup_shown(ctx: &egui::Context, id: Id) {
    let mut state = load(ctx);
    if !state.popups.contains(&id) {
        state.popups.push(id);
    }
    store(ctx, state);
}

/// A menu of our own (an area, not an egui popup) was drawn: the next
/// frame's Esc closes it before any popup window.
pub fn menu_shown(ctx: &egui::Context) {
    let mut state = load(ctx);
    state.menu = true;
    store(ctx, state);
}

/// Whether this frame's Esc closes the popup `id`; `None` when the window
/// did not [`begin`] this frame (a popup drawn on its own, in a test): then
/// the popup reads Esc itself.
pub fn closes_popup(ctx: &egui::Context, id: Id) -> Option<bool> {
    let state = load(ctx);
    (state.pass == Some(ctx.cumulative_pass_nr())).then_some(state.popup == Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    use Layer::{Editing, FullScreen, Learn, Menu, Popup, Preview, Window};

    #[test]
    fn nothing_open_nothing_closes() {
        assert_eq!(target([]), None);
    }

    #[test]
    fn each_layer_alone_takes_the_esc() {
        for layer in [Editing, Learn, Menu, Popup, Window, Preview, FullScreen] {
            assert_eq!(target([layer]), Some(layer));
        }
    }

    #[test]
    fn the_topmost_layer_wins() {
        assert_eq!(
            target([Window, Popup, Menu, Learn, Editing]),
            Some(Editing),
            "typing first"
        );
        assert_eq!(target([Window, Popup, Menu, Learn]), Some(Learn));
        assert_eq!(
            target([Window, Popup, Menu]),
            Some(Menu),
            "a menu before its popup"
        );
        assert_eq!(
            target([Popup, Window]),
            Some(Popup),
            "a popup before the window"
        );
    }

    fn frame(ctx: &egui::Context, escape: bool, mut draw: impl FnMut(&egui::Context)) {
        let events = if escape {
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        } else {
            Vec::new()
        };
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| draw(ui.ctx()));
        output.textures_delta.clear();
    }

    #[test]
    fn only_the_topmost_of_two_popups_answers_the_esc() {
        let ctx = egui::Context::default();
        let (a, b) = (Id::unique("a"), Id::unique("b"));
        frame(&ctx, false, |ctx| {
            assert_eq!(begin(ctx, &[]), None);
            popup_shown(ctx, a);
            popup_shown(ctx, b);
        });
        frame(&ctx, true, |ctx| {
            assert_eq!(begin(ctx, &[]), Some(Layer::Popup));
            assert_eq!(closes_popup(ctx, b), Some(true), "the last drawn");
            assert_eq!(closes_popup(ctx, a), Some(false));
        });
    }

    #[test]
    fn a_window_drawn_inside_takes_an_esc_nothing_else_took() {
        let ctx = egui::Context::default();
        frame(&ctx, true, |ctx| {
            assert_eq!(begin(ctx, &[]), None, "the main window");
            assert_eq!(begin(ctx, &[Window]), Some(Layer::Window));
        });
        frame(&ctx, false, |ctx| popup_shown(ctx, Id::unique("a")));
        frame(&ctx, true, |ctx| {
            assert_eq!(begin(ctx, &[]), Some(Layer::Popup));
            assert_eq!(begin(ctx, &[Window]), Some(Layer::Popup), "one layer");
        });
        frame(&ctx, true, |ctx| {
            assert_eq!(begin(ctx, &[Learn]), Some(Layer::Learn));
            assert_eq!(begin(ctx, &[Window]), Some(Layer::Learn));
        });
    }

    #[test]
    fn full_screen_is_left_last_when_nothing_else_takes_the_esc() {
        let ctx = egui::Context::default();
        frame(&ctx, true, |ctx| {
            assert_eq!(begin(ctx, &[FullScreen]), Some(Layer::FullScreen));
            assert_eq!(went_to(ctx), Some(Layer::FullScreen));
        });
        frame(&ctx, true, |ctx| {
            begin(ctx, &[FullScreen]);
            assert_eq!(
                begin(ctx, &[Window]),
                Some(Layer::Window),
                "Preferences close first"
            );
            assert_eq!(went_to(ctx), Some(Layer::Window));
        });
        frame(&ctx, false, |ctx| popup_shown(ctx, Id::unique("a")));
        frame(&ctx, true, |ctx| {
            assert_eq!(begin(ctx, &[FullScreen]), Some(Layer::Popup));
        });
        frame(&ctx, false, |ctx| {
            assert_eq!(begin(ctx, &[FullScreen]), None, "no Esc, nothing");
        });
    }

    #[test]
    fn a_popup_on_its_own_reads_esc_itself() {
        let ctx = egui::Context::default();
        frame(&ctx, true, |ctx| {
            assert_eq!(closes_popup(ctx, Id::unique("a")), None);
        });
    }

    /// A frame with a focused text field: on the main window, or in the
    /// popup window `popup`.
    fn typing(ctx: &egui::Context, escape: bool, popup: Option<Id>) -> Option<Layer> {
        let mut target = None;
        frame(ctx, escape, |ctx| {
            target = begin(ctx, &[]);
            let mut text = String::from("name");
            let field = |ui: &mut egui::Ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id(Id::unique("field")))
                    .request_focus();
            };
            if let Some(id) = popup {
                egui::Window::new("popup").id(id).show(ctx, field);
                popup_shown(ctx, id);
            } else {
                egui::Area::new(Id::unique("main")).show(ctx, field);
            }
            end(ctx);
        });
        target
    }

    #[test]
    fn a_field_with_the_keyboard_keeps_the_esc() {
        let ctx = egui::Context::default();
        typing(&ctx, false, None);
        typing(&ctx, false, None);
        assert_eq!(typing(&ctx, true, None), Some(Layer::Editing));
    }

    #[test]
    fn a_popup_s_own_field_gives_the_esc_to_the_popup() {
        let ctx = egui::Context::default();
        let popup = Id::unique("name popup");
        typing(&ctx, false, Some(popup));
        typing(&ctx, false, Some(popup));
        let mut closes = None;
        frame(&ctx, true, |ctx| {
            assert_eq!(begin(ctx, &[]), Some(Layer::Popup));
            closes = closes_popup(ctx, popup);
        });
        assert_eq!(closes, Some(true));
    }
}
