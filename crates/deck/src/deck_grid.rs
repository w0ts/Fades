//! The deck's grid: taken from the app, read at the playhead, and let go
//! of without freeing a tempo map on the audio thread.

use crate::{Deck, Grid, GridSummary};

impl Deck {
    /// A new grid (`None`: none). One without a usable tempo is refused.
    /// The grid before goes back through `take_retired_grid`.
    pub(crate) fn set_grid(&mut self, grid: Option<Grid>) {
        let (kept, refused) = match grid {
            Some(g) if !g.is_usable() => (None, Some(g)),
            g => (g, None),
        };
        let old = std::mem::replace(&mut self.grid, kept);
        self.retire_grid(old);
        self.retire_grid(refused);
        self.grid_generation += 1;
        self.grid_hint = 0;
    }

    /// Keeps a tempo map the deck lets go of for its owner to free; a
    /// grid held by value frees nothing and goes at once.
    pub(crate) fn retire_grid(&mut self, grid: Option<Grid>) {
        if let Some(map @ Grid::Map(_)) = grid {
            self.retired_grid = Some(map);
        }
    }

    /// A tempo map the deck no longer uses, to free off the audio thread.
    /// The owner takes it after every command: the deck keeps only the
    /// last one.
    pub fn take_retired_grid(&mut self) -> Option<Grid> {
        self.retired_grid.take()
    }

    /// The grid the deck counts beats with.
    pub fn grid(&self) -> Option<&Grid> {
        self.grid.as_ref()
    }

    /// The tempo at the playhead: 60 over the beat length there.
    pub fn local_bpm(&self) -> Option<f64> {
        let grid = self.grid.as_ref()?;
        let at = self.position / self.source_rate();
        Some(60.0 / grid.period_near(at, self.grid_hint))
    }

    pub(crate) fn grid_summary(&self) -> Option<GridSummary> {
        let grid = self.grid.as_ref()?;
        let at = self.position / self.source_rate();
        Some(GridSummary {
            generation: self.grid_generation,
            local_bpm: 60.0 / grid.period_near(at, self.grid_hint),
            beat: grid.beat_near(at, self.grid_hint),
        })
    }

    /// Finds the playhead's stretch again after a block: the next lookups
    /// start there.
    pub(crate) fn follow_grid(&mut self) {
        if let Some(grid) = &self.grid {
            let at = self.position / self.source_rate();
            self.grid_hint = grid.stretch_near(at, self.grid_hint);
        }
    }
}
