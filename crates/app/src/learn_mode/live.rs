//! The buttons that keep working in learn mode: the ones that change the
//! page, and the settings button, whose place Done takes. The overlay takes
//! every click, so it hands the ones on these buttons back: a button asks
//! [`clicked`] instead of its response, and gets the click one frame later.

use eframe::egui::{self, Id, Pos2, Rect, Response};

/// Where Done stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Done {
    pub rect: Rect,
    /// On a touch screen, which has no Esc and no right-click.
    pub touch: bool,
}

#[derive(Debug, Clone, Default)]
struct Live {
    /// The buttons drawn this frame.
    buttons: Vec<Rect>,
    done: Option<Done>,
    /// The click handed to this frame's buttons, until one takes it.
    click: Option<Pos2>,
    /// The click for the next frame's.
    next: Option<Pos2>,
}

fn id() -> Id {
    Id::unique("learn mode live buttons")
}

fn with<R>(ctx: &egui::Context, f: impl FnOnce(&mut Live) -> R) -> R {
    ctx.data_mut(|d| f(d.get_temp_mut_or_default::<Live>(id())))
}

/// Forgets the last frame's buttons and hands on its click.
pub(super) fn begin_frame(ctx: &egui::Context, on: bool) {
    with(ctx, |live| {
        *live = Live {
            click: live.next.filter(|_| on),
            ..Live::default()
        };
    });
}

/// Whether the button of `response` was clicked, in learn mode too.
pub(crate) fn clicked(response: &Response) -> bool {
    let ctx = &response.ctx;
    if !super::is_on(ctx) {
        return response.clicked();
    }
    let rect = response.interact_rect;
    if !rect.is_positive() {
        return false;
    }
    with(ctx, |live| {
        live.buttons.push(rect);
        live.click.take_if(|at| rect.contains(*at)).is_some()
    })
}

/// Keeps the place of `response` for Done, which the overlay draws there.
pub(crate) fn place_done(response: &Response, touch: bool) {
    let rect = response.interact_rect;
    if super::is_on(&response.ctx) && rect.is_positive() {
        with(&response.ctx, |live| live.done = Some(Done { rect, touch }));
    }
}

/// Where Done stands this frame, if the screen has a place for it.
pub(super) fn done(ctx: &egui::Context) -> Option<Done> {
    with(ctx, |live| live.done)
}

/// A click the overlay took at `at`: when a live button is there it goes to
/// that button, in the next frame. Returns whether it did.
pub(super) fn hand_on(ctx: &egui::Context, at: Pos2) -> bool {
    let taken = with(ctx, |live| {
        let on_button = live.buttons.iter().any(|r| r.contains(at));
        live.next = on_button.then_some(at);
        on_button
    });
    if taken {
        ctx.request_repaint();
    }
    taken
}
