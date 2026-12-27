//! How a timecode record drives its deck: a pure function of the decoder's
//! reading, the deck and the settings, one block at a time.
//!
//! - **Roll**: steady forward play, the deck's tempo is the platter's speed
//!   (keylock applies as usual).
//! - **Handle**: the platter is under the hand, reversing, slow or stopped:
//!   the deck follows through its scratch path, by the record's motion.
//! - Roll and Handle switch with hysteresis, so the deck does not flip
//!   between them (each flip is a touch or a let-go).
//! - **Absolute** mode also corrects the deck's position from the record's
//!   (nudges for small errors, a seek for a needle drop once the reads
//!   agree for 20 ms). A drop is the needle lifted (`NEEDLE_LIFT_S`) and
//!   put down away from the deck's place (`NEEDLE_MOVE_S`); a jump without
//!   a lift (a skip)
//!   is ignored and the deck plays on. The mode changes only when the User changes it: a
//!   jump made in the app puts an `Exact` deck back at the needle and is
//!   kept by an `Adaptive` one, and near the label the needle's position is
//!   not followed (the deck plays on by the record's motion).
//! - **Knocks**: a rolling record whose code stops verifying while bits
//!   still arrive (the needle shaken, or skating across grooves) plays on
//!   at its speed for up to `KNOCK_HOLD_S`, and the jump it lands with is a
//!   skip, not a needle drop.
//! - **Lost signal**: the last speed holds for a grace time; then a platter
//!   that was stopping stops, and a lifted needle either lets the deck play
//!   on at its last speed (Continue, shown as internal) or stops it. A
//!   rolling record whose input falls quiet has its needle lifted, whatever
//!   bits its hum and noise make.
//! - **Not a timecode record**: what plays before the code was read once, at
//!   the start and after each lift (music, hum), does not move the deck.
//! - A synced deck that rolls is held on the clock while the platter stays
//!   inside the margin (`band`), and follows it beyond. When it takes the
//!   lead (the master ended), it plays on at the tempo it had, moved by the
//!   platter's speed from there.

use super::band::{Band, Margin, Verdict};
use super::tuning::Tuning;

/// What the record controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// The deck's position is the record's (minus the lead-in).
    Absolute,
    /// The record's motion only: the deck's position is free.
    #[default]
    Relative,
    /// The record is ignored: the deck plays on its own.
    Internal,
}

/// Where a needle position puts an absolute deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NeedleMap {
    /// The record's time is the track's: 3:00 into the record is 3:00
    /// into the track, always.
    #[default]
    Exact,
    /// The record side spans the track. The deck plays at the platter's
    /// speed, jumps and loops where the app says, and is placed only when
    /// the needle moves: from where the needle left and the deck is
    /// (`adapted`), or by the share of the side on a first read.
    Adaptive,
}

/// The track position, in seconds, an absolute deck takes for the needle
/// at `record_s` (seconds into the code). `side_s` is the side's playable
/// length (up to its safe end), `end_s` the track's length. Whole-track
/// mapping needs both; without a known length it falls back to time.
pub fn needle_to_track(
    record_s: f64,
    lead_in_s: f64,
    side_s: f64,
    end_s: Option<f64>,
    map: NeedleMap,
) -> f64 {
    let time = record_s - lead_in_s;
    let span = side_s - lead_in_s;
    match (map, end_s.filter(|e| *e > 0.0)) {
        (NeedleMap::Adaptive, Some(end)) if span > 0.0 => (time / span).clamp(0.0, 1.0) * end,
        (_, end) => time.min(end.unwrap_or(f64::INFINITY)),
    }
}

/// The track position an adaptive deck takes for the needle put down at
/// `record_s`, when it left the groove at `groove_s` and the deck is at
/// `playhead_s`: that groove is the playhead, the side's start is the
/// track's start and its end the track's end, and what lies between is
/// spread evenly. So a needle moved in goes forward and moved out goes back,
/// wherever cues and loops took the deck. The first and last `EDGE_S` of the
/// side are the track's start and end whatever the groove was: a needle
/// cannot be aimed closer than that.
pub(super) fn adapted(
    record_s: f64,
    (groove_s, playhead_s): (f64, f64),
    (lead_in_s, side_s): (f64, f64),
    end_s: f64,
) -> f64 {
    let at = record_s.max(lead_in_s).min(side_s);
    if at - lead_in_s < EDGE_S || side_s - at < EDGE_S {
        return needle_to_track(at, lead_in_s, side_s, Some(end_s), NeedleMap::Adaptive);
    }
    let groove = groove_s.max(lead_in_s).min(side_s);
    let playhead = playhead_s.max(0.0).min(end_s);
    if at < groove {
        playhead * (at - lead_in_s) / (groove - lead_in_s)
    } else if at > groove {
        playhead + (end_s - playhead) * (at - groove) / (side_s - groove)
    } else {
        playhead
    }
}

/// Whether the code coming back at `record_s` after `off_s` seconds
/// without it is the needle put down elsewhere by the User: it was in the
/// air long enough (`Tuning::needle_lift_s`) and came down far enough
/// (`Tuning::needle_move_s`) from `expected`, where the deck has got to
/// since (none: a first read).
pub fn lifted_elsewhere(off_s: f64, expected: Option<f64>, record_s: f64, t: &Tuning) -> bool {
    off_s >= t.needle_lift_s && expected.is_none_or(|at| (record_s - at).abs() >= t.needle_move_s)
}

/// Whether `map` places the deck by shares for a track of `end_s`.
fn by_share(map: NeedleMap, end_s: Option<f64>) -> bool {
    map == NeedleMap::Adaptive && end_s.is_some_and(|e| e > 0.0)
}

/// What a deck does when the needle is lifted while the record plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LostSignal {
    /// Plays on at the last speed until the needle is back.
    #[default]
    Continue,
    /// Stops.
    Stop,
}

/// Roll when the speed stays in this range...
const ROLL_IN: (f64, f64) = (0.5, 2.0);
/// ...and within this share of its 30 ms average...
const ROLL_STEADY: f64 = 0.02;
/// ...for this long.
const ROLL_AFTER_S: f64 = 0.03;
/// Back to Handle outside this range...
const ROLL_OUT: (f64, f64) = (0.4, 2.5);
/// ...or more than this share away from the 10 ms average.
const ROLL_JUMP: f64 = 0.05;
pub(crate) const SLOW_S: f64 = 0.03;
pub(crate) const FAST_S: f64 = 0.01;
/// The last good speed holds this long after the signal goes.
pub const GRACE_S: f64 = 0.2;
/// Under this speed when the signal went, the platter had stopped.
const STOPPED: f64 = 0.1;
/// The signal counts again after it has been back this long.
const RECOVER_S: f64 = 0.01;
/// A bit missing for this many cycles at the speed is a lost signal...
const MISSING_CYCLES: f64 = 4.0;
/// ...counted from at least this long and at most this long.
const MISSING_S: (f64, f64) = (0.002, 0.05);
/// Absolute mode: errors under this are left alone...
const IGNORE_S: f64 = 0.005;
/// ...up to this they are nudged away, beyond it they are a needle drop.
/// It is also how far a read must land from where the needle should be
/// for the needle to have jumped at all.
const DROP_S: f64 = 0.5;
/// A jump of the needle counts as the User moving it (the deck is placed
/// at the needle again) only if the code was missing for at least this
/// long before it: the needle in the air. A skip (the needle jumping a few
/// grooves on its own) or dust loses the code for a few ms only; the
/// decoder needs about 12 ms to read it again after a skip. 0.3 s is
/// between the 0.2 and 0.4 s the User gave, and longer than the grace
/// (`GRACE_S`) a dropout is bridged with.
pub const NEEDLE_LIFT_S: f64 = 0.3;
/// ...of which the input was silent for at least this long: the needle
/// leaving and landing crackles, so a quick lift is silent for only a part
/// of it (0.15 to 0.25 s measured), while a shaken needle stays loud.
const LIFT_AIR_S: f64 = 0.1;
/// ...and only if the needle came down at least this far (seconds of
/// record) from where the deck has got to. As short as a jump (`DROP_S`):
/// a needle put back near where it left places the deck too, and nearer
/// than this the deck is nudged there.
pub const NEEDLE_MOVE_S: f64 = DROP_S;
/// This much of the record at each end of the side is the track's start
/// or end on an adaptive deck (about a millimetre of groove).
const EDGE_S: f64 = 10.0;
/// A needle drop is taken once the reads agree for this long...
const DROP_CONFIRM_S: f64 = 0.02;
/// ...within this much.
const DROP_AGREE_S: f64 = 0.01;
/// A rolling record whose code stops verifying while its bits still
/// arrive plays on at its speed for up to this long: the needle is shaken
/// (a knock on the deck or the table) or skates across grooves, and the
/// speeds read meanwhile are the shock's, not the platter's. Measured on
/// the User's recording of knocks: the code went for 0.05 to 0.48 s. A
/// hand on the record is seen first in the code it still reads, so a
/// touch is followed at once; once the platter is handled, there is no
/// hold.
pub const KNOCK_HOLD_S: f64 = 0.5;
/// ...and the hold ends once this many bits in a row match the code
/// again: the code read back coherently (a hand turning the record
/// around), not a shaken needle, whose noise matched at most 9 in a row
/// in the User's recording.
const CODE_BACK_BITS: u32 = 8;
/// The needle is in the air while no bits arrive, or while the input is
/// under this share of its level when the code reads (a lifted needle
/// picks up only hum and noise)...
const LIFT_QUIET: f64 = 0.25;
/// ...that level followed over this long.
const PLAY_LEVEL_S: f64 = 0.5;
/// A landing the reads never agree on stops holding the deck silent after
/// this much read code: it plays on, the next needle move places it.
const LANDING_MAX_S: f64 = 0.5;
/// The deck spreads a nudge over 80 ms: the next one waits.
const NUDGE_WAIT_S: f64 = 0.1;
/// A jump made in the app lands after its fade: for this long the needle
/// puts the deck back wherever it landed, synced or not.
const REFOLLOW_S: f64 = 0.3;

