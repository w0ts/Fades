//! The shared question: a title, a text and its answers, drawn as a small
//! [`Popup`]. The first answer that is not a cancel is the primary (Enter
//! gives it); the other answers sit on the footer's left.

use eframe::egui;

use crate::toolkit::popup::{self, Answer, Popup};

#[derive(Debug, Clone)]
pub struct Ask<T> {
    title: String,
    text: String,
    buttons: Vec<Button<T>>,
    /// The layer it draws on (see [`Popup::order`]). A question always draws
    /// above the pages, the full-screen Preferences included: nobody can
    /// answer one they cannot see.
    order: Option<egui::Order>,
}

#[derive(Debug, Clone)]
struct Button<T> {
    label: String,
    answer: Option<T>,
    danger: bool,
    /// Never the primary: it sits on the footer's left and only a click
    /// gives it.
    side: bool,
}

impl<T> Ask<T> {
    pub fn new(title: &str, text: impl Into<String>) -> Self {
        Self {
            title: title.to_owned(),
            text: text.into(),
            buttons: Vec::new(),
            order: Some(egui::Order::Tooltip),
        }
    }

    /// Draws it on `order`, as [`Popup::order`].
    #[must_use]
    pub fn order(mut self, order: egui::Order) -> Self {
        self.order = Some(order);
        self
    }

    pub fn yes_no(title: &str, text: impl Into<String>, yes: T) -> Self {
        Self::new(title, text).cancel("No").button("Yes", yes)
    }

    /// A question whose answer deletes, overwrites or discards something:
    /// Cancel, then `label` in red.
    pub fn destructive(title: &str, text: impl Into<String>, label: &str, answer: T) -> Self {
        Self::new(title, text)
            .cancel("Cancel")
            .danger(label, answer)
    }

    fn push(mut self, label: &str, answer: Option<T>, danger: bool) -> Self {
        self.buttons.push(Button {
            label: label.to_owned(),
            answer,
            danger,
            side: false,
        });
        self
    }

    /// An answer that is never the primary, even as the only one: it sits
    /// on the footer's left and Enter does not give it.
    #[must_use]
    pub fn side(mut self, label: &str, answer: T) -> Self {
        self = self.push(label, Some(answer), false);
        if let Some(button) = self.buttons.last_mut() {
            button.side = true;
        }
        self
    }

    #[must_use]
    pub fn button(self, label: &str, answer: T) -> Self {
        self.push(label, Some(answer), false)
    }

    /// An answer that deletes, overwrites or discards something: drawn
    /// red. Enter still gives it when it is the first answer.
    #[must_use]
    pub fn danger(self, label: &str, answer: T) -> Self {
        self.push(label, Some(answer), true)
    }

    #[must_use]
    pub fn cancel(self, label: &str) -> Self {
        self.push(label, None, false)
    }

    /// What its primary answers (tests).
    #[cfg(test)]
    pub fn yes(self) -> Option<T> {
        let primary = self.primary()?;
        self.answer(primary)
    }

    fn answer(self, i: usize) -> Option<T> {
        self.buttons.into_iter().nth(i).and_then(|b| b.answer)
    }

    /// The button Enter presses: the first that is not a cancel.
    fn primary(&self) -> Option<usize> {
        self.buttons
            .iter()
            .position(|b| b.answer.is_some() && !b.side)
    }

    /// The popup, and which button each of its extras is.
    fn popup(&self) -> (Popup, Vec<usize>) {
        let primary = self.primary();
        let mut popup = Popup::new("ask", &self.title);
        if let Some(order) = self.order {
            popup = popup.order(order);
        }
        let mut extras = Vec::new();
        let mut cancelled = false;
        for (i, b) in self.buttons.iter().enumerate() {
            popup = match (Some(i) == primary, b.answer.is_none(), b.danger) {
                (true, _, true) => popup.danger(&b.label),
                (true, _, false) => popup.primary(&b.label),
                (false, true, _) if !cancelled => {
                    cancelled = true;
                    popup.cancel(&b.label)
                }
                (false, _, danger) => {
                    extras.push(i);
                    if danger {
                        popup.extra_danger(&b.label)
                    } else {
                        popup.extra(&b.label)
                    }
                }
            };
        }
        (popup, extras)
    }

    /// The button behind a popup's answer; `None` for a cancel.
    fn button_of(&self, answer: Answer, extras: &[usize]) -> Option<usize> {
        match answer {
            Answer::Primary => self.primary(),
            Answer::Extra(n) => extras.get(n).copied(),
            Answer::Cancel => None,
        }
    }
}

/// What a popup's keys ask for: Enter confirms, Esc cancels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Confirm,
    Cancel,
}

