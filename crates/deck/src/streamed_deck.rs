//! What a deck does differently when it plays from a raw file
//! (`Material::Streamed`, or stems separating to flash): it tells the
//! reader where it is, never lets the reader reuse a slot while it reads,
//! and waits for a place to be read before it plays there.

use std::sync::Arc;

use crate::streamed::{Streamed, Want};
use crate::{Deck, Material, Pending};

/// How long (seconds of the track) a jump waits for its place to be read
/// before it goes through anyway (it then holds, or plays silence).
const LONGEST_WAIT_S: f64 = 0.5;

impl Deck {
    /// Before the deck reads its material (a render, a command): a raw
    /// file's reader must not reuse a slot until `close_reading`.
    pub(crate) fn open_reading(&self) -> Option<Arc<Streamed>> {
        let streamed = self.track.as_ref()?.streams()?;
        streamed.enter();
        Some(Arc::clone(streamed))
    }

    /// After it: tells the reader where the deck is now, when it still
    /// plays that material. The material handed back by a command is still
    /// held by the caller, so this never lets the last of one go.
    pub(crate) fn close_reading(&self, reading: Option<Arc<Streamed>>) {
        let Some(streamed) = reading else {
            return;
        };
        let current = self
            .track
            .as_ref()
            .and_then(Material::streams)
            .is_some_and(|s| Arc::ptr_eq(s, &streamed));
        streamed.leave(current.then(|| self.want()).as_ref());
    }

    /// Where the deck is and may go, for a raw file's reader.
    fn want(&self) -> Want {
        let looping = self
            .looping
            .filter(|l| l.active)
            .and_then(|l| l.end.map(|end| (l.start, end)));
        let tempo = match self.scratch {
            Some(_) => self.scratch_speed / self.rate_ratio(),
            None if self.reverse => -self.tempo,
            None => self.tempo,
        };
        Want {
            position: self.position,
            tempo,
            looping,
            cue: Some(self.cue),
            hotcues: self.hotcues.map(|h| h.map(|h| h.position)),
            pending: self.pending.and_then(|p| p.jump_to),
        }
    }

    /// Whether a streamed deck holds still this chunk: it is not at full
    /// level (it starts, or fades in after landing) and its place is not
    /// read yet. At full level a block missing plays silence (a miss), so
    /// the deck keeps its time.
    pub(crate) fn holds_for_block(&self, streamed: &Streamed, n: usize) -> bool {
        let holds = self.gain < 1.0 && !self.read_around(streamed, self.position, n);
        if holds {
            streamed.note_hold();
        }
        holds
    }

    /// A jump whose place is not read yet waits (the deck plays on where it
    /// is, and lands later as far on as it played meanwhile, so it keeps its
    /// time): taken out of the way for this chunk, put back by
    /// `restore_jump`. At most `LONGEST_WAIT_S`.
    pub(crate) fn defer_jump(&mut self, material: &Material, n: usize) -> Option<Pending> {
        let Material::Streamed(streamed) = material else {
            return None;
        };
        let pending = self.pending?;
        let to = pending.jump_to?;
        let waited = (self.position - pending.issued_at).abs();
        if waited > LONGEST_WAIT_S * self.source_rate() || self.read_around(streamed, to, n) {
            return None;
        }
        streamed.note_hold();
        self.pending.take()
    }

    /// Puts back a jump `defer_jump` held, unless the chunk settled it.
    pub(crate) fn restore_jump(&mut self, deferred: Option<Pending>) {
        if deferred.is_some() && self.pending.is_none() {
            self.pending = deferred;
        }
    }

    /// Whether what the next chunk reads around `at` is in the pool.
    fn read_around(&self, streamed: &Streamed, at: f64, n: usize) -> bool {
        let margin = self.share_margin(n);
        streamed.resident_between(at - margin, at + margin)
    }
}
