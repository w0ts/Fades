//! Tabs: a strip across a page or a popup that changes what is shown below
//! it. A tab is not a block, so it never inverts and never lights up: the
//! selected one has its text in full ink and a blue bar on the seam. A
//! *toggle* (a lit block) is for what changes how the app behaves.
//!
//! Mouse only: no key moves between tabs.

use eframe::egui::{self, Color32, CornerRadius, Rect, Response, Sense, Stroke, Ui, pos2, vec2};

use crate::i18n::tr;
use crate::theme;
use crate::widgets::hud_job;

/// The strip's height.
pub const HEIGHT: f32 = 28.0;
const TEXT: f32 = 11.0;
const TRACKING: f32 = 0.12;
const SIDE: f32 = 12.0;
const BAR: f32 = 2.0;
const GAP: f32 = 6.0;
const DOT: f32 = 3.0;

/// A count after a tab's label, in a chip of its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    /// Work waiting: blue.
    Waiting(usize),
    /// Errors: red.
    Errors(usize),
}

/// One tab of the strip.
#[derive(Debug, Clone, PartialEq)]
pub struct Tab<T> {
    pub value: T,
    pub label: String,
    pub count: Option<Count>,
    /// Its work runs: a blue dot after the label.
    pub running: bool,
    /// Why it cannot be picked; empty when it can.
    pub disabled: String,
    pub hint: String,
}

impl<T> Tab<T> {
    /// A tab showing `label` (translated here) for `value`.
    pub fn new(value: T, label: &str) -> Self {
        Self {
            value,
            label: tr(label).to_owned(),
            count: None,
            running: false,
            disabled: String::new(),
            hint: String::new(),
        }
    }

    /// Work waiting in this tab (none shown when 0).
    #[must_use]
    pub fn waiting(mut self, n: usize) -> Self {
        self.count = (n > 0).then_some(Count::Waiting(n));
        self
    }

    /// Errors in this tab (none shown when 0).
    #[must_use]
    pub fn errors(mut self, n: usize) -> Self {
        self.count = (n > 0).then_some(Count::Errors(n));
        self
    }

    #[must_use]
    pub fn running(mut self, running: bool) -> Self {
        self.running = running;
        self
    }

    /// Cannot be picked, for `reason` (translated here; the tooltip).
    #[must_use]
    pub fn disabled(mut self, reason: &str) -> Self {
        tr(reason).clone_into(&mut self.disabled);
        self
    }

    #[must_use]
    pub fn hint(mut self, hint: &str) -> Self {
        tr(hint).clone_into(&mut self.hint);
        self
    }

    fn enabled(&self) -> bool {
        self.disabled.is_empty()
    }
}

/// The tab shown after a click on `clicked`: a disabled tab keeps the
/// current one.
pub fn pick<T: Copy + PartialEq>(tabs: &[Tab<T>], current: T, clicked: T) -> T {
    match tabs.iter().find(|t| t.value == clicked) {
        Some(tab) if tab.enabled() => clicked,
        _ => current,
    }
}