/// The deck's settings the policy follows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub mode: Mode,
    pub lost: LostSignal,
    /// Seconds of record before the track's start (absolute mode).
    pub lead_in_s: f64,
    /// The side's playable length, in seconds (up to its safe end).
    pub side_s: f64,
    /// Where a needle position puts the deck (absolute mode).
    pub needle: NeedleMap,
    /// The carrier's frequency at pitch 1, in Hz (one bit per cycle).
    pub carrier_hz: f64,
    /// The sync margin.
    pub margin: Margin,
    /// The tunable times, every deck's.
    pub tuning: Tuning,
}

/// The decoder's reading after a block.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Reading {
    /// Speed relative to the reference: 1 is normal play, negative
    /// backward.
    pub pitch: f64,
    /// Seconds since the last bit.
    pub since_last_bit: f64,
    /// The needle's position on the record now, in seconds, when locked.
    pub record_s: Option<f64>,
    /// Seconds since that position was read (0 without one).
    pub read_age_s: f64,
    /// Bits in a row that matched the code.
    pub valid_bits: u32,
    /// The input's level (0 to 1).
    pub level: f64,
    /// The needle is past the record's safe area.
    pub past_safe: bool,
}

/// The deck, as the policy needs it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeckView {
    /// The playhead; `None` without a track.
    pub position_s: Option<f64>,
    /// The track's end, in seconds; `None` without a track.
    pub end_s: Option<f64>,
    /// The deck's track (`DeckState::generation`): a new one is placed
    /// at the needle again.
    pub track: u64,
    /// The User made the deck jump since the last block (a command from
    /// the app; not sync's moves nor the record's own).
    pub user_jumped: bool,
    /// The deck is synced to the clock (and not its master).
    pub synced: bool,
    /// The deck has SYNC on and is the master.
    pub leads: bool,
    /// The deck's tempo.
    pub tempo: f64,
}

/// How the deck moves this block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Motion {
    /// Play forward at this tempo.
    Roll { speed: f64 },
    /// Play forward with sync setting the tempo, bent by this factor (1:
    /// the clock's tempo).
    Synced { bend: f64 },
    /// Move by this many track seconds through the scratch path.
    Handle { delta_s: f64 },
    /// Leave the deck alone.
    Free,
}

/// A correction of the deck's position (absolute mode).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Correction {
    None,
    Nudge(f64),
    Seek(f64),
}

/// What the engine applies to the deck.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drive {
    pub motion: Motion,
    pub correction: Correction,
}

/// Where the needle is, as the input's level tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needle {
    /// Put down, its code not read yet: what plays may not be a timecode
    /// record, so its speed does not count.
    Unread,
    /// On a timecode record: its speed counts even where the code does not
    /// read.
    Down,
    /// It left a rolling record: the input is quiet, and the bits its hum
    /// and noise make are not the record's.
    Up,
}

/// What the first read of the record on a track does to the deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum FirstRead {
    /// It puts the deck at the needle.
    #[default]
    Places,
    /// The User made an adaptive deck jump before it: the deck starts there.
    KeepsJump,
}

/// The policy's state between blocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Policy {
    /// The mode the User chose: the policy never changes it.
    mode: Mode,
    /// The settings' tuning, taken at each step.
    tuning: Tuning,
    handling: bool,
    /// The last trusted speed, and its 10 ms and 30 ms averages.
    speed: f64,
    fast: f64,
    slow: f64,
    started: bool,
    steady_s: f64,
    lost_s: f64,
    good_s: f64,
    coasting: bool,
    /// Where the scratch path's target is, in track seconds (Handle).
    target_s: Option<f64>,
    nudge_wait: f64,
    /// A needle drop waiting for agreement: the record position read and
    /// how long ago.
    candidate: Option<(f64, f64)>,
    /// Where the needle should read now if it stayed in its groove (the
    /// last read, moved on at the record's speed); `None` before the first
    /// read of this track and mode.
    record_expect: Option<f64>,
    first_read: FirstRead,
    /// The deck's track the expectation is for.
    track: Option<u64>,
    /// Time left in which the deck is put back at the needle after a jump
    /// made in the app.
    refollow_s: f64,
    /// How long the code has been missing so far...
    off_s: f64,
    /// ...and for how much of it the needle was in the air (no bits, or
    /// only the noise of a quiet input).
    air_s: f64,
    /// Time left in which a rolling record that lost its code plays on at
    /// its speed (`KNOCK_HOLD_S`).
    hold_s: f64,
    /// The input's level while the code reads (0 before the first read).
    play_level: f64,
    needle: Needle,
    /// Where the code came back after a lift (`NEEDLE_LIFT_S`), at least
    /// `NEEDLE_MOVE_S` from the deck's place: a jump now is the User's move.
    put_down_at: Option<f64>,
    /// Seconds of record the needle skipped on its own since the deck was
    /// last placed: the deck plays on, so the needle reads this far from
    /// the deck's place.
    skip_s: f64,
    band: Band,
    /// The needle came down after a lift and the deck is not placed again
    /// yet (absolute mode), with how long the code has read since: once it
    /// reads, the deck stays silent until it is placed at the needle by a
    /// seek; past `LANDING_MAX_S` it plays on without being placed.
    landing: Option<f64>,
    /// How far the needle is past the track's end (exact), in seconds of
    /// record; 0 inside the track. The deck waits at its end.
    past_end_s: f64,
    /// What a deck that followed the clock and now leads plays at against
    /// the platter's speed (1: the platter's own speed), kept until it
    /// follows again, its SYNC goes off or it has another track.
    lead_ratio: f64,
}

/// What the policy shows.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Status {
    /// The mode in effect.
    pub mode: Mode,
    /// The needle is lifted and the deck plays on (shown as internal).
    pub coasting: bool,
    /// The deck rolls (not handled).
    pub rolling: bool,
    /// A synced deck follows the platter beyond the margin.
    pub following: bool,
    /// The last trusted speed.
    pub speed: f64,
    /// How far the needle is past the track's end (seconds of record, 0
    /// inside it): the deck waits at its end.
    pub past_end_s: f64,
}

/// `value` moved toward `target` by a first-order step of `dt` with time
/// constant `tau`.
fn toward(value: f64, target: f64, dt: f64, tau: f64) -> f64 {
    value + (target - value) * (dt / (tau + dt))
}

fn within(v: f64, (low, high): (f64, f64)) -> bool {
    (low..=high).contains(&v)
}

impl Policy {
    pub fn new(settings: &Settings) -> Self {
        Policy {
            mode: settings.mode,
            tuning: settings.tuning,
            handling: true,
            speed: 0.0,
            fast: 0.0,
            slow: 0.0,
            started: false,
            steady_s: 0.0,
            lost_s: 0.0,
            good_s: 0.0,
            coasting: false,
            target_s: None,
            nudge_wait: 0.0,
            candidate: None,
            record_expect: None,
            first_read: FirstRead::Places,
            track: None,
            refollow_s: 0.0,
            off_s: 0.0,
            air_s: 0.0,
            hold_s: 0.0,
            play_level: 0.0,
            needle: Needle::Unread,
            put_down_at: None,
            skip_s: 0.0,
            band: Band::default(),
            lead_ratio: 1.0,
            landing: None,
            past_end_s: 0.0,
        }
    }

