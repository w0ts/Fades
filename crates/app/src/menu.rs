use std::sync::mpsc::{self, Receiver};

use eframe::egui;
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{AboutMetadata, CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    Preferences,
    Undo,
    Redo,
    ImportNml,
    ImportLibraryXml,
    ImportCollection,
    ExportCollection,
    ToggleFx,
    Decks(usize),
    ReportProblem,
    ShowLogFile,
    ResetSettings,
    ToggleFullScreen,
}

const PREFERENCES: &str = "preferences";
const QUIT: &str = "quit";
const UNDO: &str = "edit.undo";
const REDO: &str = "edit.redo";
const IMPORT_NML: &str = "edit.import_nml";
const IMPORT_COLLECTION: &str = "edit.import_collection";
const IMPORT_LIBRARY_XML: &str = "edit.import_library_xml";
const EXPORT_COLLECTION: &str = "edit.export_collection";
const FX: &str = "view.fx";
const TWO_DECKS: &str = "view.decks.2";
const FOUR_DECKS: &str = "view.decks.4";
const REPORT_PROBLEM: &str = "help.report_problem";
const SHOW_LOG: &str = "help.show_log";
const RESET_SETTINGS: &str = "help.reset_settings";
const FULL_SCREEN: &str = "view.full_screen";

enum Titled {
    Item(MenuItem),
    Check(CheckMenuItem),
    Sub(Submenu),
    Predefined(PredefinedMenuItem),
}

impl Titled {
    fn set_text(&self, text: &str) {
        match self {
            Self::Item(i) => i.set_text(text),
            Self::Check(i) => i.set_text(text),
            Self::Sub(i) => i.set_text(text),
            Self::Predefined(i) => i.set_text(text),
        }
    }
}

