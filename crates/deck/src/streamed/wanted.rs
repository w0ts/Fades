//! Which blocks of a raw file the reader keeps in the pool, most needed
//! first: a pure rule.
//!
//! First the place a jump is going to, then the playhead and what the next
//! second plays (in the direction it plays, round the active loop), then the
//! loop's start, the cue and the first blocks of every hot cue (so they land
//! at once from a controller), then three seconds ahead and one behind, then
//! the rest of the active loop. Ahead is scaled by the speed.

use super::BLOCK;
use crate::HOTCUES;

/// Seconds kept ahead of the playhead at speed 1, first the near stretch
/// then the far one. The far stretch covers the reader's worst delay with a
/// wide margin (a block read is about a millisecond on the Mac; the iPad's
/// time is logged).
const NEAR_AHEAD_S: f64 = 1.0;
const AHEAD_S: f64 = 3.0;
/// Seconds kept behind it (a scratch, reverse, a nudge back).
const NEAR_BEHIND_S: f64 = 0.25;
const BEHIND_S: f64 = 1.0;
/// Blocks kept from each cue point and the place a jump is going to (and
/// the block before it, `List::place`): two blocks are at least 186 ms at
/// 44.1 kHz, far more than the reader takes to follow the playhead there.
const AT_A_CUE: usize = 2;

/// Where the deck is and may go, in frames of the track.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Want {
    pub position: f64,
    /// Speed against the track's rate; negative plays backwards.
    pub tempo: f64,
    /// The active loop (start, end).
    pub looping: Option<(f64, f64)>,
    pub cue: Option<f64>,
    pub hotcues: [Option<f64>; HOTCUES],
    /// A jump on its way.
    pub pending: Option<f64>,
}

/// The blocks to keep, most needed first, at most `slots`, none twice and
/// none outside a track of `frames` frames at `rate`.
pub fn wanted_blocks(want: &Want, rate: u32, frames: usize, slots: usize) -> Vec<usize> {
    let mut list = List {
        blocks: frames.div_ceil(BLOCK),
        slots,
        out: Vec::with_capacity(slots),
    };
    let rate = f64::from(rate);
    let dir = if want.tempo < 0.0 { -1.0 } else { 1.0 };
    let ahead = |s: f64| s * rate * want.tempo.abs().max(1.0);
    let looping = want.looping.filter(|(a, b)| b > a);
    if let Some(p) = want.pending {
        list.place(p, dir);
    }
    let near = blocks_in(ahead(NEAR_AHEAD_S)) + 1;
    list.run(want.position, dir, near, looping);
    list.run(
        want.position,
        -dir,
        blocks_in(NEAR_BEHIND_S * rate) + 1,
        None,
    );
    if let Some((start, _)) = looping {
        list.place(start, 1.0);
    }
    for at in want.cue.iter().chain(want.hotcues.iter().flatten()) {
        list.place(*at, 1.0);
    }
    list.run(want.position, dir, blocks_in(ahead(AHEAD_S)) + 1, looping);
    list.run(want.position, -dir, blocks_in(BEHIND_S * rate) + 1, None);
    if let Some((start, end)) = looping {
        list.run(start, 1.0, blocks_in(end - start) + 1, None);
    }
    list.out
}

fn blocks_in(frames: f64) -> usize {
    (frames.max(0.0) / BLOCK as f64).ceil() as usize
}

struct List {
    blocks: usize,
    slots: usize,
    out: Vec<usize>,
}

impl List {
    /// `count` blocks from the one holding `from`, a block at a time in
    /// direction `dir`, going round `looping` when `from` is in it.
    fn run(&mut self, from: f64, dir: f64, count: usize, looping: Option<(f64, f64)>) {
        let inside = looping.filter(|(a, b)| (*a..*b).contains(&from));
        for k in 0..count {
            let mut at = from + dir * (k * BLOCK) as f64;
            if let Some((a, b)) = inside {
                at = a + (at - a).rem_euclid(b - a);
            }
            self.add(at);
        }
    }

