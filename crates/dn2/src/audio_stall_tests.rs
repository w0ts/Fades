// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The output stops asking for sound for a moment (a Bluetooth output,
//! measured 114 and 132 ms) while the box writes on: the deck must be back
//! on its target at once, without running dry again and again.

use super::*;

/// The box's ring as dn2d fills it: `burst` frames every `burst / 48 kHz`.
struct Box48 {
    burst: u64,
    written: u64,
    pos: u64,
}

impl Box48 {
    fn at(&mut self, t: f64) {
        let bursts = (t * IN_RATE / self.burst as f64).floor() as u64;
        self.written = self.written.max(bursts * self.burst);
    }
}

impl FrameSource for Box48 {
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
        out[..n * CHANNELS].fill(0.25);
        self.pos += n as u64;
        n
    }
    fn skip(&mut self, frames: u64) -> u64 {
        let n = frames.min(self.available());
        self.pos += n;
        n
    }
}

/// What one run of the output showed.
#[derive(Debug, Default)]
struct Run {
    /// Underruns per second of output.
    dry: Vec<u64>,
    /// Silent blocks per second.
    silent: Vec<u64>,
    /// Ring frames dropped (backlogs and returns).
    dropped: u64,
    /// The fill (ring + staged) at the last block, and the target.
    fill: f64,
    target: f64,
}

const OUT: f64 = 44_100.0;
const BLOCK: usize = 320;

/// How the output asks for sound: `n` frames a call, in batches of calls
/// made at once every `every` seconds (one call a batch: an even pace).
#[derive(Debug, Clone, Copy)]
struct Pace {
    n: usize,
    every: f64,
}

impl Pace {
    /// 320 frames at 44.1 kHz, one call every 7.3 ms.
    const EVEN: Self = Self {
        n: BLOCK,
        every: BLOCK as f64 / OUT,
    };

    fn calls(self) -> usize {
        ((self.every * OUT / self.n as f64).round() as usize).max(1)
    }
}

/// `secs` of a 44.1 kHz output sized for 320-frame blocks, asking at
/// `pace` (`after` once the first stall is over), standing still for `ms`
/// at each of `stalls` (seconds).
fn run(safety_ms: f32, (pace, after): (Pace, Pace), stalls: &[(f64, f64)], secs: usize) -> Run {
    let fill = Fill {
        safety_ms,
        blocks: transfer::DEFAULT_BLOCKS,
        burst: Some(168),
    };
    let mut e = Engine::new(OUT, BLOCK, 4096);
    e.set_fill(fill);
    let mut src = Box48 {
        burst: 168,
        written: 0,
        pos: 0,
    };
    let mut r = Run {
        dry: vec![0; secs],
        silent: vec![0; secs],
        ..Run::default()
    };
    let mut pace = pace;
    let mut t = 0.0;
    let mut stalls = stalls.iter().copied().peekable();
    while t < secs as f64 {
        if let Some((at, ms)) = stalls.peek().copied()
            && t >= at
        {
            t += ms / 1000.0;
            stalls.next();
            pace = after;
        }
        src.at(t);
        let s = (t as usize).min(secs - 1);
        for _ in 0..pace.calls() {
            let before = e.stats.underruns;
            e.render(&mut src, pace.n);
            r.dry[s] += e.stats.underruns - before;
            r.silent[s] += u64::from(e.played().is_none());
        }
        t += pace.every;
    }
    r.dropped = e.stats.trimmed + e.stats.away_frames;
    r.fill = src.available() as f64 + e.staged as f64;
    r.target = e.target;
    r
}

/// The safeties the deck offers around the User's.
const SAFETIES: [f32; 3] = [2.0, 6.5, SAFETY_MS];

/// After a stall a Bluetooth output may ask in larger steps: one call of
/// 882 frames every 20 ms, or three 320-frame calls at once every 21.8 ms.
const BIG: Pace = Pace {
    n: 882,
    every: 0.02,
};
const BATCHED: Pace = Pace {
    n: BLOCK,
    every: 3.0 * BLOCK as f64 / OUT,
};

fn report(what: &str, r: &Run) {
    eprintln!(
        "{what}: dry/s {:?} silent/s {:?} dropped {} fill {:.0} target {:.0}",
        r.dry, r.silent, r.dropped, r.fill, r.target
    );
}

#[test]
fn the_output_s_steady_pace_never_runs_dry_nor_drops_a_backlog() {
    for safety in SAFETIES {
        let r = run(safety, (Pace::EVEN, Pace::EVEN), &[], 10);
        assert_eq!(r.dry.iter().sum::<u64>(), 0, "{safety} ms: {r:?}");
        assert_eq!(r.dropped, 0, "{safety} ms: {r:?}");
        // an output asking in larger steps from the start: sized for them
        // within its first blocks
        for pace in [BIG, BATCHED] {
            let r = run(safety, (pace, pace), &[], 10);
            let what = format!("{safety} ms, {pace:?}");
            report(&what, &r);
            assert!(r.dry[0] <= 2, "{what}: {r:?}");
            assert_eq!(r.dry[1..].iter().sum::<u64>(), 0, "{what}: {r:?}");
        }
    }
}

/// After the stall: no dry block after the first half second, at most one
/// silent prime, and the fill back near the target.
fn assert_steady_after(what: &str, r: &Run, from: usize) {
    report(what, r);
    let dry: u64 = r.dry[from + 1..].iter().sum();
    assert_eq!(dry, 0, "{what}: dry after recovery {r:?}");
    assert!(
        r.dry[from] <= 2,
        "{what}: more than one prime in the stall's second {r:?}"
    );
    assert!(
        (r.fill - r.target).abs() < r.target,
        "{what}: fill {} vs target {}",
        r.fill,
        r.target
    );
}

#[test]
fn a_stalled_output_is_steady_again_at_once() {
    for safety in SAFETIES {
        for ms in [114.0, 132.0, 200.0] {
            for after in [Pace::EVEN, BIG, BATCHED] {
                let r = run(safety, (Pace::EVEN, after), &[(2.0, ms)], 13);
                let what = format!("{safety} ms safety, {ms} ms stall, then {after:?}");
                assert_steady_after(&what, &r, 2);
            }
        }
    }
}

#[test]
fn stalls_every_few_seconds_leave_no_dry_loop() {
    let stalls: Vec<(f64, f64)> = (0..5)
        .map(|k| {
            (
                2.0 + 3.0 * f64::from(k),
                [114.0, 132.0, 200.0][k as usize % 3],
            )
        })
        .collect();
    for safety in SAFETIES {
        for after in [Pace::EVEN, BIG, BATCHED] {
            let r = run(safety, (Pace::EVEN, after), &stalls, 27);
            let what = format!("{safety} ms safety, stalls every 3 s, then {after:?}");
            report(&what, &r);
            let dry: u64 = r.dry[17..].iter().sum();
            assert_eq!(dry, 0, "{what}: {r:?}");
            for s in [2usize, 5, 8, 11, 14] {
                let around: u64 = r.dry[s + 1..s + 3].iter().sum();
                assert_eq!(around, 0, "{what}: dry after the stall at {s} s {r:?}");
            }
        }
    }
}