pub struct AppMenu {
    _menu: Menu,
    _quit_events: Option<crate::quit_event::QuitEvents>,
    titled: Vec<(Titled, &'static str)>,
    undo: MenuItem,
    redo: MenuItem,
    fx: CheckMenuItem,
    two_decks: CheckMenuItem,
    four_decks: CheckMenuItem,
    events: Receiver<MenuCommand>,
}

impl AppMenu {
    #[allow(clippy::too_many_lines)]
    pub fn install(
        ctx: &egui::Context,
        quit_asks: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Self, muda::Error> {
        let cmd = |code| Some(Accelerator::new(Modifiers::META, code));
        let menu = Menu::new();

        let about = PredefinedMenuItem::about(
            None,
            Some(AboutMetadata {
                name: Some("Fades".into()),
                version: Some(crate::support::version().into()),
                license: Some(env!("CARGO_PKG_LICENSE").into()),
                ..AboutMetadata::default()
            }),
        );
        let preferences = MenuItem::with_id(PREFERENCES, "Preferences…", true, cmd(Code::Comma));
        let services = PredefinedMenuItem::services(None);
        let hide = PredefinedMenuItem::hide(None);
        let hide_others = PredefinedMenuItem::hide_others(None);
        let show_all = PredefinedMenuItem::show_all(None);
        let quit = MenuItem::with_id(QUIT, "Quit Fades", true, cmd(Code::KeyQ));
        let app = Submenu::new("Fades", true);
        app.append_items(&[
            &about,
            &PredefinedMenuItem::separator(),
            &preferences,
            &PredefinedMenuItem::separator(),
            &services,
            &PredefinedMenuItem::separator(),
            &hide,
            &hide_others,
            &show_all,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;

        let import_nml = MenuItem::with_id(IMPORT_NML, "Import NML…", true, None);
        let import_library_xml =
            MenuItem::with_id(IMPORT_LIBRARY_XML, "Import Library XML…", true, None);
        let import_collection =
            MenuItem::with_id(IMPORT_COLLECTION, "Import Collection…", true, None);
        let export_collection =
            MenuItem::with_id(EXPORT_COLLECTION, "Export Collection…", true, None);
        // No accelerators: the menu would take Cmd+Z from the text fields;
        // the app reads the keys itself (`App::update_undo`).
        let undo = MenuItem::with_id(UNDO, "Undo", false, None);
        let redo = MenuItem::with_id(REDO, "Redo", false, None);
        let edit = Submenu::new("Edit", true);
        edit.append_items(&[
            &undo,
            &redo,
            &PredefinedMenuItem::separator(),
            &import_nml,
            &import_library_xml,
            &import_collection,
            &export_collection,
        ])?;

        let fx = CheckMenuItem::with_id(FX, "FX Units", true, true, None);
        let two_decks = CheckMenuItem::with_id(TWO_DECKS, "2 Decks", true, true, None);
        let four_decks = CheckMenuItem::with_id(FOUR_DECKS, "4 Decks", true, false, None);
        let decks = Submenu::new("Decks", true);
        decks.append_items(&[&two_decks, &four_decks])?;
        // The app's own full screen (see `app::FullScreen`), not the system's.
        let fullscreen = MenuItem::with_id(
            FULL_SCREEN,
            "Toggle Full Screen",
            true,
            Some(Accelerator::new(
                Modifiers::META | Modifiers::CONTROL,
                Code::KeyF,
            )),
        );
        let view = Submenu::new("View", true);
        view.append_items(&[
            &fx,
            &PredefinedMenuItem::separator(),
            &decks,
            &PredefinedMenuItem::separator(),
            &fullscreen,
        ])?;

        let minimize = PredefinedMenuItem::minimize(None);
        let front = PredefinedMenuItem::bring_all_to_front(None);
        let window = Submenu::new("Window", true);
        window.append_items(&[&minimize, &PredefinedMenuItem::separator(), &front])?;

        let report_problem = MenuItem::with_id(REPORT_PROBLEM, "Report a Problem…", true, None);
        let show_log = MenuItem::with_id(SHOW_LOG, "Show Log File", true, None);
        let reset_settings = MenuItem::with_id(RESET_SETTINGS, "Reset All Settings…", true, None);
        let help = Submenu::new("Help", true);
        help.append_items(&[
            &report_problem,
            &show_log,
            &PredefinedMenuItem::separator(),
            &reset_settings,
        ])?;
        let titled = vec![
            (Titled::Predefined(about), "About Fades"),
            (Titled::Item(preferences), "Preferences…"),
            (Titled::Predefined(services), "Services"),
            (Titled::Predefined(hide), "Hide Fades"),
            (Titled::Predefined(hide_others), "Hide Others"),
            (Titled::Predefined(show_all), "Show All"),
            (Titled::Item(quit), "Quit Fades"),
            (Titled::Sub(edit.clone()), "Edit"),
            (Titled::Item(import_nml), "Import NML…"),
            (Titled::Item(import_library_xml), "Import Library XML…"),
            (Titled::Item(import_collection), "Import Collection…"),
            (Titled::Item(export_collection), "Export Collection…"),
            (Titled::Check(fx.clone()), "FX Units"),
            (Titled::Check(two_decks.clone()), "2 Decks"),
            (Titled::Check(four_decks.clone()), "4 Decks"),
            (Titled::Sub(decks), "Decks"),
            (Titled::Sub(view.clone()), "View"),
            (Titled::Item(fullscreen), "Toggle Full Screen"),
            (Titled::Sub(window.clone()), "Window"),
            (Titled::Predefined(minimize), "Minimize"),
            (Titled::Predefined(front), "Bring All to Front"),
            (Titled::Sub(help.clone()), "Help"),
            (Titled::Item(report_problem), "Report a Problem…"),
            (Titled::Item(show_log), "Show Log File"),
            (Titled::Item(reset_settings), "Reset All Settings…"),
        ];

        menu.append_items(&[&app, &edit, &view, &window, &help])?;
        menu.init_for_nsapp();
        window.set_as_windows_menu_for_nsapp();
        help.set_as_help_menu_for_nsapp();

        let (tx, events) = mpsc::channel();
        let wake = ctx.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let command = match event.id().0.as_str() {
                PREFERENCES => MenuCommand::Preferences,
                UNDO => MenuCommand::Undo,
                REDO => MenuCommand::Redo,
                IMPORT_NML => MenuCommand::ImportNml,
                IMPORT_LIBRARY_XML => MenuCommand::ImportLibraryXml,
                IMPORT_COLLECTION => MenuCommand::ImportCollection,
                EXPORT_COLLECTION => MenuCommand::ExportCollection,
                FX => MenuCommand::ToggleFx,
                TWO_DECKS => MenuCommand::Decks(2),
                FOUR_DECKS => MenuCommand::Decks(4),
                REPORT_PROBLEM => MenuCommand::ReportProblem,
                SHOW_LOG => MenuCommand::ShowLogFile,
                RESET_SETTINGS => MenuCommand::ResetSettings,
                FULL_SCREEN => MenuCommand::ToggleFullScreen,
                QUIT => {
                    wake.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                _ => return,
            };
            tx.send(command).ok();
            wake.request_repaint();
        }));
        // The Dock's Quit and the system's quit ask as the menu's does.
        let quit_events = objc2::MainThreadMarker::new()
            .map(|mtm| crate::quit_event::QuitEvents::install(mtm, quit_asks, ctx.clone()));
        if quit_events.is_none() {
            log::warn!("the quit request is left to the system: not on the main thread");
        }
        let menu = Self {
            _menu: menu,
            _quit_events: quit_events,
            titled,
            undo,
            redo,
            fx,
            two_decks,
            four_decks,
            events,
        };
        menu.retitle();
        Ok(menu)
    }

    pub fn retitle(&self) {
        for (entry, english) in &self.titled {
            entry.set_text(crate::i18n::tr(english));
        }
    }

    pub fn commands(&self) -> Vec<MenuCommand> {
        self.events.try_iter().collect()
    }

    /// Ticks, and the undo and redo entries named after their step
    /// (disabled when there is none).
    pub fn sync(&self, fx: bool, deck_count: usize, undo: Option<&str>, redo: Option<&str>) {
        for (item, verb, label) in [(&self.undo, "Undo", undo), (&self.redo, "Redo", redo)] {
            let text = crate::undo::menu_text(verb, label);
            if item.text() != text {
                item.set_text(text);
            }
            if item.is_enabled() != label.is_some() {
                item.set_enabled(label.is_some());
            }
        }
        let checks = [
            (&self.fx, fx),
            (&self.two_decks, deck_ticks(deck_count)[0]),
            (&self.four_decks, deck_ticks(deck_count)[1]),
        ];
        for (item, on) in checks {
            if item.is_checked() != on {
                item.set_checked(on);
            }
        }
    }
}

fn deck_ticks(deck_count: usize) -> [bool; 2] {
    [deck_count != 4, deck_count == 4]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_deck_count_is_ticked() {
        assert_eq!(deck_ticks(2), [true, false]);
        assert_eq!(deck_ticks(4), [false, true]);
    }
}
