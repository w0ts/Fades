//! Where each Light stretcher's once-per-interval work falls: a grid of
//! points over the interval shared by the stretchers of one engine (a
//! `Group`), held by the stretchers that play, and the group's block clock,
//! from which a priming stretcher works out how far to shift its grid so its
//! work lands on its point.
//!
//! Stretchers pick their points when they are primed: a deck's layers
//! started together take the teeth of an even comb round the grid
//! (`choose_together`), one layer coming back alone the point `choose`
//! finds. Either way, first away from its siblings (the other layers of its
//! deck, which one thread renders together), then where the fewest
//! stretchers of the other decks work in the same block. A stretcher nobody
//! hears (a parked layer, a spare set) holds no point, and one whose work
//! falls elsewhere than planned (first fed later, or a shift its prime
//! cannot make) moves to where it falls (`Claim::shift`). All atomics and
//! fixed arrays, no allocation after the group is built: safe on the audio
//! thread.
//! A group belongs to one engine, so two engines in one process do not
//! influence each other.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

const POINTS: u32 = 32;

/// Points of the grid as bits (bit n: point n).
pub type Points = u32;

/// The claims and the block clock of the stretchers of one engine.
#[derive(Debug, Default)]
pub struct Group {
    /// Stretchers holding each point, now and at the start of the block
    /// being rendered.
    held: [AtomicU32; POINTS as usize],
    seen: [AtomicU32; POINTS as usize],
    clock: AtomicU64,
    block: AtomicU64,
}

impl Group {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// Adds the frames of the block about to be rendered to the clock (once
    /// per block, whatever the number of decks). Without it the phases are
    /// still spread, but stretchers primed at different moments are not.
    ///
    /// Stretchers primed while the decks render pick their points from the
    /// claims as they were here: decks rendered side by side on several
    /// threads then pick the same points whatever their order.
    pub fn advance(&self, frames: u64) {
        self.block.store(frames, Ordering::Relaxed);
        self.clock.fetch_add(frames, Ordering::Relaxed);
        for (seen, held) in self.seen.iter().zip(&self.held) {
            seen.store(held.load(Ordering::Relaxed), Ordering::Relaxed);
        }
    }

    /// Points held now, a point held twice counted twice (a measure).
    pub fn claims(&self) -> u32 {
        self.held.iter().map(|h| h.load(Ordering::Relaxed)).sum()
    }

    /// The clock at the start of the block being rendered: where a
    /// stretcher's first processed frame sits.
    /// The clock: frames counted so far (`advance`).
    pub fn clock(&self) -> u64 {
        self.clock.load(Ordering::Relaxed)
    }

    /// Sets the clock, between blocks: a set played back puts it where it
    /// stood when the set was recorded, so that the stretchers' work falls
    /// where it fell.
    pub fn set_clock(&self, clock: u64) {
        self.clock.store(clock, Ordering::Relaxed);
        self.block.store(0, Ordering::Relaxed);
    }

    pub(crate) fn block_start(&self) -> u64 {
        self.clock
            .load(Ordering::Relaxed)
            .saturating_sub(self.block.load(Ordering::Relaxed))
    }

    /// The claims now (`live`), or at the start of the block being
    /// rendered.
    fn held(&self, live: bool) -> [u32; POINTS as usize] {
        let held = if live { &self.held } else { &self.seen };
        std::array::from_fn(|p| held[p].load(Ordering::Relaxed))
    }
}

/// How a stretcher picks its point (`choose`).
#[derive(Debug, Clone, Copy)]
struct Want {
    /// The points of its siblings.
    siblings: Points,
    /// How far apart (in points) it wants to be from them: its deck's
    /// layers evenly round the grid, at least a block apart.
    spacing: u32,
    /// Frames in the interval, between two points, and in a block.
    interval: u64,
    step: u64,
    width: u64,
}

