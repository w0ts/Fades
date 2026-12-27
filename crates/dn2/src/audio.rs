// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The DN2's sound for one deck, block by block: the ring's 42 channels at
//! 48 kHz in, seven stereo buses at the output's rate out: the DN2's main,
//! the four stems, the pairs that play under no stem (the effect returns by
//! default), and the headphones (the DN2's cue mix). Which pair goes where
//! is the deck's route table (`crate::route`).
//!
//! The groups are summed before resampling (resampling is linear, so it is
//! the same sound for a quarter of the work). Every bus has its own
//! resampler, all fed the same ratio, so they stay in lockstep; the
//! `FillController` steers that ratio so the ring's fill stays on its
//! target. Nothing here allocates, locks or makes a system call after
//! `Engine::new`.

use crate::resample::{FillController, Frame, RESAMPLER_DELAY_FRAMES, Resampler, ring_target};
use crate::ring::{CAPACITY, CHANNELS, FrameSource, MARGIN};
use crate::route::{self, PLAN_CUE, PLAN_MAIN, Plan, Routes, STEM_BUSES};
use crate::usb::transfer;

/// The DN2's rate.
pub const IN_RATE: f64 = 48_000.0;
/// The fill target grows by this allowance for late transfers: the worst
/// USB gap measured was 33 ms. The deck's Normal setting.
pub const SAFETY_MS: f32 = 32.0;
/// The deck's Low latency setting.
pub const LOW_SAFETY_MS: f32 = 8.0;
/// The allowance the deck's settings may pick.
pub const SAFETY_RANGE: std::ops::RangeInclusive<f32> = 2.0..=100.0;
/// The output drops a backlog above the target plus this many of its
/// blocks (and two bursts): more than that is the output having stood
/// still, and every frame of it is heard that much late.
const BACKLOG_BLOCKS: f64 = 4.0;
/// A ring that runs dry within this many blocks of priming was too small
/// for what the output asks at once (it calls in bursts): the fill target
/// grows instead of priming again into the same fall.
const EARLY_DRY_BLOCKS: u32 = 8;

/// The DN2's channels: main, then 16 track pairs, three returns, the input.
pub const MAIN_LEFT: usize = 0;
pub const TRACK_LEFT: usize = route::FIRST_LEFT;
pub const TRACKS: usize = route::TRACKS;
/// The pair the DN2 puts its cue mix on (the cued track and the preview).
pub const CUE_LEFT: usize = route::pair_left(route::IN);
/// Tracks per stem group: 1-4, 5-8, 9-12, 13-16.
pub const GROUP_TRACKS: usize = 4;
pub const GROUPS: usize = TRACKS / GROUP_TRACKS;
const _: () = assert!(GROUPS == STEM_BUSES);

/// The buses, in the engine's output order.
pub const BUS_MAIN: usize = 0;
pub const BUS_GROUP: usize = 1;
pub const BUS_RETURNS: usize = BUS_GROUP + GROUPS;
pub const BUS_CUE: usize = BUS_RETURNS + 1;
pub const BUSES: usize = BUS_CUE + 1;

/// The stems' gain to main from the DN2's pattern volume (0..127):
/// (v / 127)², measured at volume 100 (main = 0.62 × the sum of the
/// tracks).
pub fn stem_gain(pattern_volume: f32) -> f32 {
    let v = (pattern_volume / 127.0).clamp(0.0, 2.0);
    v * v
}

/// The pattern volume the stems are scaled for until the DN2 says another.
pub const DEFAULT_PATTERN_VOLUME: f32 = 100.0;

/// The plan's bus that feeds engine bus `bus` (all but the main).
fn plan_bus(bus: usize) -> usize {
    match bus {
        BUS_RETURNS => PLAN_MAIN,
        BUS_CUE => PLAN_CUE,
        g => g - BUS_GROUP,
    }
}

/// Bus `bus`'s frame from one 42-channel input frame: the main as the DN2
/// made it, any other bus the pairs `plan` sends there, times the stems'
/// gain.
fn bus_frame(bus: usize, row: &[f32], gain: f32, plan: &Plan) -> Frame {
    if bus == BUS_MAIN {
        return [row[MAIN_LEFT], row[MAIN_LEFT + 1]];
    }
    let sum = plan
        .lefts(plan_bus(bus))
        .fold([0.0, 0.0], |acc, l| [acc[0] + row[l], acc[1] + row[l + 1]]);
    [sum[0] * gain, sum[1] * gain]
}