/// Draws the strip across the available width; `true` when `current`
/// changed.
pub fn tabs<T: Copy + PartialEq>(ui: &mut Ui, tabs: &[Tab<T>], current: &mut T) -> bool {
    let t = theme::get(ui.ctx());
    let width = ui.available_width();
    let (strip, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    let seam = strip.bottom() - 0.5;
    ui.painter()
        .hline(strip.x_range(), seam, Stroke::new(1.0, t.border));
    let mut x = strip.left();
    let before = *current;
    for tab in tabs {
        let galley =
            ui.painter()
                .layout_job(hud_job(&tab.label, TEXT, TRACKING, Color32::PLACEHOLDER));
        let chip = tab.count.map(|c| chip_galley(ui, c));
        let marks = chip.as_ref().map_or(0.0, |(g, _)| GAP + g.size().x + 10.0)
            + if tab.running { GAP + 2.0 * DOT } else { 0.0 };
        let w = SIDE * 2.0 + galley.size().x + marks;
        let rect = Rect::from_min_size(pos2(x, strip.top()), vec2(w, HEIGHT - 1.0));
        x += w;
        let id = ui.scope_id().with(("tab", &tab.label));
        let sense = if tab.enabled() {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(rect, id, sense);
        let selected = tab.value == *current;
        let painter = ui.painter();
        let hovered = response.hovered() && tab.enabled();
        if hovered {
            let fill = if response.is_pointer_button_down_on() {
                t.control_hover
            } else {
                t.control
            };
            painter.rect_filled(rect, CornerRadius::ZERO, fill);
        }
        let ink = match () {
            () if !tab.enabled() => t.text_faint,
            () if selected || hovered => t.text,
            () => t.text_dim,
        };
        let mut at = pos2(rect.left() + SIDE, rect.center().y - galley.size().y / 2.0);
        let label_w = galley.size().x;
        painter.galley(at, galley, ink);
        at.x += label_w;
        if let Some((g, color)) = chip {
            let size = g.size() + vec2(10.0, 4.0);
            let r = Rect::from_min_size(pos2(at.x + GAP, rect.center().y - size.y / 2.0), size);
            painter.rect_filled(r, CornerRadius::ZERO, color.lerp_to_gamma(t.base, 0.84));
            painter.galley(r.center() - g.size() / 2.0, g, color);
            at.x = r.right();
        }
        if tab.running {
            let c = pos2(at.x + GAP + DOT, rect.center().y);
            painter.circle_filled(c, DOT, t.accent_ink);
        }
        if selected {
            let bar = Rect::from_min_max(pos2(rect.left(), strip.bottom() - BAR), strip.max);
            let bar = bar.with_max_x(rect.right());
            painter.rect_filled(bar, CornerRadius::ZERO, t.accent);
        }
        let response = hint(response, tab);
        if response.clicked() {
            *current = pick(tabs, *current, tab.value);
        }
    }
    *current != before
}

fn hint<T>(response: Response, tab: &Tab<T>) -> Response {
    if !tab.enabled() {
        response.on_hover_text(&tab.disabled)
    } else if !tab.hint.is_empty() {
        response.on_hover_text(&tab.hint)
    } else {
        response
    }
}

fn chip_galley(ui: &Ui, count: Count) -> (std::sync::Arc<egui::Galley>, Color32) {
    let t = theme::get(ui.ctx());
    let (n, color) = match count {
        Count::Waiting(n) => (n, t.accent_ink),
        Count::Errors(n) => (n, t.danger),
    };
    let galley = ui.painter().layout_no_wrap(
        n.to_string(),
        egui::FontId::monospace(10.5),
        Color32::PLACEHOLDER,
    );
    (galley, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum View {
        A,
        B,
        C,
    }

    fn strip() -> Vec<Tab<View>> {
        vec![
            Tab::new(View::A, "Lookups"),
            Tab::new(View::B, "Review").waiting(3),
            Tab::new(View::C, "Fill").disabled("Nothing to fill"),
        ]
    }

    #[test]
    fn a_click_picks_an_enabled_tab_and_a_disabled_one_keeps_the_current() {
        let tabs = strip();
        assert_eq!(pick(&tabs, View::A, View::B), View::B);
        assert_eq!(pick(&tabs, View::A, View::C), View::A);
    }

    #[test]
    fn counts_show_only_when_there_is_something() {
        assert_eq!(Tab::new(View::A, "A").waiting(0).count, None);
        assert_eq!(
            Tab::new(View::A, "A").errors(2).count,
            Some(Count::Errors(2))
        );
    }

    #[test]
    fn clicking_a_tab_switches_the_view() {
        let ctx = egui::Context::default();
        let mut current = View::A;
        let run = |events: Vec<egui::Event>, current: &mut View| {
            let input = egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 200.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                tabs(ui, &strip(), current);
            });
            output.textures_delta.clear();
        };
        run(Vec::new(), &mut current);
        // Just past the end of the first tab: inside the second.
        let first = 2.0 * SIDE
            + ctx.fonts_mut(|f| {
                f.layout_job(hud_job("Lookups", TEXT, TRACKING, Color32::WHITE))
                    .size()
                    .x
            });
        let at = pos2(first + 20.0, HEIGHT / 2.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(vec![egui::Event::PointerMoved(at)], &mut current);
        run(vec![press(true), press(false)], &mut current);
        assert_eq!(current, View::B);
    }
}