impl Want {
    fn new(siblings: Points, together: u32, interval: usize, block: u64) -> Self {
        let step = (interval as u64 / u64::from(POINTS)).max(1);
        // Before the first block, about a 256-frame block at 48 kHz.
        let width = if block == 0 {
            interval as u64 / 6
        } else {
            block
        };
        let block_points = u32::try_from(width.div_ceil(step)).unwrap_or(POINTS);
        let spacing = block_points.max(POINTS / together.max(1)).min(POINTS / 2);
        Self {
            siblings,
            spacing,
            interval: interval as u64,
            step,
            width,
        }
    }
}

/// The point a stretcher takes, given how many stretchers hold each point
/// (`held`) and what it wants. Siblings closer than the spacing come
/// first (the nearer, the worse); then the stretchers of every deck: two
/// works `d` points apart share a block about `width - d * step` times in
/// `width`. Ties go to the point farthest from the siblings, then from any
/// point held, then to the lowest. A fixed `POINTS` times half the grid
/// steps.
fn choose(held: &[u32; POINTS as usize], want: Want) -> u32 {
    let weight = |d: u32| want.width.saturating_sub(u64::from(d) * want.step);
    let mut best = (u64::MAX, u64::MAX, POINTS, POINTS, 0);
    for p in 0..POINTS {
        let (mut own, mut all) = (0, 0);
        let (mut near_own, mut near_held) = (POINTS, POINTS);
        for d in 0..=POINTS / 2 {
            let w = weight(d);
            let sides = if d == 0 || d == POINTS / 2 { 1 } else { 2 };
            for q in [(p + d) % POINTS, (p + POINTS - d) % POINTS]
                .into_iter()
                .take(sides)
            {
                let n = held[q as usize];
                if want.siblings & (1 << q) != 0 {
                    own += u64::from(want.spacing.saturating_sub(d));
                    near_own = near_own.min(d);
                }
                if n > 0 {
                    all += w * u64::from(n);
                    near_held = near_held.min(d);
                }
            }
        }
        let key = (own, all, POINTS - near_own, POINTS - near_held, p);
        if key < best {
            best = key;
        }
    }
    best.4
}

/// Distance round the grid between two points.
fn apart(a: u32, b: u32) -> u32 {
    let d = a.abs_diff(b);
    d.min(POINTS - d)
}

/// The points set in `points`.
fn each(points: Points) -> impl Iterator<Item = u32> {
    (0..POINTS).filter(move |p| points & (1 << p) != 0)
}

/// How far the grids of stretchers primed together can be shifted: a grid
/// first fed `start` frames into the interval (less the output worked out
/// ahead) moves at most `most` frames earlier (`Stretcher::seek_shifted`);
/// a point farther than that is reached that much late.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reach {
    pub(crate) start: u64,
    pub(crate) most: u64,
}

impl Reach {
    /// The frame of the interval where the work of a stretcher holding
    /// point `p` really falls.
    fn frame(self, p: u32, interval: u64) -> u64 {
        let target = frame(p, interval);
        let phase = (self.start + interval - target) % interval;
        (target + phase.saturating_sub(self.most)) % interval
    }

    /// The point nearest to it.
    #[cfg(test)]
    fn lands(self, p: u32, interval: u64) -> u32 {
        let points = u64::from(POINTS);
        let at = self.frame(p, interval);
        ((at * points + interval / 2) / interval % points) as u32
    }
}

/// The frame of the interval point `p` stands for.
fn frame(p: u32, interval: u64) -> u64 {
    u64::from(p) * interval / u64::from(POINTS)
}