/// Two samples this close are the same: the cue pair is the track's own.
const SAME_SAMPLE: f32 = 1e-6;

/// The track the DN2 cues in these frames (42 channels interleaved): the
/// one whose pair is the cue pair, sample for sample. `None` when the cue
/// pair is silent or matches no track.
pub fn cued_track(frames: &[f32]) -> Option<usize> {
    let rows = || frames.as_chunks::<CHANNELS>().0.iter();
    let heard =
        rows().any(|r| r[CUE_LEFT].abs() > SAME_SAMPLE || r[CUE_LEFT + 1].abs() > SAME_SAMPLE);
    if !heard {
        return None;
    }
    (0..TRACKS).find(|t| {
        let l = TRACK_LEFT + 2 * t;
        rows().all(|r| {
            (r[l] - r[CUE_LEFT]).abs() <= SAME_SAMPLE
                && (r[l + 1] - r[CUE_LEFT + 1]).abs() <= SAME_SAMPLE
        })
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Silent until the ring holds the target, then trimmed to it.
    Priming,
    Running,
}

/// How the stream went, for the deck's status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub underruns: u64,
    pub backlogs: u64,
    /// Ring frames the dropped backlogs skipped.
    pub trimmed: u64,
    /// The reader came back after the ring had gone round (the output
    /// stopped asking for sound, the device let go of): what it holds is
    /// older than the ring, so it is emptied and the deck primes again in
    /// silence. Not a backlog: nothing was late.
    pub aways: u64,
    /// Ring frames those returns skipped.
    pub away_frames: u64,
    /// Times the fill target grew because the output asked for more at
    /// once than it was sized for (a larger block, or blocks in bursts).
    pub grown: u64,
}

/// A fill above this: the writer has gone round the ring since the reader
/// last read, so the reader was away (the output stood still), not late.
fn away_limit() -> f64 {
    (CAPACITY as u64 - MARGIN) as f64
}

#[derive(Debug)]
pub struct Engine {
    /// The box's own rate (`IN_RATE` but for a box that says another).
    in_rate: f64,
    out_rate: f64,
    /// The largest block the output asked for: what the target is sized
    /// for (it starts at the output's usual block).
    block: usize,
    max_block: usize,
    /// Fill target, input frames: `target_frames` for `block`, plus
    /// `extra`.
    target: f64,
    /// Input frames the target grew by after the ring ran dry right after
    /// priming (the output asks in bursts of blocks).
    extra: f64,
    /// Blocks played since the last prime, and the input frames they used.
    run_blocks: u32,
    run_used: f64,
    /// The latency changed (the target grew) since `take_latency_moved`.
    latency_moved: bool,
    /// The allowance for late transfers in it.
    safety_ms: f32,
    /// Blocks per USB transfer: what lands in the ring at once.
    blocks: usize,
    /// What lands at once when the stream says so itself (`Fill::burst`).
    burst: Option<u32>,
    ctl: FillController,
    rs: [Resampler; BUSES],
    /// Input frames read but not used yet, 42 interleaved channels.
    staging: Vec<f32>,
    staged: usize,
    stage_cap: usize,
    /// One interleaved stereo buffer per bus, `max_block` frames each.
    out: Vec<f32>,
    phase: Phase,
    played: Option<f64>,
    gain: f32,
    /// The DN2 puts the cued track on the cue pair (the host holds the
    /// cue flag): else the pair is the DN2's input, never the cue.
    cue_pair: bool,
    routes: Routes,
    /// The input pair is the DN2's cue mix (Wishes): headphones only, and
    /// only while `cue_pair`.
    in_locked: bool,
    pub stats: Stats,
}

/// The largest burst a stream may say it delivers at once: a quarter of
/// the ring.
pub const MAX_BURST: u32 = (CAPACITY / 4) as u32;

/// How the ring is filled: the allowance for late transfers and the USB
/// transfer size (blocks, `crate::usb::transfer`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fill {
    pub safety_ms: f32,
    pub blocks: usize,
    /// The frames the stream delivers at once, when the stream itself says
    /// (a stream another program runs, which may not deliver in transfers
    /// of `blocks`); `None` or 0: one transfer of `blocks`.
    pub burst: Option<u32>,
}

