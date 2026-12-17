use std::sync::atomic::Ordering;

use eframe::egui::{Context, ViewportCommand};
use fades_engine::EngineState;

use super::sleep::decks_playing;
use crate::App;
use crate::i18n::tr;
use crate::modal::{self, Ask};

const PLAYING: &str = "Caution! Decks are playing.";
const RUNNING: &str = "These tasks are still running:";
const STOPS: &str = "Quitting stops them.";
const QUIT: &str = "Quit?";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Quit {
    #[default]
    Free,
    Asking,
    Confirmed,
}

/// Whether quitting asks first: a deck plays, or tasks run.
fn asks(state: &EngineState, tasks: &[&str]) -> bool {
    decks_playing(state) || !tasks.is_empty()
}

/// What closing the app would cut off; `None`: nothing.
fn cut_off(state: &EngineState, tasks: &[&str]) -> Option<String> {
    if !asks(state, tasks) {
        return None;
    }
    let playing = decks_playing(state);
    let mut text = String::new();
    if playing {
        text.push_str(tr(PLAYING));
        text.push_str("\n\n");
    }
    if !tasks.is_empty() {
        text.push_str(tr(RUNNING));
        for task in tasks {
            text.push_str("\n• ");
            text.push_str(tr(task));
        }
        text.push_str("\n\n");
        text.push_str(tr(STOPS));
        text.push_str("\n\n");
    }
    Some(text)
}

fn question(state: &EngineState, tasks: &[&str]) -> Option<String> {
    cut_off(state, tasks).map(|text| text + tr(QUIT))
}

/// Brings the window back from the Dock or from behind others, to show the
/// question.
pub(crate) fn show_window(ctx: &Context) {
    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(ViewportCommand::Focus);
}

impl App {
    fn running_tasks(&self) -> Vec<&'static str> {
        let mut tasks = self.browser.running_tasks();
        if self.recorder.recording() {
            tasks.push("Recording the mix");
        }
        if self.moving.works() {
            tasks.push("Moving your files");
        }
        tasks.extend(crate::addon::quit_tasks());
        tasks
    }

    /// What closing the app now would cut off, for a close that something
    /// else than the person starts.
    pub(crate) fn cut_off_by_closing(&self, state: &EngineState) -> Option<String> {
        cut_off(state, &self.running_tasks())
    }

    /// Holds back a close the question must answer first. `true`: held.
    fn catch_close(&mut self, ctx: &Context, state: &EngineState) -> bool {
        if self.quit == Quit::Confirmed || !ctx.input(|i| i.viewport().close_requested()) {
            return false;
        }
        let Some(text) = question(state, &self.running_tasks()) else {
            return false;
        };
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        if self.quit != Quit::Asking {
            self.quit = Quit::Asking;
            self.quit_ask = Some(Ask::yes_no("Quit", text, ()));
        }
        true
    }

    /// A close asked while the window is minimized or covered: no frame is
    /// drawn then, so the close would go through unasked. It is held, and
    /// the window comes back to show the question. Asleep, nothing plays:
    /// the close goes through.
    pub(crate) fn guard_hidden_quit(&mut self, ctx: &Context) {
        let hidden_close = ctx.input(|i| {
            let viewport = i.viewport();
            viewport.visible() == Some(false) && viewport.close_requested()
        });
        if hidden_close && !self.idle.asleep() {
            let state = self.engine_state();
            self.ask_from_hidden(ctx, &state);
        }
    }

    pub(crate) fn ask_from_hidden(&mut self, ctx: &Context, state: &EngineState) {
        if self.catch_close(ctx, state) {
            show_window(ctx);
        }
    }

    /// Keeps `quit_asks` true while quitting would ask, for the quit that
    /// comes from outside the window (`quit_event`). Written every drawn
    /// frame; a sleeping app plays nothing.
    pub(crate) fn note_quit_question(&self, state: &EngineState) {
        let asks_now = self.quit != Quit::Confirmed && asks(state, &self.running_tasks());
        self.quit_asks.store(asks_now, Ordering::Relaxed);
    }

    pub(crate) fn guard_quit(&mut self, ctx: &Context, state: &EngineState) {
        self.catch_close(ctx, state);
        self.note_quit_question(state);
        if self.quit != Quit::Asking {
            return;
        }
        if modal::show(ctx, &mut self.quit_ask).is_some() {
            self.quit = Quit::Confirmed;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if self.quit_ask.is_none() {
            self.quit = Quit::Free;
        }
    }

    pub(crate) fn ask_reset(&mut self) {
        self.reset_ask = Some(
            Ask::new(RESET, reset_text())
                .cancel("Cancel")
                .danger("Delete and Restart", ()),
        );
    }

    pub(crate) fn reset_prompt(&mut self, ctx: &Context) {
        if modal::show(ctx, &mut self.reset_ask).is_some() {
            crate::support::reset::request();
            self.quit = Quit::Confirmed;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

const RESET: &str = "Reset All Settings";

fn reset_text() -> String {
    let mut text = String::new();
    let kept = crate::support::reset::kept(fades_library::backup::KEEPS_BACKUPS);
    for (heading, items) in [
        ("This deletes:", crate::support::reset::DELETED),
        ("This stays:", &kept[..]),
    ] {
        text.push_str(tr(heading));
        for item in items {
            text.push_str("\n• ");
            text.push_str(tr(item));
        }
        text.push_str("\n\n");
    }
    text.push_str(tr("Fades closes and starts again as on first launch."));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_playing_deck_asks() {
        let mut state = EngineState::default();
        assert_eq!(question(&state, &[]), None);
        state.preview.playing = true;
        assert_eq!(
            question(&state, &[]),
            None,
            "the preview player does not count"
        );
        state.decks[3].playing = true;
        assert_eq!(
            question(&state, &[]).as_deref(),
            Some("Caution! Decks are playing.\n\nQuit?")
        );
    }

    #[test]
    fn a_timecode_deck_whose_record_stands_still_does_not_ask() {
        let mut state = EngineState::default();
        state.decks[0].playing = true;
        state.timecode[0] = Some(fades_engine::timecode::TimecodeState::default());
        assert_eq!(question(&state, &[]), None, "the record stands still");
        state.timecode[0] = Some(fades_engine::timecode::TimecodeState {
            pitch: 1.0,
            ..fades_engine::timecode::TimecodeState::default()
        });
        assert!(question(&state, &[]).is_some(), "the record turns");
    }

    #[test]
    fn running_tasks_ask_and_are_listed() {
        let mut state = EngineState::default();
        let tasks = ["Analyzing tracks", "Writing tags to files"];
        assert_eq!(
            question(&state, &tasks).as_deref(),
            Some(
                "These tasks are still running:\n• Analyzing tracks\n• Writing tags to files\
                 \n\nQuitting stops them.\n\nQuit?"
            )
        );
        state.decks[0].playing = true;
        let text = question(&state, &tasks[..1]).unwrap_or_default();
        assert!(
            text.starts_with("Caution! Decks are playing.\n\nThese tasks"),
            "{text}"
        );
    }
}
