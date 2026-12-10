use fades_engine::{DECKS, FX_UNITS};

use crate::App;
use crate::layouts::{DeckSetup, ScreenLayout, UnitEffects};
use crate::status::DeckType;

impl App {
    /// Deck `d`'s type: a track deck whose timecode is on is a DVS deck,
    /// while the DVS feature is on (switched off, it is a track deck, and
    /// its DVS settings wait for the feature to come back).
    pub(crate) fn deck_type(&self, d: usize) -> DeckType {
        // The track editor's deck (past the four) has no timecode settings.
        let dvs = self.settings.timecode.decks.get(d).is_some_and(|t| t.on)
            && self
                .settings
                .features
                .on(crate::features::Feature::Timecode);
        DeckType::of(self.deck_kind(d), self.decks[d].live).with_timecode(dvs)
    }

    pub(crate) fn deck_setup(&self) -> DeckSetup {
        DeckSetup {
            sample_sets: std::array::from_fn(|d| {
                self.decks[d].sample_deck.as_ref().and_then(|v| v.set_id)
            }),
            effects: Some(self.fx.effects()),
        }
    }

    fn screen_layout(&self) -> ScreenLayout {
        ScreenLayout::of(&self.with_real_deck_sizes(self.settings.clone()))
    }

    /// The saved layout the picker shows; none: an unsaved layout.
    pub(crate) fn active_layout(&self) -> Option<usize> {
        crate::layouts::shown(
            &self.settings.layouts,
            &self.screen_layout(),
            &self.deck_setup(),
            self.settings.loaded_layout.as_ref(),
        )
    }

    /// The name in the layout picker.
    pub(crate) fn layout_name_shown(&self) -> String {
        self.active_layout().map_or_else(
            || crate::i18n::tr("Unsaved layout").to_owned(),
            |i| self.settings.layouts[i].name.clone(),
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

    /// The next saved layout in the picker's order (the Layout Next
    /// action, Tab).
    pub(crate) fn next_layout(&mut self) {
        let last = self
            .settings
            .loaded_layout
            .as_ref()
            .map(|l| l.name.as_str());
        if let Some(i) =
            crate::layouts::next_layout(&self.settings.layouts, self.active_layout(), last)
        {
            self.switch_layout(i);
        }
    }

    /// With auto save on, the layout on screen takes a change as soon as
    /// the screen differs from it, every frame: nothing waits for a switch.
    pub(crate) fn auto_save_layout_changes(&mut self) {
        if !self.settings.auto_save_layouts {
            return;
        }
        let (screen, setup) = (self.screen_layout(), self.deck_setup());
        let Some(loaded) = self.settings.loaded_layout.as_ref() else {
            return;
        };
        if loaded.screen == screen && loaded.setup == setup {
            return;
        }
        let name = loaded.name.clone();
        if crate::layouts::update(
            &mut self.settings.layouts,
            &name,
            screen.clone(),
            setup.clone(),
        ) {
            self.settings.loaded_layout = Some(crate::layouts::Loaded {
                name,
                screen,
                setup,
            });
        }
    }

    /// Loads saved layout `index` (the picker, Tab, the Load button); with
    /// the setting, the layout left first takes the screen's changes.
    pub(crate) fn switch_layout(&mut self, index: usize) {
        let Some(to) = self.settings.layouts.get(index).map(|l| l.name.clone()) else {
            return;
        };
        let (screen, setup) = (self.screen_layout(), self.deck_setup());
        let changed = self
            .settings
            .loaded_layout
            .as_ref()
            .is_some_and(|l| l.screen != screen || l.setup != setup);
        if let Some(left) = crate::layouts::save_before_switch(
            self.settings.auto_save_layouts,
            self.settings.loaded_layout.as_ref(),
            changed,
            &to,
        ) {
            crate::layouts::update(&mut self.settings.layouts, left, screen, setup);
        }
        self.apply_layout(index);
    }

    pub(crate) fn apply_layout(&mut self, index: usize) {
        let Some(saved) = self.settings.layouts.get(index).cloned() else {
            return;
        };
        // A layout shows its own decks: the browser leaves the full window.
        self.show_browser_maximized(false);
        saved.layout.apply_to(&mut self.settings);
        self.restore_deck_layouts();
        self.apply_fx_units(&saved.layout, saved.setup.effects.as_ref());
        let state = self.engine_state();
        for d in 0..DECKS {
            // The deck's type stays as it is: it is not part of a layout.
            let loaded = self.decks[d].sample_deck.as_ref().and_then(|v| v.set_id);
            if let Some(id) =
                crate::layouts::set_to_load(self.deck_type(d), saved.setup.sample_sets[d], loaded)
            {
                self.load_sample_set(d, id);
            }
        }
        self.settings.status = self.current_status(&state);
        // The screen as the frames will compare it from now on.
        self.sync_fx_settings();
        self.settings.loaded_layout = Some(crate::layouts::Loaded {
            name: saved.name,
            screen: self.screen_layout(),
            setup: self.deck_setup(),
        });
    }

    /// The FX units take what `layout` and `effects` hold of them (kits,
    /// routing, effects; never the modes, which stay as the User set them);
    /// what a layout saved before it held the units leaves out stays as it is.
    fn apply_fx_units(&mut self, layout: &ScreenLayout, effects: Option<&UnitEffects>) {
        let mut out = Vec::new();
        for u in 0..FX_UNITS {
            if let Some(kits) = &layout.fx_kits {
                self.fx.set_kit(u, &kits[u], &mut out);
            }
            if let Some(routing) = layout.fx_routing {
                self.fx.set_routing(u, routing[u], &mut out);
            }
        }
        if let Some(effects) = effects {
            self.fx.set_effects(effects, &mut out);
        }
        self.outbox.extend(out);
    }
}
