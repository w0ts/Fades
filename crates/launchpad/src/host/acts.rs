//! What an act of the surface asks: always a live-control request (never
//! a MIDI channel), or the host's deck for start / stop. A request that
//! cannot be made (live control is not on) is dropped: the Digitone ends
//! the notes of a lapsed lease itself.

use super::{Host, Session};
use crate::act::{Act, ActKind};
use crate::live::StepEdit;
use crate::live::types::{CHAIN_SET, LENGTH_ALL, MixParam, PlayOp, StepOp, TR_PLAY, TR_STOP};

/// A step or a loop write is read back this long after it (once).
pub const STEP_AFTER_WRITE_MS: u32 = 60;
/// The track's own default note, in a PLAY OFF.
const DEFAULT_NOTE: u8 = 255;
/// A chord op's own velocity and length (the track's).
const OWN: u8 = 255;

fn step_op(op: u8) -> Option<StepOp> {
    Some(match op {
        0 => StepOp::Clear,
        1 => StepOp::Trig,
        2 => StepOp::Note,
        3 => StepOp::Add,
        4 => StepOp::Remove,
        _ => return None,
    })
}

fn mix_param(op: u8) -> Option<MixParam> {
    Some(match op {
        0 => MixParam::Vol,
        1 => MixParam::Pan,
        2 => MixParam::Del,
        3 => MixParam::Rev,
        4 => MixParam::Chr,
        5 => MixParam::Level,
        _ => return None,
    })
}

/// A 16-bit mask carried as note (low) and step (high).
fn mask(a: Act) -> u16 {
    u16::from(a.note) | u16::from(a.step) << 8
}

impl Host {
    pub(super) fn act(&mut self, a: Act, now_ms: u32) {
        let msg = match a.kind {
            ActKind::NoteOn | ActKind::NoteOff | ActKind::TrackOn | ActKind::TrackOff => {
                self.act_play(a, now_ms)
            }
            ActKind::Select => self.live.track(now_ms, a.track),
            ActKind::Step | ActKind::StepMute | ActKind::Grid | ActKind::Loop => {
                self.act_step(a, now_ms)
            }
            ActKind::Scale => self.live.scale_set(now_ms, a.note, a.vel),
            ActKind::Mix => {
                mix_param(a.op).and_then(|p| self.live.mixer_set(now_ms, a.track, p, a.vel))
            }
            ActKind::Mute => self.live.mute_set(now_ms, a.op, mask(a)),
            ActKind::Cue => self.live.cue_set(now_ms, a.vel, mask(a)),
            ActKind::Record => self.live.record(now_ms, u8::from(a.vel != 0)),
            ActKind::Erase => {
                let tracks = if a.vel != 0 {
                    1u16 << (a.track & 15)
                } else {
                    0
                };
                self.live.erase(now_ms, tracks)
            }
            ActKind::Pattern => self.live.pattern(now_ms, a.note, a.vel),
            ActKind::Chain => {
                if a.vel == CHAIN_SET {
                    self.live.chain_set(now_ms, self.surface.chain_list())
                } else {
                    self.live.chain_clear(now_ms)
                }
            }
            ActKind::Transport => {
                self.session = Some(Session::Toggle);
                None
            }
            ActKind::Dn2Transport => {
                // the host's deck, never the Digitone's own TRANSPORT
                match a.vel {
                    TR_PLAY => self.session = Some(Session::Start),
                    TR_STOP => self.session = Some(Session::Stop),
                    _ => {}
                }
                None
            }
            ActKind::None => None,
        };
        self.send(msg);
    }

    /// The pads: notes, the track's default note.
    fn act_play(&mut self, a: Act, now_ms: u32) -> Option<Vec<u8>> {
        let (op, note, vel) = match a.kind {
            ActKind::NoteOn => (PlayOp::On, a.note, a.vel),
            ActKind::NoteOff => (PlayOp::Off, a.note, 0),
            ActKind::TrackOn => (PlayOp::Default, 0, 0),
            _ => (PlayOp::Off, DEFAULT_NOTE, 0),
        };
        self.live.play(now_ms, a.track, op, note, vel)
    }

    /// The step modes: a trig, its mute, the division, the loop.
    fn act_step(&mut self, a: Act, now_ms: u32) -> Option<Vec<u8>> {
        let msg = match a.kind {
            ActKind::Step => {
                let op = step_op(a.op)?;
                // a chord op's len is the surface's first-write flag, not the wire's
                let len = if matches!(op, StepOp::Add | StepOp::Remove) {
                    OWN
                } else {
                    a.len
                };
                let e = StepEdit::new(a.track, a.step, op, a.note, a.vel, len);
                self.live.step_edit(now_ms, e)
            }
            ActKind::StepMute => self.live.step_mute(now_ms, a.track, a.step, a.op),
            ActKind::Grid => {
                // its answer still shows the old value: read back a little later
                let msg = self.live.grid_set(now_ms, a.track, a.note)?;
                self.pace.grid_at = Some((now_ms.wrapping_add(STEP_AFTER_WRITE_MS), a.track));
                return Some(msg);
            }
            _ => {
                if a.len != 0 {
                    let track = if a.op != 0 { a.track } else { LENGTH_ALL };
                    let grow = self.live.length(now_ms, track, a.len);
                    self.send(grow);
                }
                self.live.loop_steps(now_ms, a.note, a.vel)
            }
        };
        if msg.is_some() {
            self.pace.kick_at = Some(now_ms.wrapping_add(STEP_AFTER_WRITE_MS));
        }
        msg
    }
}