impl Default for Fill {
    fn default() -> Self {
        Self {
            safety_ms: SAFETY_MS,
            blocks: transfer::DEFAULT_BLOCKS,
            burst: None,
        }
    }
}

impl Fill {
    /// The frames that land in the ring at once (at most `MAX_BURST`).
    pub fn burst_frames(&self) -> u32 {
        self.burst
            .filter(|&f| f > 0)
            .map_or_else(|| transfer::frames(self.blocks), |f| f.min(MAX_BURST))
    }
}

/// The fill target (input frames) for an output's block size and rate,
/// with `fill`'s allowance for late transfers and its transfer size.
pub fn target_frames(block: usize, out_rate: f64, fill: Fill) -> f64 {
    target_frames_at(IN_RATE, block, out_rate, fill)
}

/// `target_frames` for a box that runs at `in_rate`.
fn target_frames_at(in_rate: f64, block: usize, out_rate: f64, fill: Fill) -> f64 {
    let safety = fill
        .safety_ms
        .clamp(*SAFETY_RANGE.start(), *SAFETY_RANGE.end());
    let jitter = (f64::from(safety) / 1000.0 * in_rate).round() as u32;
    ring_target(fill.burst_frames(), block as u32, in_rate, out_rate, jitter)
}

/// How late the DN2's sound is heard, in output frames: the fill target
/// plus the resampler's look-ahead.
pub fn latency_frames(block: usize, out_rate: f64, fill: Fill) -> f64 {
    (target_frames(block, out_rate, fill) + RESAMPLER_DELAY_FRAMES) * out_rate / IN_RATE
}

/// Above this fill the backlog is dropped; never more than the ring holds
/// before the reader would be overrun.
/// `block_in`: one output block in input frames.
fn backlog_limit(target: f64, max_block: usize, burst: u32, block_in: f64) -> f64 {
    let ring_room = (CAPACITY as u64 - MARGIN) as f64 - max_block as f64 * 2.0;
    let bursts = 2.0 * f64::from(burst);
    (target + bursts + BACKLOG_BLOCKS * block_in)
        .min(ring_room)
        .max(target + bursts)
}

impl Engine {
    /// Allocates: call it off the audio thread. `block`: the output's usual
    /// block, which sizes the fill target (the latency); `max_block`: the
    /// most one `render` is asked for.
    pub fn new(out_rate: f64, block: usize, max_block: usize) -> Self {
        Self::with_in_rate(IN_RATE, out_rate, block, max_block)
    }

    /// `new` for a box that runs at `in_rate`.
    pub fn with_in_rate(in_rate: f64, out_rate: f64, block: usize, max_block: usize) -> Self {
        let max_block = max_block.max(block).max(1);
        let block = block.clamp(1, max_block);
        // The most input one block can need: the steered ratio is at most
        // 0.5 % above nominal.
        let stage_cap = (max_block as f64 * in_rate / out_rate * 1.01).ceil() as usize + 16;
        let target = target_frames_at(in_rate, block, out_rate, Fill::default());
        Self {
            in_rate,
            out_rate,
            block,
            max_block,
            target,
            extra: 0.0,
            run_blocks: 0,
            run_used: 0.0,
            latency_moved: false,
            safety_ms: SAFETY_MS,
            blocks: transfer::DEFAULT_BLOCKS,
            burst: None,
            ctl: FillController::new(in_rate, out_rate, target),
            rs: std::array::from_fn(|_| Resampler::new()),
            staging: vec![0.0; stage_cap * CHANNELS],
            staged: 0,
            stage_cap,
            out: vec![0.0; BUSES * 2 * max_block],
            phase: Phase::Priming,
            played: None,
            gain: stem_gain(DEFAULT_PATTERN_VOLUME),
            cue_pair: false,
            routes: route::default_routes(),
            in_locked: false,
            stats: Stats::default(),
        }
    }

    pub fn max_block(&self) -> usize {
        self.max_block
    }

