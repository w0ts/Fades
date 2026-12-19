use std::time::{Duration, Instant};

use fades_engine::DeckCommand;

pub fn bend_factor(sensitivity: f64) -> f64 {
    0.1 + 1.8 * sensitivity.clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bend {
    pub spin: f64,
    pub nudge: f64,
}

pub const IDLE: Duration = Duration::from_millis(150);
/// How long the deck has to report that the wheel holds it. Past that, a
/// turn takes it again: a track loaded under the hand lets go of it.
const RETAKE: Duration = Duration::from_millis(100);

/// Track seconds one turn moves a playing track when nudging, as a CD
/// player's jog does: a turn a second plays 8 % faster while it lasts.
pub const BEND_SECONDS_PER_TURN: f64 = 0.08;
/// The most a nudge bends the speed, as a share of normal speed.
pub const MAX_BEND: f64 = 0.10;
/// How much bend a nudge may take at once after a rest, in time at
/// [`MAX_BEND`]: turns read together in one frame share it.
const BEND_BURST: Duration = Duration::from_millis(50);

/// The nudge factor for `seconds` of a turn (as scaled by the scratch
/// setting, `seconds_per_turn`): [`BEND_SECONDS_PER_TURN`] a turn, times
/// the nudge sensitivity.
pub fn nudge_scale(sensitivity: f64, seconds_per_turn: f64) -> f64 {
    bend_factor(sensitivity) * BEND_SECONDS_PER_TURN / seconds_per_turn.max(1e-3)
}

/// Beats in a bar: what a scan of a playing deck moves by.
const BAR: f64 = 4.0;
/// The shortest time between two moves of a scan: each is heard, and has
/// landed before the next one is asked for.
pub const SCAN_STEP: Duration = Duration::from_millis(120);
/// A wheel at rest this long starts a new scan: the part of a bar left over
/// is forgotten.
const SCAN_REST: Duration = Duration::from_secs(1);

/// Turns of the wheel on their way to whole bars (`Jog::scan`).
#[derive(Debug, Clone, Copy, Default)]
struct Scan {
    beats: f64,
    turned: Option<Instant>,
    moved: Option<Instant>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Jog {
    pub turntable: bool,
    touched: bool,
    idle_scratch: Option<Instant>,
    /// When the wheel last took the deck.
    taken: Option<Instant>,
    spinning: Option<Instant>,
    /// Bend seconds a nudge may still take, and when that was last counted.
    bend_room: f64,
    bend_at: Option<Instant>,
    /// The deck position a search started from and the target it was sent
    /// to (see [`Jog::search`]).
    searched: Option<(f64, f64)>,
    scan: Scan,
}

impl Jog {
    pub fn new(turntable: bool) -> Self {
        Self {
            turntable,
            ..Self::default()
        }
    }

    pub fn touch(&mut self, down: bool) -> DeckCommand {
        // Only a wheel really let go spins on: a release with no touch
        // before (the touch switched off) leaves the turns to bend.
        self.spinning = (!down && self.touched).then(Instant::now);
        self.touched = down;
        if down {
            self.idle_scratch = None;
            self.taken = Some(Instant::now());
            DeckCommand::JogStart
        } else {
            DeckCommand::ScratchEnd
        }
    }

    pub fn turn(
        &mut self,
        seconds: f64,
        bend: Bend,
        playing: bool,
        scratching: bool,
        now: Instant,
    ) -> Vec<DeckCommand> {
        if self.touched {
            self.hold(seconds, scratching, now)
        } else if playing && !scratching {
            let spin = !self.touched
                && self
                    .spinning
                    .is_some_and(|last| now.saturating_duration_since(last) < IDLE);
            self.spinning = spin.then_some(now);
            let moved = if spin {
                seconds * bend.spin
            } else {
                self.capped_bend(seconds * bend.nudge, now)
            };
            vec![DeckCommand::Nudge(moved)]
        } else if !playing {
            if self.idle_scratch.replace(now).is_none() {
                self.taken = None;
            }
            self.hold(seconds, scratching, now)
        } else {
            Vec::new()
        }
    }

    /// Moves a playing deck by `seconds`, held to the speed the ring is.
    pub fn nudge(&mut self, seconds: f64, now: Instant) -> DeckCommand {
        DeckCommand::Nudge(self.capped_bend(seconds, now))
    }

    /// Moves the deck the wheel holds, taking it first when it does not
    /// hold it yet or any more.
    fn hold(&mut self, seconds: f64, scratching: bool, now: Instant) -> Vec<DeckCommand> {
        let reported = scratching
            || self
                .taken
                .is_some_and(|at| now.saturating_duration_since(at) < RETAKE);
        let mut out = Vec::new();
        if self.taken.is_none() || !reported {
            self.taken = Some(now);
            out.push(DeckCommand::JogStart);
        }
        out.push(DeckCommand::ScratchMove(seconds));
        out
    }

    /// `wanted` seconds of nudge, held to [`MAX_BEND`] of the time passed
    /// (with up to [`BEND_BURST`] of it at once after a rest).
    fn capped_bend(&mut self, wanted: f64, now: Instant) -> f64 {
        if !wanted.is_finite() {
            return 0.0;
        }
        let burst = MAX_BEND * BEND_BURST.as_secs_f64();
        let refill = self.bend_at.map_or(burst, |at| {
            MAX_BEND * now.saturating_duration_since(at).as_secs_f64()
        });
        let room = (self.bend_room + refill).min(burst);
        let moved = wanted.clamp(-room, room);
        self.bend_room = room - moved.abs();
        self.bend_at = Some(now);
        moved
    }

    /// Whether the deck is held under the jog: its top touched, or an
    /// untouched scrub of a stopped deck going on.
    pub fn holds(&self) -> bool {
        self.touched || self.idle_scratch.is_some()
    }

    /// Where a search of `seconds` takes the playhead: on from
    /// `position_s`, the deck's position as last reported, or on from the
    /// previous search's target while the deck has reported no new
    /// position since (the turns read in one frame all see one report).
    pub fn search(&mut self, position_s: f64, seconds: f64) -> f64 {
        let from = match self.searched {
            Some((seen, target)) if seen.to_bits() == position_s.to_bits() => target,
            _ => position_s,
        };
        let target = (from + seconds).max(0.0);
        self.searched = Some((position_s, target));
        target
    }

    /// Scans a playing deck: `beats` of a turn are added up, and the deck
    /// moves by the whole bars `scanned` gives, so it stays on the beat and
    /// on the bar.
    pub fn scan(&mut self, beats: f64, now: Instant) {
        let rested = self
            .scan
            .turned
            .is_none_or(|at| now.saturating_duration_since(at) >= SCAN_REST);
        let before = if rested { 0.0 } else { self.scan.beats };
        self.scan.beats = before + beats;
        self.scan.turned = Some(now);
    }

    /// The beats a scan moves the deck by now, if any: whole bars, within
    /// the beats there are `behind` and `ahead` of the playhead.
    pub fn scanned(&mut self, behind: f64, ahead: f64, now: Instant) -> Option<f64> {
        let soon = self
            .scan
            .moved
            .is_some_and(|at| now.saturating_duration_since(at) < SCAN_STEP);
        if soon || !self.scans() {
            return None;
        }
        let whole = |beats: f64| (beats / BAR).trunc() * BAR;
        let wanted = whole(self.scan.beats);
        self.scan.beats -= wanted;
        self.scan.moved = Some(now);
        let beats = wanted.clamp(-whole(behind.max(0.0)), whole(ahead.max(0.0)));
        (beats.abs() >= BAR).then_some(beats)
    }

    /// The deck stopped, or its grid went: what was turned does not move it
    /// once it plays again.
    pub fn forget_scan(&mut self) {
        self.scan = Scan::default();
    }

    /// Whether a scan still has a bar or more to move the deck by.
    pub fn scans(&self) -> bool {
        self.scan.beats.abs() >= BAR
    }

    pub fn tick(&mut self, now: Instant) -> (Option<DeckCommand>, bool) {
        match self.idle_scratch {
            Some(since) if now.duration_since(since) >= IDLE => {
                self.idle_scratch = None;
                (Some(DeckCommand::ScratchEnd), false)
            }
            Some(_) => (None, true),
            None => (None, false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(non_snake_case)]
    fn B(f: f64) -> Bend {
        Bend { spin: f, nudge: f }
    }

    fn is(cmds: &[DeckCommand], names: &[&str]) -> bool {
        let got: Vec<String> = cmds
            .iter()
            .map(|c| format!("{c:?}").split('(').next().unwrap().to_owned())
            .collect();
        got == names
    }

    #[test]
    fn jog_mode_holds_a_playing_track_under_the_hand() {
        let now = Instant::now();
        let mut jog = Jog::new(false);
        assert!(matches!(jog.touch(true), DeckCommand::JogStart));
        assert!(is(
            &jog.turn(0.1, B(0.5), true, true, now),
            &["ScratchMove"]
        ));
        assert!(matches!(jog.touch(false), DeckCommand::ScratchEnd));
        assert!(matches!(jog.touch(true), DeckCommand::JogStart));
        assert!(is(
            &jog.turn(0.1, B(0.5), false, true, now),
            &["ScratchMove"]
        ));
    }

    #[test]
    fn turntable_mode_scratches_while_playing() {
        let now = Instant::now();
        let mut jog = Jog::new(true);
        assert!(matches!(jog.touch(true), DeckCommand::JogStart));
        assert!(is(
            &jog.turn(0.1, B(0.5), true, true, now),
            &["ScratchMove"]
        ));
        jog.touch(false);
        assert!(is(&jog.turn(0.1, B(0.5), true, false, now), &["Nudge"]));
    }

    #[test]
    fn sensitivity_maps_to_the_bend_factor() {
        assert!(
            (bend_factor(0.5) - 1.0).abs() < 1e-9,
            "the default follows the wheel"
        );
        assert!((bend_factor(0.0) - 0.1).abs() < 1e-9);
        assert!((bend_factor(1.0) - 1.9).abs() < 1e-9);
    }

    #[test]
    fn a_wheel_let_go_spins_and_the_ring_nudges() {
        let bend = Bend {
            spin: 1.0,
            nudge: 0.2,
        };
        let factor = |cmds: Vec<DeckCommand>| match cmds[..] {
            [DeckCommand::Nudge(s)] => s,
            _ => panic!("{cmds:?}"),
        };
        // 0.01 s of a turn: the nudge stays under the bend cap, the spin
        // (a wheel let go) is not capped.
        let mut jog = Jog::new(false);
        let t0 = Instant::now();
        assert!((factor(jog.turn(0.01, bend, true, false, t0)) - 0.002).abs() < 1e-9);
        jog.touch(true);
        jog.touch(false);
        let t1 = Instant::now();
        assert!((factor(jog.turn(0.01, bend, true, false, t1)) - 0.01).abs() < 1e-9);
        let t2 = t1 + IDLE / 2;
        assert!((factor(jog.turn(0.01, bend, true, false, t2)) - 0.01).abs() < 1e-9);
        let later = t2 + IDLE;
        assert!(
            (factor(jog.turn(0.01, bend, true, false, later)) - 0.002).abs() < 1e-9,
            "the wheel stopped: the next turn is a nudge"
        );
    }

    #[test]
    fn a_release_without_a_touch_leaves_the_turns_to_bend() {
        let bend = Bend {
            spin: 1.0,
            nudge: nudge_scale(0.5, 1.8),
        };
        let mut jog = Jog::new(false);
        jog.touch(false);
        let t0 = Instant::now();
        let step = Duration::from_millis(10);
        let moved: f64 = (1..=100)
            .map(|k| nudge_of(&jog.turn(-0.05 * 1.8, bend, true, false, t0 + step * k)))
            .sum();
        assert!(moved < 0.0, "turning back slows down: {moved}");
        assert!(
            moved.abs() <= MAX_BEND + MAX_BEND * BEND_BURST.as_secs_f64() + 1e-9,
            "about {MAX_BEND} s in a second at most, never backwards: {moved}"
        );
    }

    #[test]
    fn nudge_is_scaled() {
        let mut jog = Jog::new(false);
        let cmds = jog.turn(0.01, B(0.25), true, false, Instant::now());
        assert!(matches!(cmds[..], [DeckCommand::Nudge(s)] if (s - 0.0025).abs() < 1e-9));
    }

    fn nudge_of(cmds: &[DeckCommand]) -> f64 {
        match cmds {
            [DeckCommand::Nudge(s)] => *s,
            other => panic!("{other:?}"),
        }
    }

    /// The track seconds nudged by turning the ring of a playing deck at
    /// `turns_per_second` for one second, read in `reads` even steps, at
    /// the default settings (1.8 s per turn, sensitivity 0.5).
    fn nudged_in_a_second(turns_per_second: f64, reads: u32) -> f64 {
        let bend = Bend {
            spin: 1.0,
            nudge: nudge_scale(0.5, 1.8),
        };
        let mut jog = Jog::new(false);
        let t0 = Instant::now();
        let step = Duration::from_secs(1) / reads;
        let turns = turns_per_second / f64::from(reads);
        (1..=reads)
            .map(|k| nudge_of(&jog.turn(turns * 1.8, bend, true, false, t0 + step * k)))
            .sum()
    }

    #[test]
    fn the_ring_bends_the_speed_a_little_like_a_cd_players_jog() {
        assert!((nudge_scale(0.5, 1.8) * 1.8 - BEND_SECONDS_PER_TURN).abs() < 1e-12);
        let normal = nudged_in_a_second(1.0, 500);
        assert!(
            (normal - 0.08).abs() < 1e-9,
            "a turn a second: 8 % faster, got {normal}"
        );
        let slow = nudged_in_a_second(-0.5, 500);
        assert!((slow + 0.04).abs() < 1e-9, "half a turn back: 4 % slower");
        let fast = nudged_in_a_second(5.0, 500);
        let most = MAX_BEND + MAX_BEND * BEND_BURST.as_secs_f64();
        assert!(
            fast <= most + 1e-9 && fast >= MAX_BEND - 1e-9,
            "a fast spin is held to the cap: {fast}"
        );
    }

    #[test]
    fn turns_read_in_one_frame_share_the_bend_cap() {
        let mut jog = Jog::new(false);
        let now = Instant::now();
        let total: f64 = (0..20)
            .map(|_| nudge_of(&jog.turn(0.1, B(1.0), true, false, now)))
            .sum();
        assert!((total - MAX_BEND * BEND_BURST.as_secs_f64()).abs() < 1e-9);
        let frame = now + Duration::from_millis(16);
        let next = nudge_of(&jog.turn(0.1, B(1.0), true, false, frame));
        assert!((next - MAX_BEND * 0.016).abs() < 1e-9, "{next}");
    }

    #[test]
    fn a_search_carries_on_from_its_target_until_the_deck_reports() {
        let mut jog = Jog::new(false);
        assert!((jog.search(10.0, 2.0) - 12.0).abs() < 1e-9);
        assert!(
            (jog.search(10.0, 2.0) - 14.0).abs() < 1e-9,
            "the same report: the turns add up"
        );
        assert!(
            (jog.search(14.0, 2.0) - 16.0).abs() < 1e-9,
            "a new report: on from where the deck is"
        );
        assert!(jog.search(1.0, -5.0).abs() < 1e-9, "not before the start");
    }

    #[test]
    fn a_scan_moves_by_whole_bars_and_loses_nothing_on_the_way() {
        let mut jog = Jog::new(false);
        let t0 = Instant::now();
        let mut moved = Vec::new();
        for k in 0..30 {
            let now = t0 + Duration::from_millis(16) * k;
            jog.scan(1.5, now);
            moved.extend(jog.scanned(1_000.0, 1_000.0, now));
        }
        assert!(moved.len() <= 5, "one every {SCAN_STEP:?}: {moved:?}");
        moved.extend(jog.scanned(1_000.0, 1_000.0, t0 + Duration::from_secs(1)));
        assert!(moved.iter().all(|b| b % BAR == 0.0), "{moved:?}");
        let total: f64 = moved.iter().sum();
        assert!((total - 44.0).abs() < 1e-9, "45 beats turned: {total}");
        assert!(!jog.scans());
    }

    #[test]
    fn a_scan_stays_inside_the_track_on_the_bar() {
        let t0 = Instant::now();
        for (turned, moved) in [(-40.0, Some(-8.0)), (40.0, Some(12.0)), (3.0, None)] {
            let mut jog = Jog::new(false);
            jog.scan(turned, t0);
            assert_eq!(jog.scanned(9.7, 14.2, t0), moved);
        }
        let mut jog = Jog::new(false);
        jog.scan(-40.0, t0);
        assert_eq!(jog.scanned(2.0, 100.0, t0), None, "no bar before it");
    }

    #[test]
    fn a_part_of_a_bar_is_forgotten_after_a_rest() {
        let t0 = Instant::now();
        let mut jog = Jog::new(false);
        jog.scan(3.0, t0);
        jog.scan(3.0, t0 + SCAN_REST);
        assert!(!jog.scans());
        jog.scan(3.0, t0 + SCAN_REST + SCAN_STEP);
        assert!(jog.scans());
    }

    #[test]
    fn the_deck_is_held_while_touched_or_scrubbed() {
        let mut jog = Jog::new(false);
        assert!(!jog.holds());
        jog.touch(true);
        assert!(jog.holds());
        jog.touch(false);
        assert!(!jog.holds());
        let now = Instant::now();
        jog.turn(0.1, B(1.0), false, false, now);
        assert!(jog.holds(), "an untouched scrub of a stopped deck");
        jog.tick(now + IDLE);
        assert!(!jog.holds());
    }

    #[test]
    fn play_while_touching_a_paused_deck_keeps_scratching() {
        let now = Instant::now();
        let mut jog = Jog::new(false);
        jog.touch(true);
        assert!(is(
            &jog.turn(0.1, B(0.5), true, true, now),
            &["ScratchMove"]
        ));
    }

    #[test]
    fn a_deck_that_lost_the_wheel_is_taken_again() {
        for touched in [true, false] {
            let mut jog = Jog::new(false);
            if touched {
                jog.touch(true);
            }
            let t0 = Instant::now();
            jog.turn(0.1, B(0.5), false, false, t0);
            let soon = t0 + RETAKE / 2;
            assert!(
                is(&jog.turn(0.1, B(0.5), false, false, soon), &["ScratchMove"]),
                "the deck had no time to report yet"
            );
            // A track was loaded: the deck is not held any more.
            let later = t0 + RETAKE * 2;
            assert!(is(
                &jog.turn(0.1, B(0.5), false, false, later),
                &["JogStart", "ScratchMove"]
            ));
            assert!(is(
                &jog.turn(0.1, B(0.5), false, true, later),
                &["ScratchMove"]
            ));
        }
    }

    #[test]
    fn untouched_scrub_starts_once_and_ends_when_idle() {
        let t0 = Instant::now();
        let mut jog = Jog::new(false);
        assert!(is(
            &jog.turn(0.1, B(0.5), false, false, t0),
            &["JogStart", "ScratchMove"]
        ));
        assert!(is(
            &jog.turn(0.1, B(0.5), false, true, t0),
            &["ScratchMove"]
        ));
        assert!(matches!(jog.tick(t0), (None, true)));
        let later = t0 + IDLE;
        assert!(matches!(
            jog.tick(later),
            (Some(DeckCommand::ScratchEnd), false)
        ));
        assert!(matches!(jog.tick(later), (None, false)));
    }
}