/// The points `k` stretchers started together take beside the points
/// `beside` of the deck's layers that play on: the teeth of an even comb of
/// all of them round the grid (each point beside stands for the tooth
/// nearest it), turned so that, first, no two of the deck's points fall in
/// one block, and then the fewest stretchers of every deck work in the
/// same blocks as the new ones (`choose`'s measure), judged where their
/// work really falls (`reach`). A fixed `POINTS` turns of a few teeth each.
fn choose_together(
    held: &[u32; POINTS as usize],
    beside: Points,
    k: u32,
    want: Want,
    reach: Option<Reach>,
) -> Points {
    let n = k + beside.count_ones();
    if k == 0 || n > POINTS {
        return 0;
    }
    let mut best = (u64::MAX, u64::MAX, 0);
    for turn in 0..POINTS {
        let mut new: Points = (0..n).fold(0, |bits, i| {
            bits | 1 << ((turn + (i * POINTS + n / 2) / n) % POINTS)
        });
        for b in each(beside) {
            if let Some(t) = each(new).min_by_key(|&t| apart(t, b)) {
                new &= !(1 << t);
            }
        }
        // In frames: where each new stretcher's work falls, how near.
        let interval = want.interval;
        let at = |p: u32| reach.map_or(frame(p, interval), |r| r.frame(p, interval));
        let near = |a: u64, b: u64| {
            let d = a.abs_diff(b);
            want.width.saturating_sub(d.min(interval - d))
        };
        let (mut own, mut all) = (0, 0);
        for t in each(new) {
            let f = at(t);
            own += each(new)
                .filter(|&q| q != t)
                .map(|q| near(f, at(q)))
                .chain(each(beside).map(|q| near(f, frame(q, interval))))
                .sum::<u64>();
            all += (0..POINTS)
                .map(|q| near(f, frame(q, interval)) * u64::from(held[q as usize]))
                .sum::<u64>();
        }
        if (own, all) < (best.0, best.1) {
            best = (own, all, new);
        }
    }
    best.2
}

/// One point of the grid, held until dropped.
#[derive(Debug)]
pub(crate) struct Claim {
    point: u32,
    group: Arc<Group>,
}

impl Claim {
    /// Takes the point `choose` picks for a stretcher of `interval` frames
    /// beside `siblings`, one of `together` stretchers its deck plays,
    /// primed while the decks render (`Group::advance`).
    pub(crate) fn new(group: Arc<Group>, siblings: Points, together: u32, interval: usize) -> Self {
        let block = group.block.load(Ordering::Relaxed);
        let want = Want::new(siblings, together, interval, block);
        let point = choose(&group.held(false), want);
        Self::at(group, point)
    }

    fn at(group: Arc<Group>, point: u32) -> Self {
        group.held[point as usize].fetch_add(1, Ordering::AcqRel);
        Self { point, group }
    }

    /// Claims for `k` stretchers of `interval` frames started together
    /// beside the deck's points `beside` (`choose_together`), in order of
    /// their points; fewer when the grid has no room for them. `live`:
    /// picked from the claims now (a set prepared between blocks, or on a
    /// thread of its own), not as they were at the start of the block being
    /// rendered.
    pub(crate) fn together(
        group: &Arc<Group>,
        (beside, k): (Points, u32),
        interval: usize,
        reach: Option<Reach>,
        live: bool,
    ) -> impl Iterator<Item = Self> {
        let block = group.block.load(Ordering::Relaxed);
        let want = Want::new(beside, k + beside.count_ones(), interval, block);
        let points = choose_together(&group.held(live), beside, k, want, reach);
        let group = group.clone();
        each(points).map(move |p| Self::at(group.clone(), p))
    }

    pub(crate) fn point(&self) -> u32 {
        self.point
    }

    /// The work falls `frames` later than this point (the stretcher was
    /// first fed later than its prime planned, or its grid could not be
    /// shifted the whole way): holds the point nearest to where it falls.
    pub(crate) fn shift(&mut self, frames: u64, interval: usize) {
        let interval = interval as u64;
        let points = u64::from(POINTS);
        let target = u64::from(self.point) * interval / points;
        let at = (target + frames % interval) % interval;
        let point = ((at * points + interval / 2) / interval % points) as u32;
        if point != self.point {
            self.group.held[point as usize].fetch_add(1, Ordering::AcqRel);
            self.group.held[self.point as usize].fetch_sub(1, Ordering::AcqRel);
            self.point = point;
        }
    }

