//! The app's side of decks that play from flash (`streaming`): what each
//! deck's loads decide with, and whether live stems stream.

use std::path::PathBuf;

use fades_engine::{DECKS, Track};

use crate::App;
use crate::features::Feature;
use crate::streaming::{self, Setup};

impl App {
    /// What decides deck `deck`'s loads; `None` when decks never stream
    /// (the tests that do not ask for it).
    pub(super) fn stream_setup(&self, deck: usize) -> Option<Setup> {
        let base = self.streaming.as_ref()?;
        let live_stems_on =
            self.settings.realtime_stems && self.settings.features.on(Feature::Stems);
        Some(Setup {
            live_stems: self.live_stems_may_start(deck),
            separator_to_load: live_stems_on && !crate::stem_jobs::separator_loaded(),
            ..base.clone()
        })
    }

    /// Whether live stems can start on `deck` once a plain track is whole:
    /// its mix then stays in memory, the separator reads all of it.
    fn live_stems_may_start(&self, deck: usize) -> bool {
        self.settings.realtime_stems
            && self.settings.features.on(Feature::Stems)
            && self.device_test.effective().stems_on(deck)
            && self.browser.stem_jobs().has_model()
            && fades_separate::supported()
    }

    /// The raw file live stems of `mix` on `deck` go to when they stream
    /// (memory is short, or `FADES_STREAM_DECKS=1`); `None`: they stay in
    /// memory.
    pub(super) fn live_stems_file(&self, deck: usize, mix: &Track) -> Option<PathBuf> {
        let base = self.streaming.as_ref()?;
        let coming = self.live_stems_to_come(deck);
        let stream = streaming::live_stems_stream(
            base.forced,
            crate::memory::limited(),
            crate::memory::available().map(|a| a.saturating_sub(coming)),
            mix.frames(),
            !crate::stem_jobs::separator_loaded(),
        );
        if stream {
            streaming::live_stems_path(&base.dir)
        } else {
            None
        }
    }

    /// Bytes the live stems of decks other than `deck` still add in memory.
    fn live_stems_to_come(&self, deck: usize) -> u64 {
        let jobs = self.browser.stem_jobs();
        (0..DECKS)
            .filter(|&d| d != deck)
            .filter_map(|d| jobs.live_growing(d))
            .filter(|g| g.streams().is_none())
            .map(|g| {
                let ready = g.ready_blocks() * fades_engine::STEM_BLOCK;
                streaming::stems_to_come(g.mix().frames(), ready)
            })
            .sum()
    }
}
