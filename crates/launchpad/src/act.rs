//! What a Launchpad press asks of the Digitone (and of the transport), as
//! data: the host turns each act into a live-control request. Shared by
//! every page; also the notes the Digitone played, kept for the lights.

/// What an act asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActKind {
    #[default]
    None,
    /// track, note, vel (vel 0: the track's own).
    NoteOn,
    /// track, note.
    NoteOff,
    /// A track pad: the track's own default note.
    TrackOn,
    TrackOff,
    /// The Digitone's active track becomes `track`.
    Select,
    /// A step edit: track, step (0..127), op (`StepOp`), note, vel (255:
    /// the track's), len (255: the track's; `len` 1 marks the first write
    /// of a chord hold).
    Step,
    /// Start / stop the host's transport.
    Transport,
    /// A mixer fader: track, op = `MixParam`, vel = the value 0..127.
    Mix,
    /// Mute (op 0): the whole new mask = note | step << 8. Solo (op 1) is
    /// never made: it is dropped from the Digitone's live control.
    Mute,
    /// The Record button: vel 1 arm, 0 off.
    Record,
    /// The Delete button: track, vel 1 on / 0 off.
    Erase,
    /// The scale or the key: note = the scale's index, vel = the root.
    Scale,
    /// A Session page pad: note = the pattern, vel = how.
    Pattern,
    /// Start / stop while the Digitone leads: vel = TRANSPORT's op.
    Dn2Transport,
    /// The chain: vel = `CHAIN_SET` (the list is the core's) or
    /// `CHAIN_CLEAR`.
    Chain,
    /// The loop selector: note = the first step, vel = its length in steps
    /// (0: no loop), len = the clip's new length when it grows (0: none),
    /// op 1 the track's own loop, 0 the pattern's.
    Loop,
    /// Mute held + a step pad: track, step; op 1 muted, 0 on.
    StepMute,
    /// The cue row: the whole new cue mask = note | step << 8, vel = mode.
    Cue,
    /// Scene 3: track, note = the division (0 1/4 .. 3 1/32).
    Grid,
}

/// One act.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Act {
    pub kind: ActKind,
    pub track: u8,
    pub note: u8,
    pub vel: u8,
    pub step: u8,
    pub op: u8,
    pub len: u8,
}

impl Act {
    /// An act with kind, track and note, the rest 0.
    pub fn new(kind: ActKind, track: u8, note: u8) -> Self {
        Self {
            kind,
            track,
            note,
            ..Self::default()
        }
    }
}

/// A pushed note lights its pad this long.
pub const PUSH_LIGHT_MS: u32 = 150;
/// Pushed notes remembered for the lights.
pub const RECENT: usize = 32;

/// A note the Digitone's sequencer played, kept for the lights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Recent {
    pub at_ms: u32,
    pub track: u8,
    pub note: u8,
    pub used: bool,
}

/// A note of `track` (of this pitch, unless `note` is `None`) that the
/// Digitone played in the last `PUSH_LIGHT_MS`.
pub fn played(recent: &[Recent], now_ms: u32, track: u8, note: Option<u8>) -> bool {
    recent.iter().any(|r| {
        r.used
            && r.track == track
            && note.is_none_or(|n| r.note == n)
            && now_ms.wrapping_sub(r.at_ms) < PUSH_LIGHT_MS
    })
}

/// Ms until the first lit note's light ends (1..`PUSH_LIGHT_MS`), 0 when
/// none is lit.
pub fn next_fade_ms(recent: &[Recent], now_ms: u32) -> u32 {
    recent
        .iter()
        .filter(|r| r.used)
        .map(|r| now_ms.wrapping_sub(r.at_ms))
        .filter(|&age| age < PUSH_LIGHT_MS)
        .map(|age| PUSH_LIGHT_MS - age)
        .min()
        .unwrap_or(0)
}

/// A `TrackOff` for each bit of `held` (track pads that are down), which
/// is cleared.
pub fn tracks_off(held: &mut u16, out: &mut Vec<Act>) {
    for t in 0..16u8 {
        if *held & (1 << t) != 0 {
            *held &= !(1 << t);
            out.push(Act::new(ActKind::TrackOff, t, 0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pushed_note_lights_for_its_time_and_says_when_it_ends() {
        let mut r = [Recent::default(); 3];
        r[0] = Recent {
            at_ms: 1000,
            track: 2,
            note: 60,
            used: true,
        };
        assert!(played(&r, 1100, 2, Some(60)));
        assert!(played(&r, 1100, 2, None));
        assert!(!played(&r, 1100, 2, Some(61)));
        assert!(!played(&r, 1100, 3, None));
        assert!(!played(&r, 1150, 2, None));
        assert_eq!(next_fade_ms(&r, 1100), 50);
        assert_eq!(next_fade_ms(&r, 1150), 0);
        r[0].at_ms = u32::MAX - 10;
        assert!(played(&r, 20, 2, None), "the clock may wrap");
    }

    #[test]
    fn every_held_track_pad_ends() {
        let mut held = 0b1000_0000_0000_0101u16;
        let mut out = Vec::new();
        tracks_off(&mut held, &mut out);
        assert_eq!(held, 0);
        let tracks: Vec<u8> = out.iter().map(|a| a.track).collect();
        assert_eq!(tracks, [0, 2, 15]);
        assert!(out.iter().all(|a| a.kind == ActKind::TrackOff));
    }
}