    /// Frames to shift the grid by when the stretcher is first fed `offset`
    /// frames into the block that starts at `block_start` on the clock
    /// (`None`: the block being rendered), `ahead` frames of output having
    /// been worked out before that: the work then falls at clock times
    /// congruent to this point.
    pub(crate) fn phase(
        &self,
        interval: usize,
        ahead: usize,
        offset: usize,
        block_start: Option<u64>,
    ) -> usize {
        let interval = interval as u64;
        let target = u64::from(self.point) * interval / u64::from(POINTS);
        let block_start = block_start.unwrap_or_else(|| self.group.block_start());
        let start = (block_start + offset as u64) % interval;
        ((start + 2 * interval - ahead as u64 % interval - target) % interval) as usize
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.group.held[self.point as usize].fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERVAL: usize = 1_440;

    /// Claims for a deck of `n` stretchers, each beside the ones before.
    /// The next block starts, once it is claimed (one deck at a time).
    fn deck(group: &Arc<Group>, n: usize) -> Vec<Claim> {
        let mut claims: Vec<Claim> = Vec::new();
        for _ in 0..n {
            let siblings = claims.iter().fold(0, |bits, c| bits | 1 << c.point);
            claims.push(Claim::new(group.clone(), siblings, n as u32, INTERVAL));
        }
        group.advance(256);
        claims
    }

    fn points(claims: &[Claim]) -> Vec<u32> {
        let mut points: Vec<u32> = claims.iter().map(Claim::point).collect();
        points.sort_unstable();
        points
    }

    #[test]
    fn a_decks_stretchers_spread_round_the_grid() {
        let group = Group::new();
        group.advance(256);
        assert_eq!(points(&deck(&group, 4)), [0, 8, 16, 24]);
    }

    #[test]
    fn the_next_decks_fall_between_the_others() {
        let group = Group::new();
        group.advance(256);
        let decks: Vec<Vec<Claim>> = (0..4).map(|_| deck(&group, 4)).collect();
        assert_eq!(points(&decks[1]), [4, 12, 20, 28]);
        let mut all: Vec<u32> = decks.iter().flat_map(|d| points(d)).collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 16, "no point held twice");
        for d in &decks {
            let p = points(d);
            for (i, &a) in p.iter().enumerate() {
                for &b in &p[i + 1..] {
                    // 6 points are 270 frames: never in one 256-frame block.
                    assert!(apart(a, b) >= 6, "{p:?}");
                }
            }
        }
        assert_eq!(group.claims(), 16);
        drop(decks);
        assert_eq!(group.claims(), 0, "every point given back");
    }

    #[test]
    fn siblings_come_first_even_on_a_crowded_grid() {
        let group = Group::new();
        group.advance(256);
        // Other decks hold points 0..=13 (packed in a third of the grid).
        let crowd: Vec<Claim> = (0..14)
            .map(|p| {
                group.held[p].fetch_add(1, Ordering::AcqRel);
                Claim {
                    point: p as u32,
                    group: group.clone(),
                }
            })
            .collect();
        group.advance(256);
        let mine = points(&deck(&group, 4));
        for (i, &a) in mine.iter().enumerate() {
            for &b in &mine[i + 1..] {
                assert!(apart(a, b) >= 6, "{mine:?}");
            }
        }
        drop(crowd);
    }

    #[test]
    fn decks_primed_in_one_block_pick_the_same_whatever_their_order() {
        // Rendered side by side, neither sees the other's claim until the
        // next block: the order they run in changes nothing.
        let group = Group::new();
        group.advance(256);
        let a = Claim::new(group.clone(), 0, 1, INTERVAL);
        let b = Claim::new(group.clone(), 0, 1, INTERVAL);
        assert_eq!(a.point(), b.point());
        group.advance(256);
        let c = Claim::new(group.clone(), 0, 1, INTERVAL);
        assert_eq!(c.point(), 16, "the next block sees both");
    }

