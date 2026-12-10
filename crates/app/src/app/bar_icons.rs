//! The two buttons at the left of the app's bar, after the window buttons'
//! room: Fades Sync and Fades Share. Each shows whether it is on and what it
//! does now. A click switches it on or off, a double click opens its page of
//! Preferences (and does not switch).

use std::time::Duration;

use eframe::egui::{Id, Pos2, Response, Shape, Stroke, Ui, pos2, vec2};

use crate::i18n::tr;
use crate::prefs::{self, Section};
use crate::toolkit::button::{self, Icon, Lit};
use crate::toolkit::ink;
use crate::wifi_sync::timer;
use crate::{App, theme, widgets};

/// Each button's width, as the bar's other icon buttons.
const ICON_WIDTH: f32 = 30.0;
/// The turning arc's radius, and how much of the circle it covers.
const ARC_RADIUS: f32 = 9.0;
const ARC_SWEEP: f32 = 100.0;
/// A turn of the arc takes this long.
const TURN_SECONDS: f64 = 1.2;

/// How a button looks: its state and what it does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// Switched off: outlined, dim.
    Off,
    /// On, nothing to talk to yet: lit like any switched-on button; the
    /// tooltip says it waits.
    Waiting,
    /// On and ready: lit.
    Ready,
    /// On and busy: lit, with an arc turning round the icon.
    Working,
    /// On, and the last attempt went wrong: lit in the danger colour.
    Error,
}

impl Look {
    fn lit(self) -> Lit {
        match self {
            Self::Off => Lit::Off,
            Self::Waiting | Self::Ready | Self::Working | Self::Error => Lit::On,
        }
    }
}

/// Fades Sync's look: `flowing` is the switch, the rest is the view.
pub(crate) fn sync_look(flowing: bool, error: bool, busy: bool, connected: usize) -> Look {
    if !flowing {
        Look::Off
    } else if error {
        Look::Error
    } else if busy {
        Look::Working
    } else if connected == 0 {
        Look::Waiting
    } else {
        Look::Ready
    }
}

/// Fades Share's look: `receiving` is the switch.
pub(crate) fn share_look(receiving: bool, error: bool, busy: bool) -> Look {
    if !receiving {
        Look::Off
    } else if error {
        Look::Error
    } else if busy {
        Look::Working
    } else {
        Look::Ready
    }
}

/// What a click on a button came to, once the double-click time passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    Nothing,
    Single,
    Double,
}

/// A click waits for the time a second click could come: a double click
/// is `Double` at once and never also `Single`; a lone click is `Single`
/// when the time has passed. `pending` is when the lone click came.
fn gate(pending: &mut Option<f64>, now: f64, delay: f64, clicked: bool, double: bool) -> Gate {
    if double {
        *pending = None;
        return Gate::Double;
    }
    if clicked {
        *pending = Some(now);
    }
    match *pending {
        Some(at) if now - at >= delay => {
            *pending = None;
            Gate::Single
        }
        _ => Gate::Nothing,
    }
}

/// `gate` for a button's response, the pending click kept in egui's memory.
fn click_gate(ui: &Ui, id: Id, response: &Response) -> Gate {
    let ctx = ui.ctx();
    let now = ui.input(|i| i.time);
    let delay = ctx.options(|o| o.input_options.max_double_click_delay);
    let mut pending: Option<f64> = ctx.data(|d| d.get_temp(id));
    let result = gate(
        &mut pending,
        now,
        delay,
        response.clicked(),
        response.double_clicked(),
    );
    ctx.data_mut(|d| match pending {
        Some(at) => {
            d.insert_temp(id, at);
        }
        None => d.remove::<f64>(id),
    });
    if let Some(at) = pending {
        ctx.request_repaint_after(Duration::from_secs_f64((delay - (now - at)).max(0.0)));
    }
    result
}

/// The arc turning round the icon while the button works.
fn paint_arc(ui: &Ui, centre: Pos2, ink: eframe::egui::Color32) {
    let turn = (ui.input(|i| i.time) / TURN_SECONDS).fract() as f32 * 360.0;
    let points: Vec<Pos2> = (0..=12u8)
        .map(|n| {
            let a = (turn + ARC_SWEEP * f32::from(n) / 12.0).to_radians();
            pos2(
                centre.x + ARC_RADIUS * a.cos(),
                centre.y + ARC_RADIUS * a.sin(),
            )
        })
        .collect();
    ui.painter().add(Shape::line(points, Stroke::new(1.6, ink)));
    ui.ctx().request_repaint();
}

