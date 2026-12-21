// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The DN2's sound for one deck, block by block: the ring's 42 channels at
//! 48 kHz in, seven stereo buses at the output's rate out: the DN2's main,
//! the four track groups (the deck's stems), the three effect returns
//! together, and the DN2's cue mix.
//!
//! The groups are summed before resampling (resampling is linear, so it is
//! the same sound for a quarter of the work). Every bus has its own
//! resampler, all fed the same ratio, so they stay in lockstep; the
//! `FillController` steers that ratio so the ring's fill stays on its
//! target. Nothing here allocates, locks or makes a system call after
//! `Engine::new`.

use crate::resample::{FillController, Frame, RESAMPLER_DELAY_FRAMES, Resampler, ring_target};
use crate::ring::{CAPACITY, CHANNELS, FrameSource, MARGIN};

/// The DN2's rate.
pub const IN_RATE: f64 = 48_000.0;
/// Frames per USB transfer: what lands in the ring at once.
pub const BURST_FRAMES: u32 = 168;
/// The fill target grows by this allowance for late transfers: the worst
/// USB gap measured was 33 ms.
pub const SAFETY_MS: u32 = 32;
/// The output drops a backlog above this many targets.
const BACKLOG_TARGETS: f64 = 6.0;

/// The DN2's channels: main, then 16 track pairs, three returns, the input.
pub const MAIN_LEFT: usize = 0;
pub const TRACK_LEFT: usize = 2;
pub const TRACKS: usize = 16;
pub const RETURNS_LEFT: [usize; 3] = [34, 36, 38];
/// The pair the DN2 puts its cue mix on (the cued track and the preview).
pub const CUE_LEFT: usize = 40;
/// Tracks per stem group: 1-4, 5-8, 9-12, 13-16.
pub const GROUP_TRACKS: usize = 4;
pub const GROUPS: usize = TRACKS / GROUP_TRACKS;

/// The buses, in the engine's output order.
pub const BUS_MAIN: usize = 0;
pub const BUS_GROUP: usize = 1;
pub const BUS_RETURNS: usize = BUS_GROUP + GROUPS;
pub const BUS_CUE: usize = BUS_RETURNS + 1;
pub const BUSES: usize = BUS_CUE + 1;

/// The left channel of each track of stem group `g` (0..4).
pub fn group_tracks(g: usize) -> impl Iterator<Item = usize> {
    (g * GROUP_TRACKS..(g + 1) * GROUP_TRACKS).map(|t| TRACK_LEFT + 2 * t)
}

/// The stems' gain to main from the DN2's pattern volume (0..127):
/// (v / 127)², measured at volume 100 (main = 0.62 × the sum of the
/// tracks).
pub fn stem_gain(pattern_volume: f32) -> f32 {
    let v = (pattern_volume / 127.0).clamp(0.0, 2.0);
    v * v
}

/// The pattern volume the stems are scaled for until the DN2 says another.
pub const DEFAULT_PATTERN_VOLUME: f32 = 100.0;

/// Bus `bus`'s frame from one 42-channel input frame. `cued`: the track the
/// DN2 cues, which has left its main and so leaves its group too.
fn bus_frame(bus: usize, row: &[f32], gain: f32, cued: Option<usize>) -> Frame {
    let pair = |l: usize| [row[l], row[l + 1]];
    let scaled = |f: Frame| [f[0] * gain, f[1] * gain];
    let sum = |lefts: &mut dyn Iterator<Item = usize>| {
        lefts.fold([0.0, 0.0], |acc, l| [acc[0] + row[l], acc[1] + row[l + 1]])
    };
    let cued_left = cued.map(|t| TRACK_LEFT + 2 * t);
    match bus {
        BUS_MAIN => pair(MAIN_LEFT),
        BUS_RETURNS => scaled(sum(&mut RETURNS_LEFT.into_iter())),
        BUS_CUE => scaled(pair(CUE_LEFT)),
        g => scaled(sum(
            &mut group_tracks(g - BUS_GROUP).filter(|l| Some(*l) != cued_left)
        )),
    }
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
}

#[derive(Debug)]
pub struct Engine {
    out_rate: f64,
    block: usize,
    max_block: usize,
    /// Fill target, input frames.
    target: f64,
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
    pub stats: Stats,
}

/// The fill target (input frames) for an output's block size and rate.
pub fn target_frames(block: usize, out_rate: f64) -> f64 {
    let jitter = (f64::from(SAFETY_MS) / 1000.0 * IN_RATE).round() as u32;
    ring_target(BURST_FRAMES, block as u32, IN_RATE, out_rate, jitter)
}

/// How late the DN2's sound is heard, in output frames: the fill target
/// plus the resampler's look-ahead.
pub fn latency_frames(block: usize, out_rate: f64) -> f64 {
    (target_frames(block, out_rate) + RESAMPLER_DELAY_FRAMES) * out_rate / IN_RATE
}

