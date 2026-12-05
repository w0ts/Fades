use fades_engine::{DECKS, FX_UNITS};

use crate::App;
use crate::layouts::{DeckSetup, ScreenLayout};
use crate::status::DeckType;

impl App {
    pub(crate) fn deck_setup(&self) -> DeckSetup {
        DeckSetup {
            deck_types: std::array::from_fn(|d| {
                DeckType::of(self.deck_kind(d), self.decks[d].live)
            }),
            sample_sets: std::array::from_fn(|d| {
                self.decks[d].sample_deck.as_ref().and_then(|v| v.set_id)
            }),
            effects: self.fx.effects(),
        }
    }

    pub(crate) fn active_layout(&self) -> Option<usize> {
        crate::layouts::active(
            &self.settings.layouts,
            &ScreenLayout::of(&self.with_real_deck_sizes(self.settings.clone())),
            &self.deck_setup(),
        )
    }

    /// The browser over the whole window (`on`) or back under the decks.
    /// With the setting, the decks stay as Micro decks above it, and get
    /// their own sizes back after.
    pub(crate) fn show_browser_maximized(&mut self, on: bool) {
        self.browser_maximized = on;
        if let Some(sizes) = self.sizes_before_browser.take() {
            self.settings.deck_sizes = sizes;
            self.restore_deck_layouts();
        }
        if on && self.settings.micro_decks_with_browser {
            self.sizes_before_browser = Some(self.settings.deck_sizes);
            self.settings.deck_sizes = [crate::deck_view::DeckSize::Micro; DECKS];
            self.restore_deck_layouts();
        }
    }

    /// Whether the decks are hidden behind the maximized browser.
    pub(crate) fn decks_hidden(&self) -> bool {
        self.browser_maximized && self.sizes_before_browser.is_none()
    }

    /// `s` with the decks' own sizes, not the Micro ones shown while the
    /// browser is maximized: what is saved and compared with the layouts.
    pub(crate) fn with_real_deck_sizes(
        &self,
        mut s: crate::prefs::Settings,
    ) -> crate::prefs::Settings {
        if let Some(sizes) = self.sizes_before_browser {
            s.deck_sizes = sizes;
        }
        s
    }

    /// The next saved layout (the Layout Next action, Tab).
    pub(crate) fn next_layout(&mut self) {
        let count = self.settings.layouts.len();
        if let Some(i) = crate::layouts::next(self.active_layout(), count) {
            self.apply_layout(i);
        }
    }

    pub(crate) fn apply_layout(&mut self, index: usize) {
        let Some(saved) = self.settings.layouts.get(index).cloned() else {
            return;
        };
        // A layout shows its own decks: the browser leaves the full window.
        self.show_browser_maximized(false);
        saved.layout.apply_to(&mut self.settings);
        self.restore_deck_layouts();
        let mut out = Vec::new();
        for u in 0..FX_UNITS {
            self.fx.set_kit(u, &saved.layout.fx_kits[u], &mut out);
            self.fx.set_mode(u, saved.layout.fx_modes[u], &mut out);
            self.fx.set_routing(u, saved.layout.fx_routing[u], &mut out);
        }
        self.fx.set_effects(&saved.setup.effects, &mut out);
        self.outbox.extend(out);
        let state = self.engine_state();
        for d in 0..DECKS {
            let wanted = saved.setup.deck_types[d];
            if DeckType::of(self.deck_kind(d), self.decks[d].live) != wanted {
                self.set_deck_type(d, wanted, &state);
            }
            let loaded = self.decks[d].sample_deck.as_ref().and_then(|v| v.set_id);
            if let Some(id) =
                crate::layouts::set_to_load(wanted, saved.setup.sample_sets[d], loaded)
            {
                self.load_sample_set(d, id);
            }
        }
        self.settings.status = self.current_status(&state);
    }
}
