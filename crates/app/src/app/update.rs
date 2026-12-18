//! The new-version notice in the app's bar and the install that follows a
//! click on Install and Restart: a popup with the download's progress, then
//! the app quits and the update starts it again
//! ([`crate::support::update::install`]). Whatever the quit would cut off by
//! then (a deck that plays, a recording) is asked about first.

use crate::toolkit::Space;
use eframe::egui::{Context, Ui, ViewportCommand};
use fades_engine::EngineState;

use crate::App;
use crate::i18n::tr;
use crate::modal::{self, Ask};
use crate::support::github;
use crate::support::update::install::{self, Install, Installs, Ready, Stage};
use crate::support::update::{self, Found};
use crate::toolkit::popup::{self, Answer, Popup};
use crate::toolkit::{Button, Role, page};

const TITLE: &str = "Install Update";
const READY: &str = "The update is ready. Restart now?";

/// The install's questions and progress.
#[derive(Debug, Default)]
pub(crate) struct UpdateInstall {
    /// Downloaded and checked, with its version: installed once the app
    /// quits for it.
    ready: Option<(String, Ready)>,
    /// Asked before quitting for it while that would cut something off.
    restart: Option<Ask<()>>,
    /// Why this copy cannot install the update itself.
    refusal: Option<Ask<()>>,
    /// The download under way.
    running: Option<Install>,
    /// The popup is open (the download, then its error if it failed).
    open: bool,
    error: String,
    /// Look again at the next frame (an add-on's source changed).
    recheck: bool,
}

/// "Fades 1.2.3 is available".
fn available(found: &Found) -> String {
    tr("{product} {v} is available")
        .replace("{product}", &found.source.product)
        .replace("{v}", found.release.version())
}

/// Why `found` cannot be installed by this copy, as the popup says it.
fn refusal_text(found: &Found, reason: &str) -> String {
    format!(
        "{}\n\n{}",
        tr("{product} cannot install this update itself: {reason}")
            .replace("{product}", &found.source.product)
            .replace("{reason}", tr(reason)),
        tr("Download it from the release's page instead.")
    )
}

/// The download's line under the progress bar: "12.3 of 58.9 MB".
fn progress_text(stage: Stage) -> String {
    match stage {
        Stage::Downloading { total: 0, .. } => tr("Downloading…").to_owned(),
        Stage::Downloading { done, total } => {
            let mb = |b: u64| b as f64 / 1_000_000.0;
            format!("{:.1} {} {:.1} MB", mb(done), tr("of"), mb(total))
        }
        Stage::Preparing => tr("Checking the update…").to_owned(),
    }
}

fn part(stage: Stage) -> Option<f32> {
    match stage {
        Stage::Downloading { done, total } if total > 0 => Some(done as f32 / total as f32),
        _ => None,
    }
}

impl App {
    /// Looks for a new version, from the add-ons' source if one has its own.
    pub(crate) fn start_update_check(&mut self) {
        self.update = update::Check::start(crate::addon::updates);
    }

    /// An add-on's source changed: look again at the next frame (not while
    /// the add-ons are being called).
    pub(crate) fn recheck_updates(&mut self) {
        self.update_install.recheck = true;
    }

    /// The notice in the app's bar: the release's notes, Install and
    /// Restart, and Skip.
    pub(crate) fn update_notice(&mut self, ui: &mut Ui, state: &EngineState) {
        self.update.poll();
        let Some(found) = self.update.found.clone() else {
            return;
        };
        if !update::shows(&found.release, self.settings.dismissed_version.as_deref()) {
            return;
        }
        if ui
            .link(available(&found))
            .on_hover_text(tr("Opens the release's notes in your browser"))
            .clicked()
        {
            github::open(found.release.url());
        }
        if found.installs != Installs::Link
            && self.update_install.running.is_none()
            && ui
                .add(Button::new(tr("Install and Restart")).role(Role::Primary))
                .on_hover_text(tr(
                    "Downloads the new version, checks it and restarts with it",
                ))
                .clicked()
        {
            self.ask_install(ui.ctx(), &found, state);
        }
        if ui
            .small_button("×")
            .on_hover_text(tr("Skip this version"))
            .clicked()
        {
            self.settings.dismissed_version = Some(found.release.version().to_owned());
        }
    }

    fn ask_install(&mut self, ctx: &Context, found: &Found, state: &EngineState) {
        match found.installs {
            Installs::No(reason) => {
                self.update_install.refusal = Some(
                    Ask::new(TITLE, refusal_text(found, reason))
                        .cancel("Close")
                        .button("Open Release Page", ()),
                );
            }
            Installs::Yes
                if self
                    .update_install
                    .ready
                    .as_ref()
                    .is_some_and(|(v, _)| v == found.release.version()) =>
            {
                self.install_ready(ctx, state);
            }
            Installs::Yes => self.begin_install(found),
            Installs::Link => {}
        }
    }

    fn begin_install(&mut self, found: &Found) {
        self.update_install.running = Some(Install::start(found));
        self.update_install.error.clear();
        self.update_install.open = true;
    }

    /// The update is downloaded: quits for it, or asks first when that cuts
    /// something off. It may have started since the click: a download takes
    /// minutes.
    fn install_ready(&mut self, ctx: &Context, state: &EngineState) {
        match self.cut_off_by_closing(state) {
            None => self.quit_to_install(ctx),
            Some(text) => {
                self.update_install.restart = Some(
                    Ask::new(TITLE, text + tr(READY))
                        .cancel("Later")
                        .button("Restart Now", ()),
                );
            }
        }
    }