/// Above this fill the backlog is dropped; never more than the ring holds
/// before the reader would be overrun.
fn backlog_limit(target: f64, max_block: usize) -> f64 {
    let ring_room = (CAPACITY as u64 - MARGIN) as f64 - max_block as f64 * 2.0;
    (target * BACKLOG_TARGETS)
        .min(ring_room)
        .max(target + 2.0 * f64::from(BURST_FRAMES))
}

impl Engine {
    /// Allocates: call it off the audio thread. `block`: the output's usual
    /// block, which sizes the fill target (the latency); `max_block`: the
    /// most one `render` is asked for.
    pub fn new(out_rate: f64, block: usize, max_block: usize) -> Self {
        let max_block = max_block.max(block).max(1);
        let block = block.clamp(1, max_block);
        // The most input one block can need: the steered ratio is at most
        // 0.5 % above nominal.
        let stage_cap = (max_block as f64 * IN_RATE / out_rate * 1.01).ceil() as usize + 16;
        let target = target_frames(block, out_rate);
        Self {
            out_rate,
            block,
            max_block,
            target,
            ctl: FillController::new(IN_RATE, out_rate, target),
            rs: std::array::from_fn(|_| Resampler::new()),
            staging: vec![0.0; stage_cap * CHANNELS],
            staged: 0,
            stage_cap,
            out: vec![0.0; BUSES * 2 * max_block],
            phase: Phase::Priming,
            played: None,
            gain: stem_gain(DEFAULT_PATTERN_VOLUME),
            cue_pair: false,
            stats: Stats::default(),
        }
    }

    pub fn max_block(&self) -> usize {
        self.max_block
    }

    pub fn latency_frames(&self) -> f64 {
        latency_frames(self.block, self.out_rate)
    }

    /// The DN2's pattern volume, for the stems' level. Real-time safe.
    pub fn set_pattern_volume(&mut self, volume: f32) {
        self.gain = stem_gain(volume);
    }

    /// Forgets the stream position (a new ring): primes again.
    pub fn restart(&mut self) {
        self.phase = Phase::Priming;
        self.staged = 0;
        self.ctl = FillController::new(IN_RATE, self.out_rate, self.target);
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
                if fill > backlog_limit(self.target, self.max_block) {
                    self.stats.backlogs += 1;
                    src.skip((fill - self.target).floor() as u64);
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
        let mut used = 0;
        let mut made_all = n;
        for (bus, rs) in self.rs.iter_mut().enumerate() {
            let mut cur = 0usize;
            let mut pull = || {
                (cur < staged).then(|| {
                    let row = &staging[cur * CHANNELS..(cur + 1) * CHANNELS];
                    cur += 1;
                    if bus == BUS_CUE && !cue_pair {
                        [0.0; 2]
                    } else {
                        bus_frame(bus, row, gain, cued)
                    }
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
            self.restart();
            return 0;
        }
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

    #[test]
    fn the_groups_are_tracks_1_to_4_5_to_8_9_to_12_and_13_to_16() {
        let lefts: Vec<Vec<usize>> = (0..GROUPS).map(|g| group_tracks(g).collect()).collect();
        assert_eq!(lefts[0], [2, 4, 6, 8]);
        assert_eq!(lefts[1], [10, 12, 14, 16]);
        assert_eq!(lefts[2], [18, 20, 22, 24]);
        assert_eq!(lefts[3], [26, 28, 30, 32]);
    }

    #[test]
    fn a_group_frame_is_its_four_tracks_times_the_stem_gain() {
        let row: Vec<f32> = (0..CHANNELS).map(|c| c as f32).collect();
        let f = bus_frame(BUS_GROUP + 1, &row, 0.5, None);
        assert_eq!(
            f,
            [
                (10.0 + 12.0 + 14.0 + 16.0) * 0.5,
                (11.0 + 13.0 + 15.0 + 17.0) * 0.5
            ]
        );
        assert_eq!(bus_frame(BUS_MAIN, &row, 0.5, None), [0.0, 1.0]);
        assert_eq!(bus_frame(BUS_CUE, &row, 0.5, None), [20.0, 20.5]);
        assert_eq!(bus_frame(BUS_RETURNS, &row, 1.0, None), [108.0, 111.0]);
    }

    #[test]
    fn the_cued_track_leaves_its_group() {
        let row: Vec<f32> = (0..CHANNELS).map(|c| c as f32).collect();
        // Track 6 (index 5) is channels 12/13, in group 2.
        let f = bus_frame(BUS_GROUP + 1, &row, 1.0, Some(5));
        assert_eq!(f, [10.0 + 14.0 + 16.0, 11.0 + 15.0 + 17.0]);
        assert_eq!(
            bus_frame(BUS_GROUP, &row, 1.0, Some(5))[0],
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
        let target = target_frames(256, 48_000.0) as u64;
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

    #[test]
    fn the_latency_is_about_42_ms_at_48k_with_256_frames() {
        let ms = latency_frames(256, 48_000.0) / 48.0;
        // 168 + 256 + 1,536 + 64 + 2 frames.
        assert!((ms - 42.2).abs() < 0.1, "{ms} ms");
    }
}