/// One button: its look, a tooltip, and what the click came to.
fn switch_button(ui: &mut Ui, icon: Icon, look: Look, t: &theme::Theme, tip: &str) -> Gate {
    let colour = if look == Look::Error {
        t.danger
    } else {
        t.accent
    };
    let response = ui
        .add(
            crate::toolkit::Button::icon(icon)
                .state(look.lit())
                .color(colour)
                .size(vec2(ICON_WIDTH, widgets::TOGGLE_HEIGHT)),
        )
        .on_hover_text(tip);
    if look == Look::Working {
        let fill = button::fill(look.lit(), colour, false, false);
        paint_arc(ui, response.rect.center(), ink::on(fill));
    }
    click_gate(ui, response.id, &response)
}

impl App {
    /// Sync and Share, icons only: a click switches, a double click opens
    /// the page.
    pub(super) fn sync_share_icons(&mut self, ui: &mut Ui, t: &theme::Theme) {
        let (look, tip) = self.sync_look_and_tip();
        match switch_button(ui, Icon::Sync, look, t, &tip) {
            Gate::Single => {
                let on = !self.settings.fades_sync.flowing();
                prefs::switch_sync(&mut self.settings, &self.sync, on);
            }
            Gate::Double => self.prefs.open_section(ui.ctx(), Section::FadesSync),
            Gate::Nothing => {}
        }
        let (look, tip) = self.share_look_and_tip();
        match switch_button(ui, Icon::Share, look, t, &tip) {
            Gate::Single => {
                let on = !prefs::receiving(&self.settings);
                prefs::switch_receive(&mut self.settings, on);
            }
            Gate::Double => self.prefs.open_section(ui.ctx(), Section::FadesShare),
            Gate::Nothing => {}
        }
    }

    pub(crate) fn sync_look_and_tip(&self) -> (Look, String) {
        let s = &self.settings;
        let view = self.sync.borrow().view(&s.fades_sync);
        let flowing = s.fades_sync.flowing();
        let busy = view.working() || view.files().is_some();
        let look = sync_look(flowing, view.error.is_some(), busy, view.connected);
        let state = prefs::banner_text(s, &view);
        let action = if flowing {
            "Click to switch off, double-click for settings."
        } else {
            "Click to switch on, double-click for settings."
        };
        (
            look,
            format!("{} {state} {}", tr("Fades Sync:"), tr(action)),
        )
    }

    pub(crate) fn share_look_and_tip(&self) -> (Look, String) {
        let s = &self.settings;
        let view = self.wifi.borrow().view();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let left = timer::remaining(s.wifi_sync.receive_until, now);
        let look = share_look(left.is_some(), view.error.is_some(), view.busy);
        let state = match (&view.error, left) {
            (Some(error), _) => format!("{} {error}", tr("not working:")),
            (None, Some(left)) if view.busy => {
                format!("{} {}", tr("receiving now, off in"), timer::left_text(left))
            }
            (None, Some(left)) => {
                format!("{} {}", tr("on, off in"), timer::left_text(left))
            }
            (None, None) => tr("off.").to_owned(),
        };
        let action = if left.is_some() {
            "Click to switch off, double-click for settings."
        } else {
            "Click to switch on, double-click for settings."
        };
        (
            look,
            format!("{} {state} {}", tr("Fades Share:"), tr(action)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lone_click_fires_after_the_delay_and_a_double_click_never_fires_single() {
        let mut p = None;
        assert_eq!(gate(&mut p, 1.0, 0.3, true, false), Gate::Nothing);
        assert_eq!(gate(&mut p, 1.2, 0.3, false, false), Gate::Nothing);
        assert_eq!(gate(&mut p, 1.31, 0.3, false, false), Gate::Single);
        assert_eq!(gate(&mut p, 1.5, 0.3, false, false), Gate::Nothing);
        // The first click of a double, then the second: Double, no Single after.
        assert_eq!(gate(&mut p, 2.0, 0.3, true, false), Gate::Nothing);
        assert_eq!(gate(&mut p, 2.2, 0.3, true, true), Gate::Double);
        assert_eq!(gate(&mut p, 2.6, 0.3, false, false), Gate::Nothing);
    }

    #[test]
    fn every_state_has_a_look_of_its_own() {
        use Look::*;
        assert_eq!(sync_look(false, true, true, 3), Off);
        assert_eq!(sync_look(true, true, true, 3), Error);
        assert_eq!(sync_look(true, false, true, 0), Working);
        assert_eq!(sync_look(true, false, false, 0), Waiting);
        assert_eq!(sync_look(true, false, false, 2), Ready);
        assert_eq!(share_look(false, true, true), Off);
        assert_eq!(share_look(true, true, true), Error);
        assert_eq!(share_look(true, false, true), Working);
        assert_eq!(share_look(true, false, false), Ready);
    }
}