    /// The block (output frames) the fill target is sized for: the largest
    /// the output asked for.
    pub fn block(&self) -> usize {
        self.block
    }

    /// The fill target, input frames.
    pub fn target(&self) -> f64 {
        self.target
    }

    fn fill(&self) -> Fill {
        Fill {
            safety_ms: self.safety_ms,
            blocks: self.blocks,
            burst: self.burst,
        }
    }

    /// How late the DN2's sound is heard, in output frames: the fill
    /// target (grown if the output asked for more at once) plus the
    /// resampler's look-ahead.
    pub fn latency_frames(&self) -> f64 {
        (self.target + RESAMPLER_DELAY_FRAMES) * self.out_rate / self.in_rate
    }

    /// Whether the latency changed since the last call (the target grew
    /// for the output's blocks): the deck publishes it again.
    pub fn take_latency_moved(&mut self) -> bool {
        std::mem::take(&mut self.latency_moved)
    }

    /// The target for the current block, fill and learnt extra; never
    /// more than half the ring.
    fn sized_target(&self) -> f64 {
        let half = (CAPACITY as u64 - MARGIN) as f64 / 2.0;
        (target_frames_at(self.in_rate, self.block, self.out_rate, self.fill()) + self.extra)
            .min(half)
    }

    /// The output asked for `n` frames at once, more than the target was
    /// sized for: size it for `n` and prime again on it (one short
    /// silence), instead of running dry on every such block.
    fn fit_block(&mut self, n: usize) {
        if n <= self.block {
            return;
        }
        self.block = n;
        self.regrow();
    }

    /// A new target after `block` or `extra` grew: prime again on it.
    fn regrow(&mut self) {
        self.target = self.sized_target();
        self.stats.grown += 1;
        self.latency_moved = true;
        self.restart();
    }

    /// The allowance for late transfers and the transfer size: a new fill
    /// target, reached by priming again (a short silence). Real-time safe.
    pub fn set_fill(&mut self, fill: Fill) {
        let blocks = transfer::allowed(fill.blocks);
        if fill.safety_ms.to_bits() == self.safety_ms.to_bits()
            && blocks == self.blocks
            && fill.burst == self.burst
        {
            return;
        }
        self.safety_ms = fill.safety_ms;
        self.blocks = blocks;
        self.burst = fill.burst;
        self.target = self.sized_target();
        self.restart();
    }

    /// Where each pair goes; `in_locked`: the input pair is the DN2's cue
    /// mix. Real-time safe.
    pub fn set_routes(&mut self, routes: Routes, in_locked: bool) {
        self.routes = routes;
        self.in_locked = in_locked;
    }

    /// The DN2's pattern volume, for the stems' level. Real-time safe.
    pub fn set_pattern_volume(&mut self, volume: f32) {
        self.gain = stem_gain(volume);
    }

    /// Forgets the stream position (a new ring): primes again.
    pub fn restart(&mut self) {
        self.phase = Phase::Priming;
        self.run_blocks = 0;
        self.run_used = 0.0;
        self.staged = 0;
        self.ctl = FillController::new(self.in_rate, self.out_rate, self.target);
        for r in &mut self.rs {
            r.reset();
        }
    }

    /// The ring frame (with its fraction) the last block's first frame
    /// played; `None` = it was silent.
    pub fn played(&self) -> Option<f64> {
        self.played
    }

    pub fn is_running(&self) -> bool {
        self.phase == Phase::Running
    }

    /// Bus `bus` of the last `render`, interleaved stereo, `n` frames.
    pub fn bus(&self, bus: usize, n: usize) -> &[f32] {
        let base = bus * 2 * self.max_block;
        &self.out[base..base + 2 * n.min(self.max_block)]
    }

    /// Whether the cue pair carries the cued track (`on`) or the DN2's
    /// input: the cue bus is silent and no track leaves its group then.
    pub fn set_cue_pair(&mut self, on: bool) {
        self.cue_pair = on;
    }

