//! Where a press of a cue control takes the deck, in the track's own time.
//!
//! A hotcue pad, the CUE button and CUP act on the cues the deck holds at
//! that moment: the same press on a deck holding other cues lands somewhere
//! else. A set recording keeps what the press did instead ([`CueLanding`],
//! read by [`Deck::landing`] just before the press is carried out), and its
//! playback carries that out ([`Command::Landed`]): it lands at the same
//! place whatever cues the deck holds then.

use crate::{Command, CueKind, Deck, HOTCUES, Hotcue, Transport};

/// What was pressed, and what the press did with the deck's cues. The
/// slot is only shown (the pad lit); it is never looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueMove {
    /// The pad held a point: the deck jumped to it (a loop cue also set
    /// its loop).
    HotcueJump(usize),
    /// The pad was empty: it took the point.
    HotcueSet(usize),
    CueDown,
    CueUp,
    CupDown,
    CupUp,
}

/// A cue press as it landed: the point it jumped to, set or acted on, in
/// frames of the track at the track's own rate (exact: `frame / rate` is
/// the track's seconds).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CueLanding {
    pub what: CueMove,
    pub frame: f64,
    pub rate: u32,
    pub kind: CueKind,
    /// A loop cue's length, in the same frames.
    pub loop_frames: Option<f64>,
}

impl CueLanding {
    /// The point in the track's seconds.
    pub fn seconds(&self) -> f64 {
        self.frame / f64::from(self.rate.max(1))
    }
}

impl Deck {
    /// What `command` would do with the deck's cues if carried out now,
    /// in absolute terms; `None` for a command that is not a cue press, or
    /// one that does nothing (no track, a slot out of range).
    pub fn landing(&self, command: &Command) -> Option<CueLanding> {
        let track = self.track.as_ref()?;
        let cue = |what| (what, self.cue, CueKind::Cue, None);
        let (what, frame, kind, loop_frames) = match *command {
            Command::Hotcue(slot) if slot < HOTCUES => {
                if let Some(h) = self.hotcues[slot] {
                    (CueMove::HotcueJump(slot), h.position, h.kind, h.loop_len)
                } else {
                    let h = self.new_hotcue();
                    (CueMove::HotcueSet(slot), h.position, h.kind, h.loop_len)
                }
            }
            Command::CueDown => (CueMove::CueDown, self.cue_after_down(), CueKind::Cue, None),
            Command::CueUp => cue(CueMove::CueUp),
            Command::CupDown => cue(CueMove::CupDown),
            Command::CupUp => cue(CueMove::CupUp),
            _ => return None,
        };
        Some(CueLanding {
            what,
            frame,
            rate: track.sample_rate(),
            kind,
            loop_frames,
        })
    }

    /// Carries out a press as it landed when recorded.
    pub(crate) fn land(&mut self, landing: CueLanding) {
        let rate = self
            .track
            .as_ref()
            .map_or(self.output_rate, crate::Material::sample_rate);
        // The same track at another rate: the same time in it.
        let frames = |f: f64| {
            if landing.rate == rate || landing.rate == 0 {
                f
            } else {
                f / f64::from(landing.rate) * f64::from(rate)
            }
        };
        let at = frames(landing.frame);
        let point = Hotcue {
            position: at,
            kind: landing.kind,
            loop_len: landing.loop_frames.map(frames),
        };
        match landing.what {
            CueMove::HotcueJump(_) => {
                self.jump_to_cue(point);
                self.leave_freeze_if_outside();
            }
            CueMove::HotcueSet(slot) => {
                if let Some(h) = self.hotcues.get_mut(slot) {
                    *h = Some(point);
                }
                self.leave_freeze_if_outside();
            }
            CueMove::CueDown => self.cue_down_at(at),
            CueMove::CueUp => {
                self.cue = at;
                if self.target_transport() == Transport::CuePreview {
                    self.stop_at(Some(at));
                }
            }
            CueMove::CupDown => {
                self.cue = at;
                self.stop_at(Some(at));
            }
            CueMove::CupUp => {
                self.cue = at;
                self.play();
            }
        }
    }
}