    pub fn status(&self) -> Status {
        Status {
            mode: self.mode,
            coasting: self.coasting,
            rolling: !self.handling,
            following: self.band.following(),
            speed: self.speed,
            past_end_s: self.past_end_s,
        }
    }

    /// One block of `dt` seconds.
    #[must_use]
    pub fn step(self, r: &Reading, deck: &DeckView, s: &Settings, dt: f64) -> (Policy, Drive) {
        let mut p = self;
        p.tuning = s.tuning;
        if p.track != Some(deck.track) {
            p.lead_ratio = 1.0;
        }
        if s.mode != p.mode || p.track != Some(deck.track) {
            p.mode = s.mode;
            p.track = Some(deck.track);
            p.candidate = None;
            p.record_expect = None;
            p.first_read = FirstRead::Places;
            p.past_end_s = 0.0;
        }
        if p.mode != Mode::Absolute || r.past_safe {
            (p.landing, p.past_end_s) = (None, 0.0);
        }
        // Only the User changes the mode (the deck's button or a mapping).
        // A jump made in the app on an exact deck is not kept: the next
        // locked read puts the deck back where the needle is. An adaptive
        // deck plays on from it.
        let adaptive = s.needle == NeedleMap::Adaptive;
        if deck.user_jumped && !adaptive {
            p.refollow_s = REFOLLOW_S;
            p.candidate = None;
        }
        if deck.user_jumped && adaptive && p.record_expect.is_none() {
            p.first_read = FirstRead::KeepsJump;
        }
        p.refollow_s = (p.refollow_s - dt).max(0.0);
        // Near the label (the end groove loops) the needle's position is
        // not followed: the deck plays on by the record's motion, and is
        // placed again once the needle is back on the side (an adaptive one
        // once it is lifted and put down there).
        if r.past_safe && !adaptive {
            p.record_expect = None;
        }
        p.nudge_wait = (p.nudge_wait - dt).max(0.0);
        if p.mode == Mode::Internal {
            p.handling = true;
            p.target_s = None;
            p.coasting = false;
            return (p, free());
        }
        let missing = (MISSING_CYCLES
            / (s.carrier_hz * p.speed.abs().min(r.pitch.abs()).max(0.05)))
        .clamp(MISSING_S.0, MISSING_S.1);
        let good = r.since_last_bit < missing;
        p.good_s = if good { p.good_s + dt } else { 0.0 };
        let trusted = good && (p.lost_s == 0.0 || p.good_s >= RECOVER_S);
        let fresh = trusted && r.record_s.is_some() && r.read_age_s < missing;
        let quiet = p.quiet(r.level, fresh, dt);
        let exact = s.needle == NeedleMap::Exact;
        p.watch_lift(r.record_s.filter(|_| trusted), !good || quiet, exact, dt);
        let trusted = p.on_record(good, quiet, fresh) && trusted;
        let held = p.hold(trusted && r.valid_bits < CODE_BACK_BITS, fresh, dt);
        let motion = if held {
            p.motion(dt)
        } else if trusted {
            p.follow(r.pitch, dt)
        } else {
            p.lose(s, dt)
        };
        let motion = p.sync_band(motion, deck, s, dt);
        p.record_expect = p.record_expect.map(|e| e + p.speed * dt);
        let (motion, correction) = if trusted && !held && p.mode == Mode::Absolute && !r.past_safe {
            let (motion, correction) = p.correct(motion, r, deck, s, dt);
            p.landing = p.landing.map(|t| t + dt).filter(|t| *t < LANDING_MAX_S);
            // Landed, not placed yet: nothing of the old place is heard.
            if p.landing.is_some() {
                (Motion::Handle { delta_s: 0.0 }, correction)
            } else {
                (motion, correction)
            }
        } else {
            p.candidate = None;
            (motion, Correction::None)
        };
        p.track_target(motion, deck);
        (p, Drive { motion, correction })
    }

    /// Whether the input is quiet: under `LIFT_QUIET` of its level while
    /// the code read (kept from the fresh reads, `fresh`).
    fn quiet(&mut self, level: f64, fresh: bool, dt: f64) -> bool {
        if fresh {
            self.play_level = if self.play_level > 0.0 {
                toward(self.play_level, level, dt, PLAY_LEVEL_S)
            } else {
                level
            };
        }
        level < LIFT_QUIET * self.play_level
    }

    /// Whether the needle is on a timecode record: from a `fresh` read until
    /// it leaves, when the input of a rolling record falls `quiet` without
    /// one. Bits at the playing level after that are a needle put down, whose
    /// code is still to be read. A record slowed by hand is quiet too, but is
    /// handled by then, so it is never taken for a lift.
    fn on_record(&mut self, good: bool, quiet: bool, fresh: bool) -> bool {
        if fresh {
            self.needle = Needle::Down;
        } else if good && !quiet {
            if self.needle == Needle::Up {
                self.needle = Needle::Unread;
            }
        } else if quiet && !self.handling {
            self.needle = Needle::Up;
        }
        self.needle == Needle::Down
    }

    /// Times how long the code is missing, and for how much of it the needle
    /// is in the air (`in_air`: no bits, or only the noise of a quiet input;
    /// a loud signal that does not verify is the needle leaving, landing or
    /// shaken) and, at the first read after, notes whether that was the
    /// needle lifted and put down elsewhere.
    /// A lift starts a landing (`landing`): on an `exact` deck wherever the
    /// needle comes down, on an adaptive one where it counts as moved.
    fn watch_lift(&mut self, read: Option<f64>, in_air: bool, exact: bool, dt: f64) {
        let Some(record_s) = read else {
            self.off_s += dt;
            if in_air {
                self.air_s += dt;
            }
            return;
        };
        // The landing may lose the code once more, for a moment: that does
        // not undo the lift (`correct` does, once the needle has not moved).
        let lifted = self.air_s >= LIFT_AIR_S && self.off_s >= self.tuning.needle_lift_s;
        let elsewhere =
            lifted && lifted_elsewhere(self.off_s, self.record_expect, record_s, &self.tuning);
        if elsewhere {
            self.put_down_at = Some(record_s);
        }
        if elsewhere || (lifted && exact) {
            self.landing = Some(0.0);
        }
        (self.off_s, self.air_s) = (0.0, 0.0);
    }

    /// Whether a rolling record that lost its code (bits arrive but do not
    /// match it, `shaken`; no `fresh` read) plays on at its speed this
    /// block: for `KNOCK_HOLD_S` from the last fresh read while rolling.
    fn hold(&mut self, shaken: bool, fresh: bool, dt: f64) -> bool {
        if fresh {
            self.hold_s = if self.handling {
                0.0
            } else {
                self.tuning.knock_hold_s
            };
            return false;
        }
        if !shaken || self.handling || self.hold_s <= 0.0 {
            return false;
        }
        self.hold_s -= dt;
        true
    }

    /// A trusted reading: Roll or Handle, with hysteresis.
    fn follow(&mut self, speed: f64, dt: f64) -> Motion {
        if !self.started {
            (self.fast, self.slow, self.started) = (speed, speed, true);
        }
        self.lost_s = 0.0;
        self.coasting = false;
        self.speed = speed;
        self.fast = toward(self.fast, speed, dt, self.tuning.fast_s);
        self.slow = toward(self.slow, speed, dt, self.tuning.slow_s);
        let share = |avg: f64| (speed / avg - 1.0).abs();
        if self.handling {
            let steady = within(speed, ROLL_IN) && share(self.slow) < ROLL_STEADY;
            self.steady_s = if steady { self.steady_s + dt } else { 0.0 };
            if self.steady_s >= ROLL_AFTER_S {
                self.handling = false;
            }
        } else if !within(speed, ROLL_OUT) || share(self.fast) > ROLL_JUMP {
            self.handling = true;
            self.steady_s = 0.0;
        }
        self.motion(dt)
    }

    /// The motion at the last trusted speed.
    fn motion(&self, dt: f64) -> Motion {
        if self.handling {
            Motion::Handle {
                delta_s: self.speed * dt,
            }
        } else {
            Motion::Roll { speed: self.speed }
        }
    }