/// The Enter (without a modifier) or Esc pressed this frame: every popup
/// answers them as its confirm and cancel buttons.
pub fn key(ctx: &egui::Context) -> Option<Key> {
    ctx.input(|i| {
        if i.key_pressed(egui::Key::Escape) {
            Some(Key::Cancel)
        } else if i.events.iter().any(|e| {
            matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. }
                if modifiers.is_none())
        }) {
            Some(Key::Confirm)
        } else {
            None
        }
    })
}

/// Enter was pressed this frame (the popup's confirm).
pub fn confirmed(ctx: &egui::Context) -> bool {
    key(ctx) == Some(Key::Confirm)
}

/// Esc was pressed this frame (the popup's cancel).
pub fn cancelled(ctx: &egui::Context) -> bool {
    key(ctx) == Some(Key::Cancel)
}

pub fn show<T>(ctx: &egui::Context, slot: &mut Option<Ask<T>>) -> Option<T> {
    let ask = slot.as_ref()?;
    let (popup, extras) = ask.popup();
    let text = ask.text.clone();
    let answer = popup.show(ctx, |ui| popup::lead(ui, &text)).answer?;
    let button = ask.button_of(answer, &extras);
    slot.take()?.answer(button?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_button_gives_its_answer() {
        let ask = || {
            Ask::new("Import", "Which tags?")
                .button("Collection", 1)
                .button("File", 2)
                .cancel("Cancel")
        };
        assert_eq!(ask().answer(0), Some(1));
        assert_eq!(ask().answer(1), Some(2));
        assert_eq!(ask().answer(2), None);
        assert_eq!(Ask::yes_no("Delete", "Sure?", ()).answer(0), None);
        assert_eq!(Ask::yes_no("Delete", "Sure?", ()).answer(1), Some(()));
    }

    #[test]
    fn the_first_answer_is_the_primary_and_the_others_go_left() {
        let ask = Ask::new("Crash", "Report it?")
            .cancel("Not Now")
            .button("Report", 1)
            .danger("Delete Log", 2);
        let (_, extras) = ask.popup();
        assert_eq!(extras, [2]);
        assert_eq!(ask.button_of(Answer::Primary, &extras), Some(1));
        assert_eq!(ask.button_of(Answer::Extra(0), &extras), Some(2));
        assert_eq!(ask.button_of(Answer::Cancel, &extras), None);
        let delete = Ask::new("Delete", "Sure?")
            .cancel("Cancel")
            .danger("Delete", ());
        assert_eq!(delete.primary(), Some(1), "a red answer is still Enter's");
    }

    #[test]
    fn a_side_answer_is_never_the_primary() {
        let ask = Ask::new("Add", "Some are there")
            .cancel("Cancel")
            .button("Skip those", 1)
            .side("Add anyway", 2);
        assert_eq!(ask.primary(), Some(1));
        assert_eq!(ask.popup().1, [2], "on the left");
        let alone = Ask::new("Add", "All are there")
            .cancel("Cancel")
            .side("Add anyway", 2);
        assert_eq!(alone.primary(), None, "Enter gives nothing");
        assert_eq!(alone.answer(1), Some(2), "a click still does");
    }

    fn frame(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        slot: &mut Option<Ask<()>>,
    ) -> Option<()> {
        let mut answer = None;
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| answer = show(ui.ctx(), slot));
        output.textures_delta.clear();
        answer
    }

    #[test]
    fn escape_closes_the_question_without_an_answer() {
        let ctx = egui::Context::default();
        let mut slot = None;
        assert_eq!(frame(&ctx, vec![], &mut slot), None);
        slot = Some(Ask::yes_no("Delete", "Sure?", ()));
        assert_eq!(frame(&ctx, vec![], &mut slot), None);
        assert!(slot.is_some(), "it stays until answered");
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(frame(&ctx, vec![escape], &mut slot), None);
        assert!(slot.is_none());
    }

    #[test]
    fn enter_gives_the_highlighted_answer() {
        let ctx = egui::Context::default();
        let mut slot = None;
        assert_eq!(frame(&ctx, vec![], &mut slot), None);
        slot = Some(Ask::yes_no("Delete", "Sure?", ()));
        assert_eq!(frame(&ctx, vec![], &mut slot), None);
        let enter = |modifiers| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let shift = egui::Modifiers::SHIFT;
        assert_eq!(frame(&ctx, vec![enter(shift)], &mut slot), None);
        assert!(slot.is_some(), "Shift+Enter is not Enter");
        assert_eq!(
            frame(&ctx, vec![enter(egui::Modifiers::NONE)], &mut slot),
            Some(())
        );
        assert!(slot.is_none());
    }
}
