//! A Digitone II deck's editor: the box's whole editor (the Wishes app's
//! screens, `dn2ui`), drawn inside a large popup of Fades while the box
//! keeps sounding on its deck. It is a client of the daemon Fades runs
//! (`dn2d_link`), from Fades' own process, so the daemon lets it in.
//!
//! The editor lives on while its popup is closed (it opens again at once,
//! on the page it showed, with its undo history) and goes when its deck is
//! no longer a DN2 deck or its box changes or goes (`editor_rules::next`).
//! Its own windows (settings, presets, kits, snapshots) stay above the
//! popup, and Esc closes them before the popup.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use dn2ui::app::App;
use dn2ui::history::Past;
use dn2ui::host::{EmbedSide, Host, Kept};
use eframe::egui::{self, LayerId, Order, vec2};
use fades_dn2::usb::BoxId;

use super::Look;
use super::editor_rules::{self, Next};
use crate::toolkit::popup::{self, Popup, Size};

/// The popup's size when it first opens, and the least it shrinks to (the
/// editor's pages are laid out for a large window).
const DEFAULT_SIZE: egui::Vec2 = vec2(1280.0, 800.0);
const MIN_SIZE: egui::Vec2 = vec2(900.0, 560.0);

/// Builds the editor (the app's: on the daemon; the tests': on a saved
/// kit, no DN2).
pub type Build = fn(egui::Context, Host) -> App;

/// What Fades gives the editor: its strips and page and its undo history,
/// kept while it is closed. No meters (the deck's viewer shows the box's
/// sound) and no mix of its own (the deck's channel is the box's level).
struct FadesSide {
    kept: Arc<Mutex<Kept>>,
    past: Arc<Mutex<Past>>,
}

impl EmbedSide for FadesSide {
    fn kept(&self) -> Kept {
        *self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn keep(&self, k: Kept) {
        *self.kept.lock().unwrap_or_else(PoisonError::into_inner) = k;
    }

    fn past(&self) -> Arc<Mutex<Past>> {
        Arc::clone(&self.past)
    }
}

/// The editor of the DN2 deck, open or not.
pub struct Editor {
    /// The deck and the box it was opened for.
    target: Option<(usize, BoxId)>,
    /// Its popup shows.
    open: bool,
    app: Option<App>,
    kept: Arc<Mutex<Kept>>,
    past: Arc<Mutex<Past>>,
    /// The editor's own windows seen drawn, while they show.
    windows: Vec<LayerId>,
    build: Build,
}

impl std::fmt::Debug for Editor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Editor")
            .field("target", &self.target)
            .field("open", &self.open)
            .field("built", &self.app.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for Editor {
    fn default() -> Self {
        Self::new(live)
    }
}

/// The app's editor: a client of the daemon Fades runs, with the Wishes
/// app's saved options (read only: its look, as the User set it there;
/// the embedded editor never writes them).
fn live(ctx: egui::Context, host: Host) -> App {
    let dir = super::dn2d_link::host_config(dn2d::StreamOptions::default()).dir;
    dn2ui::link::set_dn2d(dir, None);
    App::new(ctx, dn2ui::app::load_settings(), host)
}

impl Editor {
    pub fn new(build: Build) -> Self {
        Self {
            target: None,
            open: false,
            app: None,
            kept: Arc::default(),
            past: Arc::default(),
            windows: Vec::new(),
            build,
        }
    }

    /// Opens the popup for deck `deck`'s box `id`: the editor it had when
    /// it is the same box, else a new one.
    pub fn open(&mut self, deck: usize, id: BoxId) {
        let same = self
            .target
            .as_ref()
            .is_some_and(|(d, made_for)| *d == deck && made_for.matches(&id));
        if !same {
            *self = Self::new(self.build);
        }
        self.target = Some((deck, id));
        self.open = true;
    }

    /// Follows the deck: `look_of(deck)` is the deck's look while it is a
    /// DN2 deck.
    pub fn follow(&mut self, look_of: impl Fn(usize) -> Option<Look>) {
        let Some((deck, made_for)) = &self.target else {
            return;
        };
        match editor_rules::next(made_for, look_of(*deck).as_ref()) {
            Next::Keep => {}
            Next::Rest => self.app = None,
            Next::Drop => *self = Self::new(self.build),
        }
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The editor exists (opened, and its box's sound came in since).
    #[cfg(test)]
    pub fn is_built(&self) -> bool {
        self.app.is_some()
    }

    /// How many of the editor's own windows show.
    #[cfg(test)]
    pub fn windows(&self) -> usize {
        self.windows.len()
    }

    /// The deck the editor is for.
    pub fn deck(&self) -> Option<usize> {
        self.target.as_ref().map(|(d, _)| *d)
    }

    /// The popup, when open; `ready` says the box's sound comes in (the
    /// editor is built then).
    pub fn show(&mut self, ctx: &egui::Context, ready: bool) {
        if !self.open {
            self.windows.clear();
            editor_rules::set_layers(ctx, Vec::new());
            return;
        }
        if ready && self.app.is_none() {
            let side = FadesSide {
                kept: Arc::clone(&self.kept),
                past: Arc::clone(&self.past),
            };
            self.app = Some((self.build)(ctx.clone(), Host::Embedded(Box::new(side))));
        }
        // An editor's window takes Esc first: the popup closes at the next.
        let windows_open = !self.windows.is_empty();
        let mut layer = None;
        let shown = Popup::new("dn2-editor", "Editor")
            .size(Size::Large {
                default: DEFAULT_SIZE,
                min: MIN_SIZE,
            })
            .escape(!windows_open)
            .show(ctx, |ui| {
                layer = Some(ui.layer_id());
                match &mut self.app {
                    Some(app) => draw(ui, app, &mut self.windows),
                    None => popup::hint(ui, "The editor opens once the box's sound comes in."),
                }
            });
        if shown.answer.is_some() {
            self.open = false;
        }
        let Some(layer) = layer else {
            editor_rules::set_layers(ctx, Vec::new());
            return;
        };
        for &window in &self.windows {
            ctx.set_sublayer(layer, window);
        }
        let mut layers = vec![layer];
        layers.extend(&self.windows);
        editor_rules::set_layers(ctx, layers);
    }
}

/// One frame of the editor in the popup's body; `windows` learns the
/// editor's own windows (the window layers that first show during it) and
/// forgets those no longer shown.
fn draw(ui: &mut egui::Ui, app: &mut App, windows: &mut Vec<LayerId>) {
    let ctx = ui.ctx().clone();
    let before = shown_windows(&ctx);
    app.ui(ui);
    let own = ui.layer_id();
    for window in shown_windows(&ctx).difference(&before) {
        if *window != own && !windows.contains(window) {
            windows.push(*window);
        }
    }
    ctx.memory(|m| windows.retain(|w| m.areas().is_visible(w)));
}

/// The window layers shown last frame or so far this frame.
fn shown_windows(ctx: &egui::Context) -> HashSet<LayerId> {
    ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == Order::Middle)
            .collect()
    })
}

/// The tests' editor: the whole editor on a saved kit, with no DN2, no USB
/// and no MIDI.
#[cfg(test)]
pub fn offline(ctx: egui::Context, host: Host) -> App {
    const KIT: &[u8] = include_bytes!("../../../../vendor/dn2-wishes/app/testdata/kit_probe.raw");
    let kit = obclient::Kit::parse(KIT).expect("the saved kit");
    App::offline(ctx, kit, dn2ui::settings::Settings::default(), host)
}