    fn quit_to_install(&mut self, ctx: &Context) {
        let Some((version, ready)) = self.update_install.ready.take() else {
            return;
        };
        if let Some(file) = &ready.addon
            && let Err(e) = self.keep_updated_addon(file)
        {
            // The new version would start without the add-on: stay with this one, with the
            // download kept for another try.
            crate::toast::error(format!("{}: {e}", file.display()));
            self.update_install.ready = Some((version, ready));
            return;
        }
        install::arm(ready.plan);
        self.quit = super::Quit::Confirmed;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// The install's popups, every frame.
    pub(crate) fn update_prompts(&mut self, ctx: &Context, state: &EngineState) {
        if std::mem::take(&mut self.update_install.recheck) && self.update_install.running.is_none()
        {
            // Another source may offer another version.
            self.update_install.ready = None;
            self.start_update_check();
        }
        let found = self.update.found.clone();
        if modal::show(ctx, &mut self.update_install.restart).is_some() {
            self.quit_to_install(ctx);
        }
        if modal::show(ctx, &mut self.update_install.refusal).is_some()
            && let Some(found) = &found
        {
            github::open(found.release.url());
        }
        if let Some(found) = &found {
            self.install_popup(ctx, found, state);
        }
    }

    fn install_popup(&mut self, ctx: &Context, found: &Found, state: &EngineState) {
        if !self.update_install.open {
            return;
        }
        let outcome = self.update_install.running.as_ref().and_then(Install::poll);
        match outcome {
            Some(Ok(ready)) => {
                self.update_install = UpdateInstall {
                    ready: Some((found.release.version().to_owned(), ready)),
                    ..UpdateInstall::default()
                };
                self.install_ready(ctx, state);
                return;
            }
            Some(Err(e)) => {
                self.update_install.running = None;
                self.update_install.error = e;
            }
            None => {}
        }
        let stage = self.update_install.running.as_ref().map(Install::stage);
        let failed = stage.is_none();
        let shown = Popup::new("update-install", TITLE)
            .extra("Open Release Page")
            .cancel(if failed { "Close" } else { "Cancel" })
            .error(self.update_install.error.clone())
            .show(ctx, |ui| {
                let lead = tr("Installing {product} {v}. It restarts when the update is ready.")
                    .replace("{product}", &found.source.product)
                    .replace("{v}", found.release.version());
                popup::lead(ui, &lead);
                if let Some(stage) = stage {
                    ui.add_space(Space::L);
                    page::progress(ui, part(stage));
                    ui.add_space(Space::S);
                    popup::hint(ui, &progress_text(stage));
                }
            });
        if stage.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        match shown.answer {
            Some(Answer::Extra(_)) => github::open(found.release.url()),
            Some(Answer::Cancel) => {
                if let Some(running) = self.update_install.running.take() {
                    running.cancel();
                }
                self.update_install.open = false;
                self.update_install.error.clear();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::update::{Release, UpdateSource};

    fn found(installs: Installs) -> Found {
        Found {
            release: Release {
                tag: "v0.0.2".into(),
                page: "https://github.com/o/r/releases/tag/v0.0.2".into(),
                assets: Vec::new(),
            },
            source: UpdateSource::new("o/r", "R", "Fades Plus"),
            addon: None,
            installs,
        }
    }

    #[test]
    fn the_notice_names_the_edition_and_the_progress_reads_in_megabytes() {
        assert_eq!(
            available(&found(Installs::Yes)),
            "Fades Plus 0.0.2 is available"
        );
        let text = refusal_text(
            &found(Installs::Link),
            "this copy runs from a build folder.",
        );
        assert!(text.starts_with(
            "Fades Plus cannot install this update itself: this copy runs from a build folder."
        ));
        let stage = Stage::Downloading {
            done: 12_300_000,
            total: 58_900_000,
        };
        assert_eq!(progress_text(stage), "12.3 of 58.9 MB");
        assert!((part(stage).unwrap() - 0.2088).abs() < 0.001);
        assert_eq!(part(Stage::Preparing), None);
    }

    #[test]
    fn a_copy_that_cannot_install_says_why() {
        let (mut app, _renderer) = App::offline();
        let (ctx, state) = (Context::default(), EngineState::default());
        let no = Installs::No("this copy runs from a build folder.");
        app.ask_install(&ctx, &found(no), &state);
        assert!(app.update_install.refusal.is_some());
        assert!(app.update_install.running.is_none());
        app.recheck_updates();
        assert!(app.update_install.recheck);
    }

    #[test]
    fn a_deck_started_during_the_download_is_asked_about_before_the_app_closes() {
        let (mut app, _renderer) = App::offline();
        let ctx = Context::default();
        let mut state = EngineState::default();
        state.decks[1].playing = true;
        let version = found(Installs::Yes).release.version().to_owned();
        app.update_install.ready = Some((version, install::stand_in()));
        app.install_ready(&ctx, &state);
        assert_eq!(app.quit, super::super::Quit::Free, "the set goes on");
        assert!(app.update_install.restart.take().is_some(), "asked");
        assert!(app.update_install.ready.is_some(), "Later keeps it");
        // Asked for again once the set is over: no second download.
        state.decks[1].playing = false;
        app.ask_install(&ctx, &found(Installs::Yes), &state);
        assert!(app.update_install.running.is_none());
        assert_eq!(app.quit, super::super::Quit::Confirmed);
    }
}