    /// A place a jump lands on: its block and the next in direction `dir`,
    /// then the one before (what the deck reads around a place it lands on
    /// reaches a little back).
    fn place(&mut self, at: f64, dir: f64) {
        self.run(at, dir, AT_A_CUE, None);
        self.add(at - dir * BLOCK as f64);
    }

    fn add(&mut self, at: f64) {
        if at < 0.0 || self.out.len() >= self.slots {
            return;
        }
        let b = at as usize / BLOCK;
        if b < self.blocks && !self.out.contains(&b) {
            self.out.push(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;
    const FRAMES: usize = 200 * BLOCK;

    fn at(block: f64) -> f64 {
        block * BLOCK as f64
    }

    fn want(position: f64, tempo: f64) -> Want {
        Want {
            position: at(position),
            tempo,
            ..Want::default()
        }
    }

    #[test]
    fn the_playhead_comes_first_then_what_plays_next() {
        let w = wanted_blocks(&want(50.5, 1.0), RATE, FRAMES, 64);
        assert_eq!(w[..3], [50, 51, 52]);
        let near = blocks_in(NEAR_AHEAD_S * f64::from(RATE)) + 1;
        assert_eq!(w[near], 49, "then a little behind");
        assert!(w.contains(&66) && !w.contains(&80), "three seconds ahead");
        assert!(w.contains(&45) && !w.contains(&40), "one second behind");
    }

    #[test]
    fn backwards_the_blocks_before_come_first() {
        let w = wanted_blocks(&want(50.5, -1.0), RATE, FRAMES, 64);
        assert_eq!(w[..3], [50, 49, 48]);
    }

    #[test]
    fn a_jump_on_its_way_comes_before_the_playhead() {
        let w = wanted_blocks(
            &Want {
                pending: Some(at(120.9)),
                ..want(10.0, 1.0)
            },
            RATE,
            FRAMES,
            64,
        );
        assert_eq!(w[..4], [120, 121, 119, 10]);
    }

    #[test]
    fn cues_and_the_loop_start_come_before_the_far_stretch() {
        let mut hotcues = [None; HOTCUES];
        hotcues[3] = Some(at(150.2));
        let w = Want {
            cue: Some(at(2.0)),
            hotcues,
            looping: Some((at(90.0), at(91.5))),
            ..want(30.0, 1.0)
        };
        let list = wanted_blocks(&w, RATE, FRAMES, 64);
        let place = |b: usize| list.iter().position(|&x| x == b).unwrap();
        assert!(place(90) < place(2) && place(2) < place(150));
        assert!(
            place(151) < place(40),
            "two blocks a cue, then the far stretch"
        );
    }

    #[test]
    fn ahead_goes_round_the_active_loop() {
        let w = Want {
            looping: Some((at(20.0), at(22.0))),
            ..want(21.5, 1.0)
        };
        let list = wanted_blocks(&w, RATE, FRAMES, 64);
        assert_eq!(list[..2], [21, 20]);
        assert!(!list[..3].contains(&22), "the loop's end is not played");
    }

    #[test]
    fn faster_reaches_farther_and_the_list_fits_the_slots() {
        let slow = wanted_blocks(&want(10.0, 1.0), RATE, FRAMES, 200);
        let fast = wanted_blocks(&want(10.0, 2.5), RATE, FRAMES, 200);
        assert!(fast.iter().max() > slow.iter().max());
        let few = wanted_blocks(&want(10.0, 1.0), RATE, FRAMES, 5);
        assert_eq!(few, [10, 11, 12, 13, 14]);
    }

    #[test]
    fn nothing_outside_the_track_and_nothing_twice() {
        let mut hotcues = [None; HOTCUES];
        hotcues[0] = Some(at(1.0));
        hotcues[1] = Some(at(1.0));
        let w = Want {
            hotcues,
            cue: Some(-5.0),
            ..want(2.0, -1.0)
        };
        let list = wanted_blocks(&w, RATE, 3 * BLOCK, 64);
        let mut sorted = list.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted, [0, 1, 2]);
        assert_eq!(list.len(), 3);
        assert_eq!(wanted_blocks(&w, RATE, 0, 64), Vec::<usize>::new());
    }
}
