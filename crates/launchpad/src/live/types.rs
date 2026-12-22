//! The Digitone II's live control as data: the command numbers, and what
//! its answers and its note push carry once read. No wire code here (the
//! client in `live` reads and writes the bytes); shared by every page of
//! the Launchpad.

// ---- command numbers (dn2-wishes `docs/design/live-control/live-control.md`) ----

/// LIVE: sub 0 STATUS, 1 ON, 2 OFF, 3 ERASE.
pub const CMD_LIVE: u8 = 44;
pub const CMD_MIXER: u8 = 45;
pub const CMD_STEPS: u8 = 46;
/// The note push (its command byte on the wire is 0xAF).
pub const CMD_PUSH: u8 = 47;
pub const CMD_STEP: u8 = 48;
pub const CMD_TRACK: u8 = 49;
pub const CMD_SCALE: u8 = 50;
pub const CMD_PATTERNS: u8 = 51;
pub const CMD_PLAY: u8 = 53;
pub const CMD_MESSAGE: u8 = 54;
pub const CMD_SCALE_SET: u8 = 55;
pub const CMD_MIXER_SET: u8 = 56;
pub const CMD_MUTE_SET: u8 = 57;
pub const CMD_RECORD: u8 = 58;
pub const CMD_CHAIN: u8 = 59;
pub const CMD_PATTERN: u8 = 60;
pub const CMD_TRANSPORT: u8 = 61;
pub const CMD_PAGES: u8 = 67;
pub const CMD_LOOP: u8 = 68;
pub const CMD_LENGTH: u8 = 69;
pub const CMD_GRID: u8 = 73;
pub const CMD_STEP_NOTES: u8 = 74;
pub const CMD_STEP_MUTE: u8 = 75;
pub const CMD_CUE_SET: u8 = 76;

// ---- sizes and limits ----

/// The Digitone's tracks.
pub const TRACKS: usize = 16;
/// Steps in one page of STEPS.
pub const PAGE_STEPS: usize = 16;
/// The longest pattern: 8 pages of 16.
pub const STEPS_MAX: usize = 128;
/// The notes of a step's chord a page can list.
pub const CHORD_NOTES: usize = 8;
/// Notes in one push.
pub const NOTES_MAX: usize = 16;
/// The Digitone's scales (SCALE's index 0..35).
pub const SCALES: usize = 36;
/// SCALE SET: the root is left as it is.
pub const ROOT_UNCHANGED: u8 = 255;
/// The characters a MESSAGE takes.
pub const MSG_MAX: usize = 20;
/// The patterns: 8 banks (A..H) of 16.
pub const BANKS: usize = 8;
pub const BANK_PATTERNS: usize = 16;
pub const PATTERNS: usize = 128;
/// PATTERNS: the bank of the playing pattern.
pub const BANK_PLAYING: u8 = 255;
/// PATTERN: nothing cued.
pub const NO_PATTERN: u8 = 255;
pub const CHAIN_MIN: usize = 2;
pub const CHAIN_MAX: usize = 64;
/// LENGTH: the pattern's length, every track.
pub const LENGTH_ALL: u8 = 255;

/// The record byte of LIVE STATUS (protocol 6): bit 0 armed, 1 recording,
/// 3 GRID RECORDING, 4 STEP RECORDING.
pub const REC_ARMED: u8 = 1;
pub const REC_RECORDING: u8 = 2;
pub const REC_GRID: u8 = 8;
pub const REC_STEP: u8 = 16;

/// `take_changes`: the steps changed on the Digitone (read STEPS).
pub const CHG_STEPS: u32 = 1;
/// ... the mute / solo masks or a fader (read MIXER).
pub const CHG_MIX: u32 = 2;

// ---- timing ----

