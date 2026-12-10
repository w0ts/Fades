//! Where the deck is, told by the audio thread to the reader through
//! atomics (a few stores a callback, no lock).

use std::sync::atomic::{AtomicU64, Ordering};

use super::wanted::Want;
use crate::HOTCUES;

/// A place, or none (NaN).
#[derive(Debug)]
struct Place(AtomicU64);

impl Place {
    fn none() -> Self {
        Self(AtomicU64::new(f64::NAN.to_bits()))
    }

    fn set(&self, at: Option<f64>) {
        let v = at.filter(|v| v.is_finite()).unwrap_or(f64::NAN);
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }

    fn get(&self) -> Option<f64> {
        Some(f64::from_bits(self.0.load(Ordering::Relaxed))).filter(|v| v.is_finite())
    }
}

#[derive(Debug)]
pub(crate) struct Hints {
    position: Place,
    tempo: Place,
    loop_start: Place,
    loop_end: Place,
    cue: Place,
    pending: Place,
    hotcues: [Place; HOTCUES],
}

impl Default for Hints {
    fn default() -> Self {
        Self {
            position: Place::none(),
            tempo: Place::none(),
            loop_start: Place::none(),
            loop_end: Place::none(),
            cue: Place::none(),
            pending: Place::none(),
            hotcues: std::array::from_fn(|_| Place::none()),
        }
    }
}

impl Hints {
    /// Written by the audio thread: plain stores.
    pub(crate) fn store(&self, want: &Want) {
        self.position.set(Some(want.position));
        self.tempo.set(Some(want.tempo));
        self.loop_start.set(want.looping.map(|l| l.0));
        self.loop_end.set(want.looping.map(|l| l.1));
        self.cue.set(want.cue);
        self.pending.set(want.pending);
        for (h, at) in self.hotcues.iter().zip(want.hotcues) {
            h.set(at);
        }
    }

    /// Read by the reader; a deck that has not said anything yet is at the
    /// start, playing forwards.
    pub(crate) fn load(&self) -> Want {
        Want {
            position: self.position.get().unwrap_or(0.0),
            tempo: self.tempo.get().unwrap_or(1.0),
            looping: self.loop_start.get().zip(self.loop_end.get()),
            cue: self.cue.get(),
            hotcues: std::array::from_fn(|i| self.hotcues[i].get()),
            pending: self.pending.get(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_deck_says_is_what_the_reader_reads() {
        let hints = Hints::default();
        assert_eq!(
            hints.load(),
            Want {
                tempo: 1.0,
                ..Want::default()
            }
        );
        let mut hotcues = [None; HOTCUES];
        hotcues[2] = Some(400.0);
        let want = Want {
            position: 1_234.5,
            tempo: -0.75,
            looping: Some((100.0, 200.0)),
            cue: Some(5.0),
            hotcues,
            pending: Some(f64::INFINITY),
        };
        hints.store(&want);
        assert_eq!(
            hints.load(),
            Want {
                pending: None,
                ..want
            },
            "a place that is not finite is none"
        );
    }
}