    /// Renders `n` (at most `max_block`) frames of every bus from `src`.
    /// Silence while priming. Real-time safe.
    pub fn render(&mut self, src: &mut (impl FrameSource + ?Sized), n: usize) {
        let n = n.min(self.max_block);
        self.fit_block(n);
        self.out.fill(0.0);
        self.played = None;
        let Some(ratio) = self.steer(src) else {
            return;
        };
        self.played = Some(src.position() as f64 - self.staged as f64 + self.rs[0].ahead());
        self.stage(src, n, ratio);
        let used = self.resample_all(n, ratio);
        self.staging
            .copy_within(used * CHANNELS..self.staged * CHANNELS, 0);
        self.staged -= used;
    }

    /// Priming, backlog and the steered ratio. `None` = silent this block.
    fn steer(&mut self, src: &mut (impl FrameSource + ?Sized)) -> Option<f64> {
        let fill = src.available() as f64 + self.staged as f64;
        match self.phase {
            Phase::Priming => {
                if fill < self.target {
                    return None;
                }
                // Start exactly on the target: the latency the deck counts.
                src.skip((fill - self.target).floor() as u64);
                self.phase = Phase::Running;
                Some(self.ctl.update(self.target))
            }
            Phase::Running => {
                if fill > away_limit() {
                    // empty it now and prime again: a silent block, never
                    // a jump in the middle of the sound
                    self.stats.aways += 1;
                    let skip = (fill - self.target).max(0.0).floor() as u64;
                    self.stats.away_frames += src.skip(skip);
                    self.restart();
                    return None;
                }
                let block_in = self.block as f64 * self.in_rate / self.out_rate;
                let burst = self.fill().burst_frames();
                if fill > backlog_limit(self.target, self.max_block, burst, block_in) {
                    self.stats.backlogs += 1;
                    self.stats.trimmed += src.skip((fill - self.target).floor() as u64);
                    // On the target again, as after a prime.
                    self.run_blocks = 0;
                    self.run_used = 0.0;
                    return Some(self.ctl.update(self.target));
                }
                Some(self.ctl.update(fill))
            }
        }
    }

    fn stage(&mut self, src: &mut (impl FrameSource + ?Sized), n: usize, ratio: f64) {
        let want = ((n as f64 * ratio).ceil() as usize + 4).min(self.stage_cap);
        if want > self.staged {
            let got = src.read_all(
                &mut self.staging[self.staged * CHANNELS..],
                want - self.staged,
            );
            self.staged += got;
        }
    }

    /// Runs every bus's resampler over the block. Returns the input frames
    /// used (the same for every bus). A ring that runs dry mid-block is an
    /// underrun: prime again.
    fn resample_all(&mut self, n: usize, ratio: f64) -> usize {
        let (staging, staged, mb, gain) = (&self.staging, self.staged, self.max_block, self.gain);
        let cue_pair = self.cue_pair;
        let cued = cue_pair
            .then(|| cued_track(&staging[..staged * CHANNELS]))
            .flatten();
        // The cue mix on the input pair goes to the headphones only, and
        // only while the DN2 says it is there.
        let cue_input = self.in_locked || cue_pair;
        let routes = route::locked(self.routes, cue_input);
        let plan = Plan::new(&routes, cued, !cue_input || cue_pair);
        let mut used = 0;
        let mut made_all = n;
        for (bus, rs) in self.rs.iter_mut().enumerate() {
            let mut cur = 0usize;
            let mut pull = || {
                (cur < staged).then(|| {
                    let row = &staging[cur * CHANNELS..(cur + 1) * CHANNELS];
                    cur += 1;
                    bus_frame(bus, row, gain, &plan)
                })
            };
            let out = &mut self.out[bus * 2 * mb..(bus * 2 + 2) * mb];
            let mut made = 0;
            while made < n {
                let Some(f) = rs.next(ratio, &mut pull) else {
                    break;
                };
                out[2 * made] = f[0];
                out[2 * made + 1] = f[1];
                made += 1;
            }
            used = cur;
            made_all = made;
        }
        if made_all < n {
            self.stats.underruns += 1;
            if self.run_blocks < EARLY_DRY_BLOCKS {
                // The input the block lacked, and a margin: the output
                // asks for more at once than the target holds.
                // What the output took since the prime and this block
                // wanted, beyond the target: the bursts it asks in.
                let block_in = n as f64 * ratio + 4.0;
                let wanted = self.run_used + block_in - self.target;
                self.extra += wanted.max(block_in).ceil() + RESAMPLER_DELAY_FRAMES * 16.0;
                self.regrow();
            } else {
                self.restart();
            }
            return 0;
        }
        self.run_blocks = self.run_blocks.saturating_add(1);
        self.run_used += used as f64;
        used
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake ring: channel `c` of frame `n` is `val(c, n)`.
    struct Fake {
        written: u64,
        pos: u64,
    }

    fn val(c: usize, n: u64) -> f32 {
        ((n % 1000) as f32 / 1000.0) * 0.5 + c as f32 / 100.0
    }

    impl FrameSource for Fake {
        fn available(&self) -> u64 {
            self.written - self.pos
        }
        fn position(&self) -> u64 {
            self.pos
        }
        fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
            let n = (self.available() as usize)
                .min(max)
                .min(out.len() / CHANNELS);
            for k in 0..n {
                for c in 0..CHANNELS {
                    out[k * CHANNELS + c] = val(c, self.pos + k as u64);
                }
            }
            self.pos += n as u64;
            n
        }
        fn skip(&mut self, frames: u64) -> u64 {
            let n = frames.min(self.available());
            self.pos += n;
            n
        }
    }