    #[test]
    fn a_full_grid_is_shared_and_given_back_exactly() {
        let group = Group::new();
        group.advance(256);
        let claims: Vec<Claim> = (0..40)
            .map(|_| {
                let claim = Claim::new(group.clone(), 0, 1, INTERVAL);
                group.advance(256);
                claim
            })
            .collect();
        let held = group.held(true);
        assert!(held.iter().all(|&h| h >= 1), "every point taken first");
        assert_eq!(held.iter().max(), Some(&2), "then shared evenly");
        drop(claims);
        assert_eq!(group.claims(), 0);
    }

    fn spread(points: &[u32]) -> u32 {
        let mut min = POINTS;
        for (i, &a) in points.iter().enumerate() {
            for &b in &points[i + 1..] {
                min = min.min(apart(a, b));
            }
        }
        min
    }

    #[test]
    fn stretchers_started_together_take_an_even_comb() {
        let group = Group::new();
        group.advance(256);
        let first: Vec<Claim> = Claim::together(&group, (0, 4), INTERVAL, None, true).collect();
        assert_eq!(points(&first), [0, 8, 16, 24]);
        // Five layers (a growing deck's mix and stems): 6 or 7 apart.
        let five: Vec<Claim> = Claim::together(&group, (0, 5), INTERVAL, None, true).collect();
        assert_eq!(five.len(), 5);
        assert!(spread(&points(&five)) >= 6, "{:?}", points(&five));
        // Four stems coming back beside a mix that plays on at point 3.
        let stems: Vec<Claim> =
            Claim::together(&group, (1 << 3, 4), INTERVAL, None, true).collect();
        let mut all = points(&stems);
        all.push(3);
        assert!(spread(&all) >= 6, "{all:?}");
        drop((first, five, stems));
        assert_eq!(group.claims(), 0);
    }

    #[test]
    fn decks_started_together_share_the_grid_evenly() {
        let group = Group::new();
        group.advance(256);
        let decks: Vec<Vec<Claim>> = (0..4)
            .map(|_| Claim::together(&group, (0, 4), INTERVAL, None, true).collect())
            .collect();
        let mut all: Vec<u32> = decks.iter().flat_map(|d| points(d)).collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 16, "no point held twice");
        for d in &decks {
            assert_eq!(spread(&points(d)), 8, "{:?}", points(d));
        }
    }

    #[test]
    fn points_out_of_reach_are_judged_where_they_land() {
        // Grids first fed at frame 0 of the interval reach at most 1300
        // frames earlier: points 1 to 3 land late, all at frame 140.
        let reach = Reach {
            start: 0,
            most: 1_300,
        };
        let interval = INTERVAL as u64;
        assert_eq!(reach.lands(0, interval), 0);
        assert_eq!(reach.lands(1, interval), 3, "1395 frames: 95 late");
        assert_eq!(reach.lands(3, interval), 3);
        assert_eq!(reach.lands(5, interval), 5);
        let group = Group::new();
        group.advance(256);
        let five: Vec<Claim> =
            Claim::together(&group, (0, 5), INTERVAL, Some(reach), true).collect();
        let landed: Vec<u32> = five
            .iter()
            .map(|c| reach.lands(c.point(), interval))
            .collect();
        assert!(
            spread(&landed) >= 6,
            "{:?} land on {landed:?}",
            points(&five)
        );
    }

    #[test]
    fn a_claim_follows_where_the_work_falls() {
        let group = Group::new();
        let mut claim = Claim::new(group.clone(), 0, 1, INTERVAL);
        assert_eq!(claim.point(), 0);
        claim.shift(3 * 45 + 10, INTERVAL);
        assert_eq!(claim.point(), 3);
        claim.shift(INTERVAL as u64 - 45, INTERVAL);
        assert_eq!(claim.point(), 2, "round the interval");
        assert_eq!(group.held(true)[2], 1);
        assert_eq!(group.claims(), 1);
    }
}