    /// No trusted reading: the grace time, then stopped, coasting or
    /// stopping.
    fn lose(&mut self, s: &Settings, dt: f64) -> Motion {
        self.lost_s += dt;
        if self.lost_s < GRACE_S && self.started {
            return self.motion(dt);
        }
        let lifted = self.speed.abs() >= STOPPED && !self.handling;
        if lifted && s.lost == LostSignal::Continue {
            self.coasting = true;
            return self.motion(dt);
        }
        self.coasting = false;
        self.handling = true;
        self.steady_s = 0.0;
        self.speed = 0.0;
        // Stopped: the next roll is a start, not the end of a push.
        self.band = Band::default();
        Motion::Handle { delta_s: 0.0 }
    }

    /// What a deck held on the clock until now plays at against the
    /// platter's steady speed (its push, when it is being pushed, aside).
    /// `None` for one the clock did not hold: started alone, it leads at
    /// the platter's speed.
    fn ratio_kept(&self, tempo: f64) -> Option<f64> {
        let steady = self.band.anchor()?;
        let push = if self.band.following() {
            1.0 + self.band.deviation().unwrap_or(0.0)
        } else {
            1.0
        };
        let ratio = tempo / (steady * push);
        (ratio.is_finite() && ratio > 0.0).then_some(ratio)
    }

    /// A rolling synced deck: held on the clock inside the margin, bent by
    /// the platter beyond it. Once it leads, it rolls on at the tempo it
    /// had.
    fn sync_band(&mut self, motion: Motion, deck: &DeckView, s: &Settings, dt: f64) -> Motion {
        // Handled, the band keeps its anchor for when the platter rolls
        // again.
        let Motion::Roll { speed } = motion else {
            if !deck.leads {
                self.lead_ratio = 1.0;
            }
            return motion;
        };
        if !deck.leads {
            // Following for a moment (the crossfader over and back), the
            // platter's steady speed is not known yet: the ratio it led at
            // counts until then.
            if !deck.synced || self.band.anchor().is_some() {
                self.lead_ratio = 1.0;
            }
        } else if let Some(ratio) = self.ratio_kept(deck.tempo) {
            self.lead_ratio = ratio;
        }
        if !deck.synced || self.coasting {
            self.band = Band::default();
            return Motion::Roll {
                speed: speed * self.lead_ratio,
            };
        }
        let (band, verdict) = super::band::band(self.band, speed, dt, &s.margin);
        self.band = band;
        Motion::Synced {
            bend: match verdict {
                Verdict::Hold => 1.0,
                Verdict::Follow(bend) => bend,
            },
        }
    }

    /// Absolute mode: the deck's position against the record's.
    fn correct(
        &mut self,
        motion: Motion,
        r: &Reading,
        deck: &DeckView,
        s: &Settings,
        dt: f64,
    ) -> (Motion, Correction) {
        let (Some(record_s), Some(position_s)) = (r.record_s, deck.position_s) else {
            self.candidate = None;
            return (motion, Correction::None);
        };
        if std::mem::take(&mut self.first_read) == FirstRead::KeepsJump {
            // The needle counts from here on.
            self.record_expect = Some(record_s);
            (self.landing, self.put_down_at, self.candidate) = (None, None, None);
            return (motion, Correction::None);
        }
        // A first read (a new track or mode) or a jump made in the app puts
        // the deck at the needle.
        let placing =
            self.refollow_s > 0.0 || self.record_expect.is_none() || self.landing.is_some();
        let jumped = self
            .record_expect
            .is_some_and(|e| (record_s - e).abs() > DROP_S);
        if !jumped {
            self.put_down_at = None;
        }
        // The needle jumped without the User lifting it (a skip, a jolt, a
        // dropout too short for a lift): the deck plays on.
        if jumped && !placing && self.put_down_at.is_none() {
            self.skip(record_s, dt);
            return (motion, Correction::None);
        }
        let needle_moved = placing || jumped;
        if needle_moved {
            self.skip_s = 0.0;
        }
        let shares = by_share(s.needle, deck.end_s);
        // The groove left tells an adaptive deck's place, skips and all.
        if shares {
            self.skip_s = 0.0;
        }
        // Past the track's end the deck waits at its end.
        let wanted = match (self.record_expect, deck.end_s) {
            (Some(groove_s), Some(end_s)) if shares => adapted(
                record_s,
                (groove_s, position_s),
                (s.lead_in_s, s.side_s),
                end_s,
            ),
            _ => needle_to_track(
                record_s - self.skip_s,
                s.lead_in_s,
                s.side_s,
                deck.end_s,
                s.needle,
            ),
        };
        // A synced deck follows the clock (and sync moves it onto the
        // clock's phase); a deck placed by shares plays at the platter's
        // speed, and one that kept the clock's tempo does not: all drift
        // from the needle, so only the needle moving (or a first read)
        // places them, and small errors stay.
        let own_tempo = (self.lead_ratio - 1.0).abs() > f64::EPSILON;
        let placed_only = deck.synced || own_tempo || shares;
        let current = self
            .target_s
            .filter(|_| self.handling && !shares)
            .unwrap_or(position_s);
        let error = wanted - current;
        self.past_end_s = match deck.end_s {
            Some(end) if end > 0.0 && !shares => {
                (record_s - self.skip_s - s.lead_in_s - end).max(0.0)
            }
            _ => 0.0,
        };
        // A deck the needle places only when it moves is placed by any
        // move (a short one by share is a small error, still the needle's
        // new place); the others take a big error as a drop and nudge the
        // small ones away.
        let drop = if self.landing.is_some() {
            error.abs() > IGNORE_S
        } else if placed_only {
            needle_moved && error.abs() > IGNORE_S
        } else {
            error.abs() > DROP_S
        };
        if !(drop && needle_moved) {
            self.record_expect = Some(record_s);
        }
        if drop {
            if self.confirmed(record_s, dt) {
                self.record_expect = Some(record_s);
                self.refollow_s = 0.0;
                self.landing = None;
                if self.handling {
                    self.target_s = Some(wanted.max(0.0));
                }
                return (motion, Correction::Seek(wanted.max(0.0)));
            }
            return (motion, Correction::None);
        }
        self.candidate = None;
        self.landing = None;
        if error.abs() < IGNORE_S || placed_only {
            return (motion, Correction::None);
        }
        match motion {
            Motion::Handle { delta_s } => (
                Motion::Handle {
                    delta_s: delta_s + error,
                },
                Correction::None,
            ),
            _ if self.nudge_wait > 0.0 => (motion, Correction::None),
            _ => {
                self.nudge_wait = NUDGE_WAIT_S;
                (motion, Correction::Nudge(error))
            }
        }
    }

    /// Whether the reads have agreed on `record_s` for `DROP_CONFIRM_S`
    /// (each moved on at the record's speed): one lone bad read is not a
    /// jump of the needle.
    fn confirmed(&mut self, record_s: f64, dt: f64) -> bool {
        let agrees = |(read, age): (f64, f64)| {
            (record_s - (read + self.speed * (age + dt))).abs() < DROP_AGREE_S
        };
        self.candidate = match self.candidate {
            Some(c) if agrees(c) => Some((c.0, c.1 + dt)),
            _ => Some((record_s, 0.0)),
        };
        let confirmed = self.candidate.is_some_and(|(_, age)| age >= DROP_CONFIRM_S);
        if confirmed {
            self.candidate = None;
        }
        confirmed
    }

    /// The needle skipped to `record_s` on its own: once the reads agree,
    /// the skip is taken into the needle's offset from the deck, which
    /// plays on where it was.
    fn skip(&mut self, record_s: f64, dt: f64) {
        if let Some(expect) = self.record_expect
            && self.confirmed(record_s, dt)
        {
            self.skip_s += record_s - expect;
            self.record_expect = Some(record_s);
        }
    }

    /// Keeps the scratch target the deck follows while handled.
    fn track_target(&mut self, motion: Motion, deck: &DeckView) {
        match motion {
            Motion::Handle { delta_s } => {
                let from = self.target_s.or(deck.position_s);
                self.target_s = from.map(|t| (t + delta_s).max(0.0));
            }
            _ => self.target_s = None,
        }
    }
}

