//! The app's side of the watches (`crate::watchdog`): dropouts and slow
//! frames go to the log with what the app was doing.

use std::time::Instant;

use eframe::egui;
use fades_engine::{DECKS, EngineState};

use crate::App;
use crate::watchdog::{Phase, dropout_line};

/// The UI frame's name in the Diagnose recorder's events.
const UI_FRAME: &str = "ui frame";

impl App {
    /// A frame starts: a long gap since the last one is logged.
    pub(crate) fn watchdog_begin(&mut self) {
        crate::spikes::events::begin(UI_FRAME);
        let now = Instant::now();
        self.watchdog.frame.begin(now);
        if let Some(gap) = self.watchdog.gap.begin(now) {
            log::warn!("{gap}; library shows {}", self.browser.page_label());
        }
    }

    /// The frame moves on to `phase` (for the slow-frame and stall lines).
    pub(crate) fn watchdog_phase(&mut self, phase: Phase) {
        self.watchdog.frame.enter(phase, Instant::now());
    }

    /// Logs the dropouts the engine counted since the last frame.
    pub(crate) fn watchdog_audio(&mut self, state: &EngineState) {
        let Ok(engine) = &mut self.engine else {
            return;
        };
        // The automatic Performance test records too, the saved switch
        // left as it is.
        let diagnose = self.settings.diagnose || self.device_test.auto.diagnose();
        let ring = diagnose.then(|| engine.controller().callback_ring());
        self.spikes.follow(diagnose, ring);
        let stats = engine.controller().stats();
        if let Some(line) =
            self.watchdog
                .stalls
                .observe(stats.stalls, stats.last_stall, Instant::now())
        {
            log::warn!("{line}");
        }
        let hist = engine.controller().stats_reader().histogram();
        let load_permille = self.watchdog.load.observe(Instant::now(), &hist);
        self.browser.stem_jobs().set_audio(crate::stem_jobs::Audio {
            playing: state.decks.iter().any(|d| d.playing),
            decks_playing: state.decks.iter().filter(|d| d.playing).count(),
            keylock: state.decks.iter().any(|d| d.playing && d.keylock),
            dropouts: stats.xruns + stats.overruns,
            load_permille,
        });
        let Some(dropouts) =
            self.watchdog
                .audio
                .observe(stats.xruns, stats.overruns, Instant::now())
        else {
            return;
        };
        let playing: [bool; DECKS] = std::array::from_fn(|d| state.decks[d].playing);
        let buffer = engine.info().buffer_frames;
        log::warn!("{}", dropout_line(dropouts, &stats, buffer, &playing));
    }

    /// Ends the frame's watch; a slow frame is logged with the page shown.
    /// `wants_next`: the frame asked for the next soon (decks playing, at
    /// the pace `repaint::planned` says), so a wait past it is a hitch,
    /// unless the window is hidden.
    pub(crate) fn watchdog_end(&mut self, ctx: &egui::Context, wants_next: bool) {
        crate::spikes::events::end(UI_FRAME);
        let now = Instant::now();
        let shown = ctx.input(|i| {
            let viewport = i.viewport();
            viewport.minimized != Some(true) && viewport.occluded != Some(true)
        });
        let planned = crate::repaint::planned(ctx);
        self.watchdog
            .gap
            .end(now, (wants_next && shown).then_some(planned));
        let Some(slow) = self.watchdog.frame.end(now) else {
            return;
        };
        let prefs = if self.prefs.open {
            ", preferences open"
        } else {
            ""
        };
        log::warn!("{slow}; library shows {}{prefs}", self.browser.page_label());
    }
}