/// A live request at least this often while live (the lease is 10 s).
pub const KEEPALIVE_MS: u32 = 4000;
/// LIVE ON after a "not live" answer: this long the first time, doubling
/// up to `ASK_MS`.
pub const REASK_MS: u32 = 20;
/// LIVE ON again this often while nothing answers.
pub const ASK_MS: u32 = 1000;
/// ... and this often once the Digitone said REMOTE CONTROL is off or that
/// it has no live control.
pub const IDLE_ASK_MS: u32 = 5000;
/// LIVE STATUS this often once the Digitone says protocol 7.
pub const STATUS_FAST_MS: u32 = 250;
/// The slow reads once the change signals (protocol 11) say when to read.
pub const STEPS_FALLBACK_MS: u32 = 5000;
pub const MIXER_FALLBACK_MS: u32 = 2000;
pub const MIXER_FALLBACK12_MS: u32 = 5000;

/// Where live control stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    /// Nothing asked yet.
    #[default]
    Down,
    /// LIVE ON sent, no answer yet (or the lease ran out).
    Asking,
    /// Live control is on.
    Live,
    /// The Digitone answered 7: REMOTE CONTROL is off.
    RemoteOff,
    /// The Digitone answered 2 to LIVE: a build without live control.
    NoLive,
}

/// PLAY's op.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PlayOp {
    Off = 0,
    On = 1,
    /// The track's own default note (ended with `Off` and note 255).
    Default = 2,
    AllOff = 3,
}

/// STEP's op.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StepOp {
    Clear = 0,
    Trig = 1,
    Note = 2,
    /// Add a note to the step's chord.
    Add = 3,
    /// Take a note out of the step's chord.
    Remove = 4,
}

/// MIXER SET's parameter (VOL is the sound's, LEVEL the mixer fader).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MixParam {
    Vol = 0,
    Pan = 1,
    Del = 2,
    Rev = 3,
    Chr = 4,
    Level = 5,
}

/// TRANSPORT's op.
pub const TR_STOP: u8 = 0;
pub const TR_PLAY: u8 = 1;
pub const TR_PAUSE: u8 = 2;
pub const TR_READ: u8 = 255;
/// TRANSPORT's state.
pub const TR_STOPPED: u8 = 0;
pub const TR_PLAYING: u8 = 1;
pub const TR_PAUSED: u8 = 2;

/// PATTERN's how.
pub const PATTERN_CUE: u8 = 0;
pub const PATTERN_JUMP: u8 = 1;
pub const PATTERN_READ: u8 = 255;

/// CHAIN's op.
pub const CHAIN_SET: u8 = 0;
pub const CHAIN_CLEAR: u8 = 1;
pub const CHAIN_READ: u8 = 255;

/// The cue's mode (CUE SET, LIVE STATUS protocol 14).
pub const CUE_OFF: u8 = 0;
pub const CUE_DIM: u8 = 1;
pub const CUE_BRIGHT: u8 = 2;

/// A note the Digitone's sequencer played (the push).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Note {
    pub track: u8,
    pub step: u8,
    pub note: u8,
    pub vel: u8,
    pub length: u8,
    pub flags: u8,
}

/// One step of a STEPS page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Step {
    pub trig: u8,
    pub note: u8,
    pub vel: u8,
    pub len: u8,
    /// How many notes the step holds.
    pub notes: u8,
    /// The step's trig is muted (STEPS flags bit 2).
    pub muted: u8,
    /// `chord[..min(notes, CHORD_NOTES)]` lists the step's notes (a STEP
    /// NOTES answer); 0: only `note` is known.
    pub listed: u8,
    pub chord: [u8; CHORD_NOTES],
}

/// One page of 16 steps of a track (STEPS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Page {
    pub track: u8,
    pub page: u8,
    pub pages: u8,
    pub length: u8,
    /// The pages in the loop; 0: none (or a build that sends no mask).
    pub loop_mask: u8,
    /// The loop in steps; `loop_len` 0: none.
    pub loop_start: u8,
    pub loop_len: u8,
    pub step: [Step; PAGE_STEPS],
}