    fn plan(cued: Option<usize>) -> Plan {
        Plan::new(&route::locked(route::default_routes(), true), cued, true)
    }

    #[test]
    fn a_group_frame_is_its_four_tracks_times_the_stem_gain() {
        let row: Vec<f32> = (0..CHANNELS).map(|c| c as f32).collect();
        let f = bus_frame(BUS_GROUP + 1, &row, 0.5, &plan(None));
        assert_eq!(
            f,
            [
                (10.0 + 12.0 + 14.0 + 16.0) * 0.5,
                (11.0 + 13.0 + 15.0 + 17.0) * 0.5
            ]
        );
        assert_eq!(bus_frame(BUS_MAIN, &row, 0.5, &plan(None)), [0.0, 1.0]);
        assert_eq!(bus_frame(BUS_CUE, &row, 0.5, &plan(None)), [20.0, 20.5]);
        assert_eq!(
            bus_frame(BUS_RETURNS, &row, 1.0, &plan(None)),
            [108.0, 111.0]
        );
    }

    /// The buses as the deck made them before the route table: the groups
    /// four tracks each (the cued one out), the three returns, the cue pair
    /// only while the DN2 says it is the cue.
    fn before_routes(bus: usize, row: &[f32], gain: f32, cued: Option<usize>, cue: bool) -> Frame {
        let pair = |l: usize| [row[l], row[l + 1]];
        let scaled = |f: Frame| [f[0] * gain, f[1] * gain];
        let sum = |lefts: &mut dyn Iterator<Item = usize>| {
            lefts.fold([0.0, 0.0], |acc, l| [acc[0] + row[l], acc[1] + row[l + 1]])
        };
        let cued_left = cued.map(|t| TRACK_LEFT + 2 * t);
        let group = |g: usize| (g * 4..(g + 1) * 4).map(|t| TRACK_LEFT + 2 * t);
        match bus {
            BUS_MAIN => pair(MAIN_LEFT),
            BUS_RETURNS => scaled(sum(&mut [34, 36, 38].into_iter())),
            BUS_CUE if !cue => [0.0; 2],
            BUS_CUE => scaled(pair(CUE_LEFT)),
            g => scaled(sum(
                &mut group(g - BUS_GROUP).filter(|l| Some(*l) != cued_left)
            )),
        }
    }

