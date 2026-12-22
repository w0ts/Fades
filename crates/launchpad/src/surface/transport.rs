//! Start / stop (scene 5) and the host's clock.
//!
//! A press is one act: `Dn2Transport` (vel `TR_PLAY` / `TR_STOP`) while
//! the Digitone leads (no tempo peers, it has TRANSPORT): the host's own
//! transport is not touched. Else `Transport`: the host starts its
//! transport when it is stopped and stops it when it plays, as its own
//! play button does. The host tells the surface what its transport does
//! (`set_transport`) and where its beat is (`set_beat`).

use super::Surface;
use crate::act::{Act, ActKind};
use crate::live::types::TR_PLAY;

impl Surface {
    pub(super) fn start_stop(&mut self, out: &mut Vec<Act>) {
        if let Some(op) = self.tr.press(self.is_live(), self.now_ms) {
            self.say(if op == TR_PLAY { "START" } else { "STOP" });
            let mut a = Act::new(ActKind::Dn2Transport, 0, 0);
            a.vel = op;
            out.push(a);
            return;
        }
        self.say(if self.transport { "STOP" } else { "START" });
        out.push(Act::new(ActKind::Transport, self.notes.track, 0));
    }

    fn refresh_clock(&mut self) {
        self.step
            .set_clock(self.transport && self.beat_ok, self.tick16);
    }

    /// The host's transport plays or not (call on every pass): the start /
    /// stop light, and the step modes' playhead.
    pub fn set_transport(&mut self, playing: bool) {
        self.transport = playing;
        self.tr.set_host(playing, self.now_ms);
        self.refresh_clock();
    }

    /// The host's beat: `known`, and the sixteenths since its start.
    pub fn set_beat(&mut self, known: bool, tick16: u32) {
        self.beat_ok = known;
        self.tick16 = tick16;
        self.refresh_clock();
    }

    /// A MIDI real-time byte from the Digitone (its own clock).
    pub fn on_dn2_rt(&mut self, byte: u8) {
        self.step.on_rt(byte, self.now_ms);
    }

    /// The host just sent a MIDI Stop: `true` when a TRANSPORT STOP is to
    /// follow so the Digitone ends stopped, not paused.
    pub fn stop_follows(&self) -> bool {
        self.tr.stop_follows(self.is_live())
    }
}