/// A track's step division (GRID SPEED's answer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Grid {
    pub track: u8,
    /// 0 1/4, 1 1/8, 2 1/16, 3 1/32, 255 another speed.
    pub grid: u8,
    pub speed: u8,
    /// 1 per-track speeds, 0 one speed for the pattern.
    pub mode: u8,
}

/// All the notes of a step (STEP NOTES' answer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StepNotes {
    pub track: u8,
    pub step: u8,
    /// The notes the step has, 0..8.
    pub n: u8,
    pub note: [u8; CHORD_NOTES],
    pub vel: [u8; CHORD_NOTES],
    pub len: [u8; CHORD_NOTES],
}

/// LIVE STATUS from protocol 7 on (the sequencer part, the change
/// signals, the cue).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Live7 {
    pub transport: u8,
    pub playing: u8,
    pub next: u8,
    pub mode: u8,
    pub chain_count: u16,
    pub chain_pos: u16,
    /// The loop mask came.
    pub loop_valid: u8,
    pub loop_mask: u8,
    /// Protocol 10: the loop in steps.
    pub loop_start: u8,
    pub loop_len: u8,
    /// Protocol 11: the change signals came.
    pub p11_valid: u8,
    /// The edit counter.
    pub edit: u8,
    /// The Digitone's active track 0..15.
    pub active_trk: u8,
    /// The mute / solo counter.
    pub mix: u8,
    /// The loop / length counter.
    pub loopc: u8,
    /// The UI pattern (255 none).
    pub pat: u8,
    /// Protocol 12: the mixer counter came.
    pub p12_valid: u8,
    pub fad: u8,
    /// Protocol 14: the cue came.
    pub p14_valid: u8,
    pub cue_active: u8,
    pub cue_mode: u8,
    /// The cued track's bit (bit t = track t + 1).
    pub cue_mask: u16,
    pub cue_vol: u8,
    pub cue_bal: u8,
    /// This copy came from CUE SET's answer, not from a status.
    pub cue_ack: u8,
    /// The two counters below came.
    pub counters: u8,
    pub applied: u32,
    pub refused: u32,
}

/// The Digitone's last LIVE STATUS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    pub valid: u8,
    pub proto: u8,
    /// The LIVE ON bits held (all hosts').
    pub push: u8,
    pub lease: u8,
    pub made: u32,
    pub sent: u32,
    pub lost: u32,
    pub dropped: u32,
    pub msgs: u32,
    pub waited: u32,
    /// Protocol 6: the record byte (`REC_*`).
    pub rec_valid: u8,
    pub rec_bits: u8,
    /// Protocol 7: `p7` holds the last answer's.
    pub p7_valid: u8,
    pub p7: Live7,
}

/// One track's mixer values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MixTrack {
    pub vol: u8,
    pub pan: u8,
    pub del: u8,
    pub rev: u8,
    pub chr: u8,
    pub level: u8,
}

/// MIXER's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mixer {
    /// Bit t: track t + 1.
    pub mute: u32,
    pub solo: u32,
    /// The Digitone's active track, 0..15.
    pub active: u8,
    pub t: [MixTrack; TRACKS],
}

/// SCALE's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scale {
    pub track: u8,
    pub index: u8,
    pub per_track: u8,
    /// The root and key mode come from protocol 5 on.
    pub has_root: u8,
    pub root: u8,
    pub key_mode: u8,
}

/// PATTERNS' answer: one bank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Patterns {
    pub bank: u8,
    pub playing: u8,
    /// Bit k: pattern 16 x bank + k holds a trig.
    pub mask: u16,
}

/// PATTERN's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pattern {
    pub playing: u8,
    /// `NO_PATTERN`: the same, nothing cued.
    pub next: u8,
    pub mode: u8,
    pub running: u8,
    pub armed: u8,
}

/// CHAIN READ's answer: this part holds the chain's patterns `first ..
/// first + k - 1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Chain {
    pub mode: u8,
    pub first: u8,
    pub k: u8,
    pub count: u16,
    pub pos: u16,
    /// Bit p: pattern p is among those k.
    pub member: [u8; PATTERNS / 8],
}
