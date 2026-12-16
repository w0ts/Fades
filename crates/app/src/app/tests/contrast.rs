//! The contrast audit (`contrast_audit.rs`) over the screens of the app:
//! no text may be painted too close to the colour under it, in any state
//! (idle, hovered, pressed), on any of these screens. A new screen worth
//! guarding goes into [`every_screen_reads`].

use eframe::egui;

use super::Harness;
use super::layout::{frame_with_texts, themed};
use crate::contrast_audit::Audit;
use crate::prefs::Page;

/// Runs `h`'s screen through the audit under `name`.
fn audit(a: &mut Audit, name: &str, h: &mut Harness) {
    let ctx = h.ctx.clone();
    let screen = h.screen;
    let (app, renderer) = (&mut h.app, &mut h.renderer);
    let mut run = |input: egui::RawInput| {
        let mut out = vec![0.0; 2 * 512];
        renderer.render(&mut out, 2, None);
        let mut output = ctx.run_ui(input, |ui| app.frame(ui));
        output.textures_delta.clear();
        output
    };
    a.screen(name, &ctx, screen, &mut run);
}

/// A harness with four tracks loaded.
fn with_tracks(name: &str, screen: egui::Vec2) -> Harness {
    let mut h = themed(name);
    h.screen = screen;
    h.tracks(&["Alpha", "Bravo", "Charlie", "Delta"]);
    for _ in 0..3 {
        h.frame();
    }
    h
}

#[test]
fn every_screen_reads() {
    let mut a = Audit::new();

    // The desktop window: decks, mixer, browser, status bar.
    for decks in [2, 4] {
        let mut h = with_tracks("contrast-main", egui::vec2(1500.0, 1000.0));
        h.app.settings.deck_count = decks;
        h.frame();
        audit(&mut a, &format!("main {decks} decks"), &mut h);
        // A row selected: click the first track's title.
        if let Some((_, rect)) = frame_with_texts(&mut h)
            .into_iter()
            .find(|(t, _)| t.starts_with("Alpha"))
        {
            super::cues::click(&mut h, rect.center(), egui::PointerButton::Primary);
            h.frame();
            audit(&mut a, &format!("main {decks} decks, row selected"), &mut h);
        }
    }

    // Every Preferences page, as the compact hub's screen draws it.
    for page in Page::ALL {
        let mut h = with_tracks("contrast-prefs", egui::vec2(1180.0, 820.0));
        h.app.settings.compact_hub = true;
        h.app.prefs.show_page(page);
        h.frame();
        h.frame();
        audit(&mut a, &format!("prefs {page:?}"), &mut h);
    }

    // The compact hub: tablet and phone.
    for (name, size) in [
        ("hub tablet", egui::vec2(1180.0, 820.0)),
        ("hub phone", egui::vec2(852.0, 393.0)),
    ] {
        let mut h = with_tracks("contrast-hub", size);
        h.app.settings.compact_hub = true;
        h.frame();
        h.frame();
        audit(&mut a, name, &mut h);
    }
    let mut h = with_tracks("contrast-hub-four", egui::vec2(852.0, 393.0));
    h.app.settings.compact_hub = true;
    h.app.settings.deck_count = 4;
    h.app.settings.hub_main = true;
    h.app.phone_shows = crate::app::PhoneShows::All;
    h.frame();
    h.frame();
    audit(&mut a, "hub phone four decks", &mut h);
    // Next (the matching list), its Auto box, a maximized browser.
    let mut h = with_tracks("contrast-next", egui::vec2(1500.0, 1000.0));
    h.app.browser.open_matching();
    h.frame();
    h.frame();
    audit(&mut a, "next", &mut h);
    if let Some(auto) = h.app.browser.auto_button.rect() {
        super::cues::click(&mut h, auto.center(), egui::PointerButton::Primary);
        h.frame();
        audit(&mut a, "next, auto box", &mut h);
    }
    let mut h = with_tracks("contrast-max", egui::vec2(1500.0, 1000.0));
    h.app.show_browser_maximized(true);
    h.frame();
    h.frame();
    audit(&mut a, "browser maximized", &mut h);

    // A question box and toasts over the main window.
    let mut h = with_tracks("contrast-ask", egui::vec2(1500.0, 1000.0));
    h.app.quit = crate::app::quit::Quit::Asking;
    h.app.quit_ask = Some(crate::modal::Ask::yes_no("Quit", "Quit now?", ()));
    crate::toast::info("An info toast");
    crate::toast::warning("A warning toast");
    crate::toast::error("An error toast");
    h.frame();
    h.frame();
    audit(&mut a, "question and toasts", &mut h);

    // A deck and the library as hub screens.
    for (name, slide) in [
        ("hub deck", crate::hub::Slide::Deck(0)),
        ("hub library", crate::hub::Slide::Library),
        ("hub fx", crate::hub::Slide::Fx),
    ] {
        let mut h = with_tracks("contrast-slide", egui::vec2(1180.0, 820.0));
        h.app.settings.compact_hub = true;
        h.app.hub_slide = Some(slide);
        h.frame();
        h.frame();
        audit(&mut a, name, &mut h);
    }

    // The setup: every step, in a window and on a phone.
    for (size, touch) in [
        (egui::vec2(1500.0, 1000.0), false),
        (egui::vec2(852.0, 393.0), true),
    ] {
        let mut h = with_tracks("contrast-setup", size);
        h.app.settings.compact_hub = touch;
        h.app.open_setup(crate::setup::Who::Again);
        for step in ["folder", "models", "test", "ready"] {
            h.frame();
            h.frame();
            audit(&mut a, &format!("setup {step}, touch {touch}"), &mut h);
            h.app.setup_continue();
        }
    }

    eprintln!(
        "contrast audit: {} texts judged, {} over images skipped, {} screens, {} states, {} frames",
        a.texts_checked, a.unresolved, a.screens, a.states, a.frames
    );
    a.assert_clean();
}