fn free() -> Drive {
    Drive {
        motion: Motion::Free,
        correction: Correction::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A policy whose record's code was read already.
    fn on_record(s: &Settings) -> Policy {
        Policy {
            needle: Needle::Down,
            ..Policy::new(s)
        }
    }

    const DT: f64 = 256.0 / 48_000.0;

    fn settings(mode: Mode) -> Settings {
        Settings {
            mode,
            lost: LostSignal::Continue,
            lead_in_s: 0.0,
            side_s: 600.0,
            needle: NeedleMap::Exact,
            carrier_hz: 2000.0,
            margin: Margin::default(),
            tuning: Tuning::default(),
        }
    }

    fn reading(pitch: f64) -> Reading {
        Reading {
            pitch,
            since_last_bit: 0.0002,
            record_s: None,
            read_age_s: 0.0,
            valid_bits: 0,
            level: 0.1,
            past_safe: false,
        }
    }

    fn silent() -> Reading {
        Reading {
            pitch: 0.0,
            since_last_bit: 1.0,
            ..Reading::default()
        }
    }

    fn deck() -> DeckView {
        DeckView {
            position_s: Some(10.0),
            ..DeckView::default()
        }
    }

    /// `blocks` blocks of the same reading; the last drive.
    fn run(p: &mut Policy, r: &Reading, s: &Settings, blocks: usize) -> Drive {
        let mut drive = free();
        for _ in 0..blocks {
            (*p, drive) = p.step(r, &deck(), s, DT);
        }
        drive
    }

    #[test]
    fn a_rolling_record_that_loses_its_code_plays_on_for_the_hold() {
        let s = settings(Mode::Relative);
        let mut p = on_record(&s);
        run(&mut p, &locked(1.0, 30.0), &s, 20);
        // A knock: bits arrive, the code does not verify, the speeds are
        // noise.
        let hold = (KNOCK_HOLD_S / DT) as usize;
        for (i, pitch) in [0.3, -0.3, 0.05, 1.3].iter().cycle().take(hold).enumerate() {
            let drive = run(&mut p, &reading(*pitch), &s, 1);
            assert_eq!(drive.motion, Motion::Roll { speed: 1.0 }, "block {i}");
        }
        // Past the hold, the readings are followed.
        let drive = run(&mut p, &reading(0.3), &s, 2);
        assert!(matches!(drive.motion, Motion::Handle { .. }), "{drive:?}");
        // A code read again arms the hold again; one that stopped
        // advancing (read long ago) is not a fresh read.
        run(&mut p, &locked(1.0, 31.0), &s, 20);
        let stale = Reading {
            read_age_s: 0.05,
            ..locked(0.3, 31.0)
        };
        let drive = run(&mut p, &stale, &s, 1);
        assert_eq!(drive.motion, Motion::Roll { speed: 1.0 });
    }

    #[test]
    fn a_handled_record_follows_its_speeds_without_the_code() {
        let s = settings(Mode::Relative);
        let mut p = on_record(&s);
        run(&mut p, &locked(1.0, 30.0), &s, 20);
        // The hand slows it, read in the code: handled from there on.
        run(&mut p, &locked(0.3, 30.1), &s, 2);
        let drive = run(&mut p, &reading(-0.5), &s, 1);
        assert!(
            matches!(drive.motion, Motion::Handle { delta_s } if (delta_s + 0.5 * DT).abs() < 1e-12),
            "{drive:?}"
        );
    }

    #[test]
    fn a_steady_platter_rolls_after_30_ms_of_steadiness() {
        let s = settings(Mode::Relative);
        let mut p = on_record(&s);
        let first = run(&mut p, &reading(1.08), &s, 1);
        assert!(
            matches!(first.motion, Motion::Handle { delta_s } if (delta_s - 1.08 * DT).abs() < 1e-12)
        );
        let later = run(&mut p, &reading(1.08), &s, 10);
        assert_eq!(later.motion, Motion::Roll { speed: 1.08 });
        assert!(p.status().rolling);
    }

    #[test]
    fn reverse_and_scratch_speeds_are_handled() {
        let s = settings(Mode::Relative);
        let mut p = on_record(&s);
        run(&mut p, &reading(1.0), &s, 20);
        let back = run(&mut p, &reading(-1.0), &s, 1);
        assert!(matches!(back.motion, Motion::Handle { delta_s } if delta_s < 0.0));
        let fast = run(&mut p, &reading(3.0), &s, 20);
        assert!(matches!(fast.motion, Motion::Handle { .. }), "{fast:?}");
    }

    #[test]
    fn a_pitch_fader_move_keeps_rolling_and_a_grab_does_not() {
        let s = settings(Mode::Relative);
        let mut p = on_record(&s);
        run(&mut p, &reading(1.0), &s, 20);
        // +8 % over a second: a slow change.
        let blocks = (1.0 / DT) as usize;
        for i in 0..blocks {
            let speed = 1.0 + 0.08 * i as f64 / blocks as f64;
            let d = run(&mut p, &reading(speed), &s, 1);
            assert!(matches!(d.motion, Motion::Roll { .. }), "at {speed}");
        }
        // A hand grab: 1.08 to 0.7 within 10 ms.
        let d = run(&mut p, &reading(0.7), &s, 1);
        assert!(matches!(d.motion, Motion::Handle { .. }));
    }

    #[test]
    fn a_short_dropout_keeps_the_speed() {
        let s = settings(Mode::Relative);
        let mut p = on_record(&s);
        run(&mut p, &reading(1.0), &s, 20);
        let d = run(&mut p, &silent(), &s, 2);
        assert_eq!(d.motion, Motion::Roll { speed: 1.0 });
        // Back: the reading counts again after 10 ms.
        let d = run(&mut p, &reading(0.97), &s, 1);
        assert_eq!(d.motion, Motion::Roll { speed: 1.0 });
        let d = run(&mut p, &reading(0.99), &s, 2);
        assert_eq!(d.motion, Motion::Roll { speed: 0.99 });
    }

    #[test]
    fn a_lifted_needle_continues_or_stops_after_the_grace() {
        for lost in [LostSignal::Continue, LostSignal::Stop] {
            let s = Settings {
                lost,
                ..settings(Mode::Relative)
            };
            let mut p = on_record(&s);
            run(&mut p, &reading(1.0), &s, 20);
            let grace = (GRACE_S / DT) as usize;
            let d = run(&mut p, &silent(), &s, grace - 1);
            assert_eq!(
                d.motion,
                Motion::Roll { speed: 1.0 },
                "{lost:?} in the grace"
            );
            let d = run(&mut p, &silent(), &s, 4);
            match lost {
                LostSignal::Continue => {
                    assert_eq!(d.motion, Motion::Roll { speed: 1.0 });
                    assert!(p.status().coasting);
                }
                LostSignal::Stop => {
                    assert_eq!(d.motion, Motion::Handle { delta_s: 0.0 });
                    assert!(!p.status().coasting);
                }
            }
            // The needle back on: the record leads again.
            run(&mut p, &reading(1.0), &s, 20);
            assert!(!p.status().coasting);
        }
    }

    #[test]
    fn a_platter_that_stopped_stops_the_deck() {
        let s = settings(Mode::Relative);
        let mut p = on_record(&s);
        run(&mut p, &reading(1.0), &s, 20);
        for i in 0..40 {
            let speed = 1.0 - f64::from(i) / 40.0;
            run(&mut p, &reading(speed.max(0.02)), &s, 1);
        }
        let d = run(&mut p, &silent(), &s, 60);
        assert_eq!(d.motion, Motion::Handle { delta_s: 0.0 });
        assert!(!p.status().coasting);
    }

    #[test]
    fn no_signal_from_the_start_holds_the_deck() {
        let s = settings(Mode::Relative);
        let mut p = on_record(&s);
        let d = run(&mut p, &silent(), &s, 3);
        assert_eq!(d.motion, Motion::Handle { delta_s: 0.0 });
    }

    #[test]
    fn internal_mode_leaves_the_deck_alone() {
        let s = settings(Mode::Internal);
        let mut p = on_record(&s);
        assert_eq!(run(&mut p, &reading(1.0), &s, 5), free());
    }

    fn locked(pitch: f64, record_s: f64) -> Reading {
        Reading {
            record_s: Some(record_s),
            ..reading(pitch)
        }
    }

    /// Blocks of a lift: half a second, over `NEEDLE_LIFT_S`.
    fn lift_blocks() -> usize {
        (0.5 / DT) as usize
    }

    /// A record playing at normal speed under an absolute deck that moves
    /// as the policy drives it.
    struct Turntable {
        p: Policy,
        s: Settings,
        synced: bool,
        /// The needle's place, in seconds of record.
        needle: f64,
        /// The deck's playhead.
        deck: f64,
        seeks: Vec<f64>,
    }

    impl Turntable {
        fn new(s: Settings, synced: bool) -> Self {
            Turntable {
                p: on_record(&s),
                s,
                synced,
                needle: 60.0,
                deck: 60.0,
                seeks: Vec::new(),
            }
        }

        fn block(&mut self, r: &Reading) {
            let view = DeckView {
                position_s: Some(self.deck),
                synced: self.synced,
                ..DeckView::default()
            };
            let drive;
            (self.p, drive) = self.p.step(r, &view, &self.s, DT);
            self.block_motion(drive.motion);
            match drive.correction {
                Correction::Seek(to) => {
                    self.seeks.push(to);
                    self.deck = to;
                }
                Correction::Nudge(by) => self.deck += by,
                Correction::None => {}
            }
        }

        /// Moves the deck by `motion` (one block).
        fn block_motion(&mut self, motion: Motion) {
            self.deck += match motion {
                Motion::Roll { speed } => speed * DT,
                Motion::Synced { bend } => bend * DT,
                Motion::Handle { delta_s } => delta_s,
                Motion::Free => 0.0,
            };
        }

        /// `seconds` with the needle in the groove.
        fn play(&mut self, seconds: f64) {
            for _ in 0..(seconds / DT).round() as usize {
                self.block(&locked(1.0, self.needle));
                self.needle += DT;
            }
        }

        /// `seconds` without the code (the needle in the air, or dust).
        fn silence(&mut self, seconds: f64) {
            for _ in 0..(seconds / DT).round() as usize {
                self.block(&silent());
            }
        }

        /// `seconds` of loud noise: bits arrive, none of the code's.
        fn crackle(&mut self, seconds: f64) {
            for _ in 0..(seconds / DT).round() as usize {
                self.block(&reading(1.0));
            }
        }

        /// How far the deck is from where the needle puts it.
        fn off(&self) -> f64 {
            self.deck - self.needle
        }
    }

    #[test]
    fn a_needle_lifted_and_put_down_elsewhere_is_a_move() {
        // Case (a): half a second in the air, 20 s further in (or back).
        for (synced, lost, by) in [
            (false, LostSignal::Continue, 20.0),
            (false, LostSignal::Stop, -30.0),
            (true, LostSignal::Continue, 20.0),
            (true, LostSignal::Stop, -30.0),
        ] {
            let mut t = Turntable::new(
                Settings {
                    lost,
                    ..settings(Mode::Absolute)
                },
                synced,
            );
            t.play(1.0);
            let lifted_at = t.needle;
            t.silence(0.5);
            t.needle = lifted_at + by;
            t.play(0.5);
            let case = format!("synced {synced} {lost:?} by {by}");
            assert_eq!(t.seeks.len(), 1, "{case}: {:?}", t.seeks);
            assert!(t.off().abs() < 0.01, "{case}: off {}", t.off());
        }
    }

    #[test]
    fn a_skip_without_a_lift_is_ignored_and_the_deck_plays_on() {
        // Case (b): the needle jumps grooves on its own, forward or back,
        // the code never missing for long: one groove (1.8 s), several (9
        // s), or far (40 s).
        for synced in [false, true] {
            for by in [1.8, -1.8, 9.0, -40.0] {
                let mut t = Turntable::new(settings(Mode::Absolute), synced);
                t.play(1.0);
                let deck = t.deck;
                t.needle += by;
                t.play(1.0);
                let case = format!("synced {synced} by {by}");
                assert!(t.seeks.is_empty(), "{case}: {:?}", t.seeks);
                assert!(
                    (t.deck - deck - 1.0).abs() < 0.01,
                    "{case}: the deck moved {} in 1 s",
                    t.deck - deck
                );
                // It goes on playing, the skip kept, no nudges back.
                let deck = t.deck;
                t.play(2.0);
                assert!((t.deck - deck - 2.0).abs() < 0.01, "{case}");
                assert!((t.off() + by).abs() < 0.02, "{case}: off {}", t.off());
                // A real move after it still lands at the needle.
                t.silence(0.5);
                t.needle += 25.0;
                t.play(0.5);
                assert!(t.off().abs() < 0.01, "{case}: then off {}", t.off());
            }
        }
    }

    #[test]
    fn a_short_dropout_before_a_jump_is_not_a_lift() {
        // Case (c): dust, 0.1 s without the code, the needle 20 s away.
        for synced in [false, true] {
            let mut t = Turntable::new(settings(Mode::Absolute), synced);
            t.play(1.0);
            let deck = t.deck;
            t.silence(0.1);
            t.needle += 20.0;
            t.play(1.0);
            assert!(t.seeks.is_empty(), "synced {synced}: {:?}", t.seeks);
            assert!((t.deck - deck - 1.1).abs() < 0.02, "synced {synced}");
        }
    }

    #[test]
    fn a_quick_lift_counts_the_crackle_of_the_needle_leaving_and_landing() {
        // Measured on the User's quick lifts: 0.33 to 0.46 s without the
        // code, of which only 0.15 to 0.25 s silent; the needle leaving and
        // landing crackles. Put down near either end of the side, the deck
        // stayed where it was.
        for (leaving_s, silent_s, landing_s) in
            [(0.05, 0.25, 0.04), (0.1, 0.15, 0.07), (0.07, 0.2, 0.1)]
        {
            for by in [20.0, -30.0] {
                let mut t = Turntable::new(settings(Mode::Absolute), false);
                t.play(1.0);
                t.crackle(leaving_s);
                t.silence(silent_s);
                t.crackle(landing_s);
                t.needle += by;
                t.play(0.5);
                let case = format!("{leaving_s} + {silent_s} + {landing_s} s by {by}");
                assert_eq!(t.seeks.len(), 1, "{case}: {:?}", t.seeks);
                assert!(t.off().abs() < 0.01, "{case}: off {}", t.off());
            }
        }
    }

    #[test]
    fn a_knock_with_a_short_silence_in_it_is_not_a_lift() {
        // The needle shaken for longer than a lift takes, off the record
        // for a moment only: the jump it lands with is a skip.
        let mut t = Turntable::new(settings(Mode::Absolute), false);
        t.play(1.0);
        t.crackle(0.3);
        t.silence(0.04);
        t.crackle(0.1);
        t.needle += 9.0;
        t.play(1.0);
        assert!(t.seeks.is_empty(), "{:?}", t.seeks);
    }

    #[test]
    fn a_needle_put_back_near_where_it_was_places_the_deck() {
        // Case (d): a second in the air, put back on the groove it left
        // (up to a revolution off): the deck, played on (Continue) or
        // stopped (Stop), goes to the needle.
        for lost in [LostSignal::Continue, LostSignal::Stop] {
            for back in [0.0, 1.0, -0.4, -1.5] {
                let mut t = Turntable::new(
                    Settings {
                        lost,
                        ..settings(Mode::Absolute)
                    },
                    false,
                );
                t.play(1.0);
                let lifted_at = t.needle;
                t.silence(1.0);
                t.needle = lifted_at + back;
                t.play(1.0);
                assert!(t.off().abs() < 0.01, "{lost:?} {back}: off {}", t.off());
            }
        }
    }

    #[test]
    fn a_longer_drop_distance_lets_an_adaptive_deck_play_on_near_its_place() {
        // The distance set to 2 s: a needle put down nearer than that to
        // the deck's place leaves an adaptive deck playing, without a seek.
        for lost in [LostSignal::Continue, LostSignal::Stop] {
            for back in [0.0, 1.0] {
                let mut t = Turntable::new(
                    Settings {
                        lost,
                        needle: NeedleMap::Adaptive,
                        tuning: Tuning {
                            needle_move_s: 2.0,
                            ..Tuning::default()
                        },
                        ..settings(Mode::Absolute)
                    },
                    false,
                );
                t.play(1.0);
                let lifted_at = t.needle;
                t.silence(1.0);
                assert_eq!(t.p.status().coasting, lost == LostSignal::Continue);
                let deck = t.deck;
                t.needle = lifted_at + back;
                t.play(1.0);
                let case = format!("{lost:?} back {back}");
                assert!(t.seeks.is_empty(), "{case}: {:?}", t.seeks);
                // Under half a second off (the grace the deck played on
                // after a stop) it is nudged back, as in the groove.
                let moved = t.deck - deck;
                assert!((moved - 1.0).abs() <= DROP_S, "{case}: moved {moved}");
            }
        }
    }

    #[test]
    fn an_exact_deck_is_placed_at_the_needle_at_any_distance_without_sliding() {
        // Put back 1.8 s off with the distance at 2 s, or 0.17 s and 0.42 s
        // off: the deck is silent from the code's read until it is placed,
        // by a seek, never by moving through the audio.
        for back in [1.8, 0.17, -0.42, -1.75] {
            for lost in [LostSignal::Continue, LostSignal::Stop] {
                let s = Settings {
                    lost,
                    tuning: Tuning {
                        needle_move_s: 2.0,
                        ..Tuning::default()
                    },
                    ..settings(Mode::Absolute)
                };
                let mut t = Turntable::new(s, false);
                t.play(1.0);
                let lifted_at = t.needle;
                t.silence(1.0);
                t.needle = lifted_at + back;
                let case = format!("{lost:?} back {back}");
                let (mut placed, mut landed) = (false, false);
                for _ in 0..(1.0 / DT) as usize {
                    let view = DeckView {
                        position_s: Some(t.deck),
                        ..DeckView::default()
                    };
                    let (q, drive) = t.p.step(&locked(1.0, t.needle), &view, &t.s, DT);
                    t.p = q;
                    // Stop: silent. Continue: it plays on until the code
                    // reads, then is silent. Never a slide.
                    let still = drive.motion == Motion::Handle { delta_s: 0.0 };
                    let coasts = matches!(drive.motion, Motion::Roll { .. });
                    let seeks = matches!(drive.correction, Correction::Seek(_));
                    let ended = landed && t.p.landing.is_none();
                    if !placed && !seeks && !ended {
                        assert!(
                            still || (coasts && lost == LostSignal::Continue),
                            "{case}: {drive:?}"
                        );
                    }
                    landed |= t.p.landing.is_some();
                    if let Correction::Seek(to) = drive.correction {
                        assert!(!placed, "{case}: seeks twice");
                        (placed, t.deck) = (true, to);
                    } else if landed && t.p.landing.is_none() {
                        // Placed, by a seek or by the needle reaching the
                        // deck's place on its own.
                        placed = true;
                        t.block_motion(drive.motion);
                    }
                    t.needle += DT;
                }
                assert!(placed, "{case}");
                assert!(t.off().abs() < 0.01, "{case}: off {}", t.off());
            }
        }
    }

    #[test]
    fn an_adaptive_deck_handled_moves_with_the_record_one_to_one() {
        let s = Settings {
            needle: NeedleMap::Adaptive,
            ..settings(Mode::Absolute)
        };
        let view = DeckView {
            position_s: Some(100.0),
            end_s: Some(300.0),
            ..deck()
        };
        let mut p = on_record(&s);
        let mut record = 200.0;
        // Placed by the first read, then turned slowly by hand.
        for _ in 0..(0.5 / DT) as usize {
            (p, _) = p.step(&locked(1.0, record), &view, &s, DT);
            record += DT;
        }
        for _ in 0..10 {
            let (q, drive) = p.step(&locked(0.3, record), &view, &s, DT);
            p = q;
            record += 0.3 * DT;
            if let Motion::Handle { delta_s } = drive.motion {
                assert!((delta_s - 0.3 * DT).abs() < 1e-9, "{delta_s}");
            }
        }
    }

    #[test]
    fn an_exact_needle_past_the_tracks_end_is_shown() {
        let s = settings(Mode::Absolute);
        let mut view = DeckView {
            position_s: Some(100.0),
            end_s: Some(300.0),
            ..deck()
        };
        let mut p = on_record(&s);
        run(&mut p, &locked(1.0, 100.0), &s, 5);
        assert_eq!(p.status().past_end_s, 0.0);
        view.position_s = Some(300.0);
        for _ in 0..20 {
            (p, _) = p.step(&locked(1.0, 400.0), &view, &s, DT);
        }
        assert!(p.status().past_end_s > 50.0);
        // Adaptive spreads the side over the track: never past its end.
        let s = Settings {
            needle: NeedleMap::Adaptive,
            ..s
        };
        let mut p = on_record(&s);
        for _ in 0..20 {
            (p, _) = p.step(&locked(1.0, 400.0), &view, &s, DT);
        }
        assert_eq!(p.status().past_end_s, 0.0);
    }

    #[test]
    fn a_lift_counts_when_long_enough_and_far_enough() {
        let t = &Tuning::default();
        assert!(lifted_elsewhere(0.5, Some(10.0), 30.0, t));
        assert!(lifted_elsewhere(
            NEEDLE_LIFT_S,
            Some(10.0),
            10.0 - NEEDLE_MOVE_S,
            t
        ));
        assert!(!lifted_elsewhere(0.2, Some(10.0), 30.0, t), "too short");
        assert!(
            !lifted_elsewhere(2.0, Some(10.0), 10.4, t),
            "where the deck is"
        );
        assert!(lifted_elsewhere(0.5, None, 10.0, t), "no read before");
    }

    #[test]
    fn absolute_mode_nudges_small_errors_once_per_nudge() {
        let s = settings(Mode::Absolute);
        let mut p = on_record(&s);
        run(&mut p, &locked(1.0, 10.0), &s, 20);
        let (next, drive) = p.step(&locked(1.0, 10.1), &deck(), &s, DT);
        assert!(matches!(drive.correction, Correction::Nudge(error) if (error - 0.1).abs() < 1e-9));
        let (_, drive) = next.step(&locked(1.0, 10.1), &deck(), &s, DT);
        assert_eq!(drive.correction, Correction::None, "waits for the nudge");
    }

    #[test]
    fn a_needle_drop_is_taken_once_the_reads_agree() {
        let s = Settings {
            lead_in_s: 2.0,
            ..settings(Mode::Absolute)
        };
        let mut p = on_record(&s);
        run(&mut p, &locked(1.0, 12.0), &s, 20);
        // One lone bad read: ignored.
        let drive;
        (p, drive) = p.step(&locked(1.0, 100.0), &deck(), &s, DT);
        assert_eq!(drive.correction, Correction::None);
        let drive;
        (p, drive) = p.step(&locked(1.0, 12.0), &deck(), &s, DT);
        assert_eq!(drive.correction, Correction::None);
        // A real drop: the needle lifted, then reads that advance with the
        // speed.
        run(&mut p, &silent(), &s, lift_blocks());
        let mut seek = None;
        for block in 0..12 {
            let at = 100.0 + f64::from(block) * DT;
            let drive;
            (p, drive) = p.step(&locked(1.0, at), &deck(), &s, DT);
            if let Correction::Seek(to) = drive.correction {
                seek = Some((block, to));
                break;
            }
        }
        let (block, to) = seek.expect("the drop was taken");
        assert!(
            f64::from(block) * DT >= DROP_CONFIRM_S - 1e-9,
            "after 20 ms"
        );
        assert!((to - (98.0 + f64::from(block) * DT)).abs() < 1e-9, "{to}");
        assert_eq!(
            p.status().mode,
            Mode::Absolute,
            "its own seek keeps the mode"
        );
        let (p, _) = p.step(&locked(1.0, to + 2.0), &deck(), &s, DT);
        assert_eq!(p.status().mode, Mode::Absolute);
    }

    #[test]
    fn only_the_user_changes_the_mode_not_a_jump_in_the_app_nor_the_label() {
        for synced in [false, true] {
            let s = settings(Mode::Absolute);
            let mut p = on_record(&s);
            let at = |position_s| DeckView {
                position_s: Some(position_s),
                synced,
                ..deck()
            };
            let mut record = 10.0;
            for _ in 0..5 {
                let (q, _) = p.step(&locked(1.0, record), &at(record), &s, DT);
                p = q;
                record += DT;
            }
            // A jump in the app to 40 s (it lands a block later): absolute
            // stays, and the deck is put back at the needle.
            let jumped = DeckView {
                user_jumped: true,
                ..at(record)
            };
            let (q, _) = p.step(&locked(1.0, record), &jumped, &s, DT);
            p = q;
            let back = (0..20).find_map(|_| {
                record += DT;
                let (q, drive) = p.step(&locked(1.0, record), &at(40.0), &s, DT);
                p = q;
                match drive.correction {
                    Correction::Seek(to) => Some(to),
                    _ => None,
                }
            });
            assert!(
                back.is_some_and(|to| (to - record).abs() < 1e-9),
                "synced {synced}: {back:?} vs {record}"
            );
            assert_eq!(p.status().mode, Mode::Absolute);
            // Near the label: absolute stays, the needle's position (the
            // end groove loops) is not followed.
            let label = Reading {
                past_safe: true,
                ..locked(1.0, 700.0)
            };
            for _ in 0..20 {
                let (q, drive) = p.step(&label, &at(10.0), &s, DT);
                p = q;
                assert_eq!(drive.correction, Correction::None);
            }
            assert_eq!(p.status().mode, Mode::Absolute);
        }
        // The User's choice is taken at once.
        let mut p = on_record(&settings(Mode::Absolute));
        let (q, _) = p.step(&locked(1.0, 10.0), &deck(), &settings(Mode::Relative), DT);
        p = q;
        assert_eq!(p.status().mode, Mode::Relative);
        let (q, _) = p.step(&locked(1.0, 10.0), &deck(), &settings(Mode::Absolute), DT);
        assert_eq!(q.status().mode, Mode::Absolute);
    }

    #[test]
    fn past_the_tracks_end_an_absolute_deck_waits_at_its_end() {
        let s = settings(Mode::Absolute);
        let at_end = DeckView {
            position_s: Some(120.0),
            end_s: Some(120.0),
            ..deck()
        };
        let mut p = on_record(&s);
        for i in 0..40 {
            let (q, drive) = p.step(&locked(1.0, 130.0 + f64::from(i) * DT), &at_end, &s, DT);
            p = q;
            assert_eq!(drive.correction, Correction::None, "block {i}");
        }
        // A needle further in than the track, the deck elsewhere: it goes
        // to the end, not past it.
        let mut p = on_record(&s);
        let inside = DeckView {
            end_s: Some(120.0),
            ..deck()
        };
        let seek = (0..40).find_map(|i| {
            let (q, drive) = p.step(&locked(1.0, 130.0 + f64::from(i) * DT), &inside, &s, DT);
            p = q;
            match drive.correction {
                Correction::Seek(to) => Some(to),
                _ => None,
            }
        });
        assert_eq!(seek, Some(120.0));
        assert_eq!(p.status().mode, Mode::Absolute);
    }

    #[test]
    fn the_needle_maps_to_the_track_by_time_or_by_share() {
        let map =
            |record_s, end_s| needle_to_track(record_s, 0.0, 600.0, end_s, NeedleMap::Adaptive);
        // Halfway across the side is halfway through the track.
        assert!((map(300.0, Some(360.0)) - 180.0).abs() < 1e-9);
        // A track longer than the side is spread the same way.
        assert!((map(300.0, Some(900.0)) - 450.0).abs() < 1e-9);
        assert!((map(150.0, Some(120.0)) - 30.0).abs() < 1e-9);
        // Clamped to the track.
        assert_eq!(map(-5.0, Some(360.0)), 0.0);
        assert_eq!(map(700.0, Some(360.0)), 360.0);
        // No known length: by time.
        assert_eq!(map(300.0, None), 300.0);
        assert_eq!(map(300.0, Some(0.0)), 300.0);
        // By time: the record's time, the lead-in off, up to the end.
        let time = |record_s, end_s| needle_to_track(record_s, 2.0, 600.0, end_s, NeedleMap::Exact);
        assert_eq!(time(300.0, Some(360.0)), 298.0);
        assert_eq!(time(500.0, Some(360.0)), 360.0);
        assert_eq!(time(500.0, None), 498.0);
        // The lead-in is not part of the side's share.
        let lead = needle_to_track(2.0 + 299.0, 2.0, 600.0, Some(100.0), NeedleMap::Adaptive);
        assert!((lead - 50.0).abs() < 1e-9, "{lead}");
    }

    #[test]
    fn a_deck_placed_by_share_seeks_on_needle_drops_only_and_stays_absolute() {
        let s = Settings {
            needle: NeedleMap::Adaptive,
            ..settings(Mode::Absolute)
        };
        let mut view = DeckView {
            position_s: Some(0.0),
            end_s: Some(300.0),
            ..deck()
        };
        let mut p = on_record(&s);
        let mut record = 300.0;
        let mut seeks = Vec::new();
        // The first read places it; then 10 s of play at the platter's
        // speed, the deck moving one second a second (half the share's).
        for _ in 0..(10.0 / DT) as usize {
            let (q, drive) = p.step(&locked(1.0, record), &view, &s, DT);
            p = q;
            match drive.correction {
                Correction::Seek(to) => {
                    seeks.push(to);
                    view.position_s = Some(to);
                }
                Correction::Nudge(n) => panic!("nudged {n}"),
                Correction::None => {}
            }
            record += DT;
            view.position_s = view.position_s.map(|x| x + DT);
        }
        assert_eq!(seeks.len(), 1, "{seeks:?}");
        assert!((seeks[0] - 150.0).abs() < 0.1, "{seeks:?}");
        // A needle lifted near 310 s of the record, the deck at 160 s, and
        // dropped at 450 of 600: 140 of the 290 s left on the side, so as
        // much of the 140 s left of the track.
        run(&mut p, &silent(), &s, lift_blocks());
        record = 450.0;
        let seek = (0..20).find_map(|_| {
            let (q, drive) = p.step(&locked(1.0, record), &view, &s, DT);
            p = q;
            record += DT;
            match drive.correction {
                Correction::Seek(to) => Some(to),
                _ => None,
            }
        });
        assert!(seek.is_some_and(|to| (to - 227.6).abs() < 0.5), "{seek:?}");
        assert_eq!(p.status().mode, Mode::Absolute);
        // Relative and internal ignore the needle's position.
        for mode in [Mode::Relative, Mode::Internal] {
            let s = Settings { mode, ..s };
            let mut p = on_record(&s);
            for _ in 0..20 {
                let (q, drive) = p.step(&locked(1.0, 450.0), &view, &s, DT);
                p = q;
                assert_eq!(drive.correction, Correction::None, "{mode:?}");
            }
        }
    }

    #[test]
    fn an_adaptive_drop_counts_from_the_groove_left_and_the_playhead() {
        // A 600 s side and a 300 s track; the needle left at 100 s and the
        // deck is at 200 s (a hot cue took it there).
        let to = |record_s| adapted(record_s, (100.0, 200.0), (0.0, 600.0), 300.0);
        assert!((to(100.0) - 200.0).abs() < 1e-9, "the same groove");
        assert!((to(50.0) - 100.0).abs() < 1e-9, "half way back");
        assert!((to(350.0) - 250.0).abs() < 1e-9, "half way on");
        // The ends are the track's, from any groove and playhead.
        for left in [(0.0, 200.0), (4.0, 290.0), (300.0, 10.0), (600.0, 150.0)] {
            let to = |record_s| adapted(record_s, left, (0.0, 600.0), 300.0);
            assert_eq!(to(0.0), 0.0, "{left:?}");
            assert!(to(5.0) < 3.0, "{left:?}");
            assert_eq!(to(600.0), 300.0, "{left:?}");
            assert!(to(595.0) > 297.0, "{left:?}");
            // Further in is never further back, the ends aside.
            let places: Vec<f64> = (10..=590).map(|r| to(f64::from(r))).collect();
            assert!(places.windows(2).all(|w| w[0] <= w[1]), "{left:?}");
            assert!(places.iter().all(|p| (0.0..=300.0).contains(p)), "{left:?}");
        }
    }

    #[test]
    fn a_handled_absolute_deck_reanchors_its_scratch() {
        let s = settings(Mode::Absolute);
        let p = on_record(&s);
        // Slow forward: handled. The record says 10.2, the deck 10.0.
        let (_, d) = p.step(&locked(0.2, 10.2), &deck(), &s, DT);
        match d.motion {
            Motion::Handle { delta_s } => assert!((delta_s - (0.2 * DT + 0.2)).abs() < 1e-9),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_synced_rolling_deck_is_held_inside_the_margin() {
        let s = settings(Mode::Relative);
        let mut p = on_record(&s);
        let synced = DeckView {
            synced: true,
            ..deck()
        };
        let mut last = free();
        for _ in 0..400 {
            (p, last) = p.step(&reading(1.0), &synced, &s, DT);
        }
        assert_eq!(last.motion, Motion::Synced { bend: 1.0 });
    }

    #[test]
    fn a_synced_platter_that_stopped_starts_again_on_the_clock() {
        let s = settings(Mode::Relative);
        let mut p = on_record(&s);
        let synced = DeckView {
            synced: true,
            ..deck()
        };
        let mut last = free();
        for _ in 0..400 {
            (p, last) = p.step(&reading(1.0), &synced, &s, DT);
        }
        // The hand slows it down (followed beyond the margin) to a stop.
        for i in 0..60 {
            let speed = 1.0 - f64::from(i) / 60.0;
            (p, last) = p.step(&reading(speed.max(0.02)), &synced, &s, DT);
        }
        assert!(p.status().following || matches!(last.motion, Motion::Handle { .. }));
        for _ in 0..60 {
            (p, _) = p.step(&silent(), &synced, &s, DT);
        }
        assert!(!p.status().following, "a stop ends the push");
        // Up to speed again: a start, held on the clock.
        let mut bends = Vec::new();
        for _ in 0..100 {
            (p, last) = p.step(&reading(1.0), &synced, &s, DT);
            if let Motion::Synced { bend } = last.motion {
                bends.push(bend);
            }
        }
        assert!(!bends.is_empty(), "{last:?}");
        assert!(
            bends.iter().all(|b| (b - 1.0).abs() < f64::EPSILON),
            "{bends:?}"
        );
    }
}
