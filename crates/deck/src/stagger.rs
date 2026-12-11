//! The deck's side of Light keylock's stagger (`fades_stretch::StaggerGroup`):
//! only the stretchers it plays hold a point of the grid, and a layer primed
//! picks its point apart from the other layers it plays beside (one thread
//! renders a deck's layers, so their heavy steps must not meet in one
//! block).

use fades_stretch::{StaggerPoints, StaggerStart, Stretcher};

use crate::{Deck, KeylockEngine, MAX_LAYERS};

impl Deck {
    /// The stagger point each layer's stretcher holds (a measure).
    pub fn stagger_points(&self) -> [Option<u32>; MAX_LAYERS] {
        std::array::from_fn(|l| self.stretchers.get(l).and_then(Stretcher::stagger_point))
    }

    /// The points held by the layers playing (not parked), but `except`
    /// (bit n: layer n).
    pub(crate) fn stagger_beside(&self, except: u8) -> StaggerPoints {
        self.stretchers
            .iter()
            .enumerate()
            .filter(|&(l, _)| except & (1 << l) == 0 && !self.parked[l])
            .filter_map(|(_, s)| s.stagger_point())
            .fold(0, |bits, p| bits | (1 << p))
    }

    /// Light: layer `l`, about to be primed, picks its point afresh beside
    /// the layers playing (it plays too: not parked).
    pub(crate) fn restagger_layer(&mut self, l: usize) {
        if self.engine != KeylockEngine::Light || self.keylock_group.is_none() {
            return;
        }
        let layers = self
            .track
            .as_ref()
            .map_or(1, |m| m.layers().len().min(MAX_LAYERS));
        let together = (0..layers).filter(|&i| !self.parked[i]).count().max(1);
        let beside = self.stagger_beside(1 << l);
        self.stretchers[l].restagger(beside, together as u32);
    }

    /// Light: the layers playing (not parked, of `count`) pick their points
    /// afresh together, about to be primed.
    pub(crate) fn restagger_playing(&mut self, count: usize) {
        self.release_stagger();
        if self.keylock_group.is_none() {
            return;
        }
        let playing = (0..count.min(MAX_LAYERS))
            .filter(|&l| !self.parked[l])
            .fold(0, |bits, l| bits | (1 << l));
        let start = StaggerStart {
            fed_at: None,
            ahead: 0,
            rate: self.tempo,
        };
        Stretcher::restagger_together(&mut self.stretchers, playing, 0, start);
    }

    /// Every layer gives its point back (all primed again, or none heard).
    pub(crate) fn release_stagger(&mut self) {
        for s in &mut self.stretchers {
            s.release_stagger();
        }
    }
}