    #[test]
    fn the_default_routes_give_the_buses_bit_for_bit_as_before() {
        let mut seed = 0x2545_f491_u32;
        let mut noise = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
        };
        for _ in 0..2_000 {
            let row: Vec<f32> = (0..CHANNELS).map(|_| noise()).collect();
            let gain = stem_gain(100.0);
            // A box running Wishes, with and without the cue flag, and a
            // track cued or none; the input pair is the cue mix there.
            for (cue, cued) in [(true, None), (true, Some(6)), (false, None)] {
                let routes = route::locked(route::default_routes(), true);
                let plan = Plan::new(&routes, cued, cue);
                for bus in 0..BUSES {
                    let (now, then) = (
                        bus_frame(bus, &row, gain, &plan),
                        before_routes(bus, &row, gain, cued, cue),
                    );
                    assert_eq!(now.map(f32::to_bits), then.map(f32::to_bits), "bus {bus}");
                }
            }
        }
    }

    #[test]
    fn the_cued_track_leaves_its_group() {
        let row: Vec<f32> = (0..CHANNELS).map(|c| c as f32).collect();
        // Track 6 (index 5) is channels 12/13, in group 2.
        let f = bus_frame(BUS_GROUP + 1, &row, 1.0, &plan(Some(5)));
        assert_eq!(f, [10.0 + 14.0 + 16.0, 11.0 + 15.0 + 17.0]);
        assert_eq!(
            bus_frame(BUS_GROUP, &row, 1.0, &plan(Some(5)))[0],
            2.0 + 4.0 + 6.0 + 8.0
        );
    }

    #[test]
    fn the_cued_track_is_the_one_the_cue_pair_copies() {
        let frame = |k: usize, cue: Option<usize>| {
            let mut r: Vec<f32> = (0..CHANNELS).map(|c| (c * 7 + k) as f32 * 0.001).collect();
            let (l, r2) = cue.map_or((0.0, 0.0), |t: usize| {
                (r[TRACK_LEFT + 2 * t], r[TRACK_LEFT + 2 * t + 1])
            });
            (r[CUE_LEFT], r[CUE_LEFT + 1]) = (l, r2);
            r
        };
        let block = |cue| (0..32).flat_map(|k| frame(k, cue)).collect::<Vec<f32>>();
        assert_eq!(cued_track(&block(Some(9))), Some(9));
        assert_eq!(cued_track(&block(None)), None);
        let mut other = block(Some(9));
        other[CUE_LEFT] += 0.5;
        assert_eq!(cued_track(&other), None, "a cue pair that copies no track");
    }

    #[test]
    fn at_volume_100_the_stems_are_scaled_as_measured() {
        assert!((stem_gain(100.0) - 0.62).abs() < 0.001);
    }

    #[test]
    fn it_stays_silent_until_the_target_is_there_then_plays_main_unchanged() {
        let mut e = Engine::new(48_000.0, 256, 256);
        let mut src = Fake {
            written: 100,
            pos: 0,
        };
        e.render(&mut src, 256);
        assert!(!e.is_running());
        assert!(e.bus(BUS_MAIN, 256).iter().all(|x| *x == 0.0));
        src.written = 100_000;
        e.render(&mut src, 256);
        assert!(e.is_running());
        // At the same rate the resampler passes main through: the first
        // frame played is the frame `played` names, one frame on.
        let first = e.played().unwrap();
        let main = e.bus(BUS_MAIN, 256);
        let n0 = first.round() as u64 + 1;
        assert!(
            (main[2] - val(0, n0 + 1)).abs() < 1e-3,
            "{} vs {}",
            main[2],
            val(0, n0 + 1)
        );
    }

    #[test]
    fn a_ring_that_runs_dry_primes_again() {
        let mut e = Engine::new(48_000.0, 256, 256);
        let target = target_frames(256, 48_000.0, Fill::default()) as u64;
        let mut src = Fake {
            written: target + 10,
            pos: 0,
        };
        for _ in 0..40 {
            e.render(&mut src, 256);
        }
        assert!(e.stats.underruns >= 1);
        assert!(!e.is_running());
    }

    /// The output stood still for minutes (its device let go of) while
    /// the box wrote on: the reader comes back to a ring that went round.
    /// One silent block empties it and the deck primes again on its
    /// target: no backlog counted, no jump in the sound.
    #[test]
    fn a_reader_back_after_the_ring_went_round_empties_it_in_silence() {
        let mut e = Engine::new(48_000.0, 256, 256);
        let target = target_frames(256, 48_000.0, Fill::default());
        let mut src = Fake {
            written: target as u64 + 10,
            pos: 0,
        };
        e.render(&mut src, 256);
        assert!(e.is_running());
        src.written += 223 * 48_000;
        e.render(&mut src, 256);
        assert_eq!(e.played(), None, "a silent block");
        assert_eq!(
            (e.stats.aways, e.stats.backlogs, e.stats.trimmed),
            (1, 0, 0)
        );
        assert!(e.stats.away_frames > 222 * 48_000);
        for _ in 0..2 {
            src.written += 256;
            e.render(&mut src, 256);
        }
        assert!(e.is_running(), "primed again");
        let fill = (src.written - src.pos) as f64 + e.staged as f64;
        assert!((fill - target).abs() < 300.0, "{fill} vs {target}");
        // a backlog within the ring is still a backlog
        src.written += 11_000;
        e.render(&mut src, 256);
        assert_eq!((e.stats.aways, e.stats.backlogs), (1, 1));
    }

    fn with_safety(safety_ms: f32) -> Fill {
        Fill {
            safety_ms,
            ..Fill::default()
        }
    }

    #[test]
    fn the_latency_is_about_41_5_ms_at_48k_with_256_frames() {
        let frames = latency_frames(256, 48_000.0, Fill::default());
        // 168 + 256 + 1,536 + 32 + 2 frames.
        assert!((frames - 1_994.0).abs() < 1e-9, "{frames}");
        let low = latency_frames(256, 48_000.0, with_safety(LOW_SAFETY_MS)) / 48.0;
        assert!((frames / 48.0 - low - 24.0).abs() < 0.05, "{low} ms");
    }

    #[test]
    fn a_smaller_transfer_lowers_the_fill_target_by_its_frames() {
        let at = |blocks, safety_ms| {
            target_frames(
                256,
                48_000.0,
                Fill {
                    safety_ms,
                    blocks,
                    burst: None,
                },
            )
        };
        for safety in [2.0, SAFETY_MS] {
            assert!((at(24, safety) - at(10, safety) - 98.0).abs() < 1e-9);
            assert!((at(24, safety) - at(16, safety) - 56.0).abs() < 1e-9);
            assert!((at(24, safety) - at(12, safety) - 84.0).abs() < 1e-9);
        }
        // at 2 ms: one transfer + 256 + 96 + 32 frames
        assert!((at(24, 2.0) - 552.0).abs() < 1e-9);
        assert!((at(10, 2.0) - 454.0).abs() < 1e-9);
        assert_eq!(at(3, 2.0), at(10, 2.0), "an unknown size is an allowed one");
    }

    #[test]
    fn a_burst_the_stream_says_replaces_the_transfer_size() {
        let with = |burst| Fill {
            burst,
            ..Fill::default()
        };
        let usual = target_frames(256, 48_000.0, Fill::default());
        assert_eq!(
            target_frames(256, 48_000.0, with(Some(0))),
            usual,
            "0: unknown"
        );
        assert_eq!(target_frames(256, 48_000.0, with(Some(168))), usual);
        let engine_block = target_frames(256, 48_000.0, with(Some(128)));
        assert!((usual - engine_block - 40.0).abs() < 1e-9, "{engine_block}");
        assert_eq!(with(Some(1_000_000)).burst_frames(), MAX_BURST);
        let mut e = Engine::new(48_000.0, 256, 256);
        let mut src = Fake {
            written: 100_000,
            pos: 0,
        };
        e.render(&mut src, 256);
        e.set_fill(with(Some(128)));
        assert!(!e.is_running(), "a new burst primes again");
        assert!((e.latency_frames() - latency_frames(256, 48_000.0, with(Some(128)))).abs() < 1e-9);
    }

    #[test]
    fn a_new_transfer_size_primes_again_on_its_own_target() {
        let mut e = Engine::new(48_000.0, 256, 256);
        let mut src = Fake {
            written: 100_000,
            pos: 0,
        };
        e.render(&mut src, 256);
        assert!(e.is_running());
        let before = e.latency_frames();
        let small = Fill {
            blocks: 10,
            ..Fill::default()
        };
        e.set_fill(small);
        assert!(!e.is_running(), "primes again");
        assert!((before - e.latency_frames() - 98.0).abs() < 1e-9);
        src.written += 10_000;
        e.render(&mut src, 256);
        assert!(e.is_running());
        e.set_fill(small);
        assert!(e.is_running(), "the same fill: nothing changes");
    }
}

#[cfg(test)]
#[path = "audio_stall_tests.rs"]
mod stall_tests;
