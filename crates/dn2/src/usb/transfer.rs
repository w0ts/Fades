// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The USB transfer size a box streams with: blocks of 7 frames per IN
//! transfer. A smaller transfer lands in the deck's ring sooner (less
//! latency) and comes more often. Pure: the deck's settings, the engine's
//! fill target and the stream all size themselves from here.

use super::blocks::{FRAMES_PER_BLOCK, SAMPLE_RATE};

/// The sizes a deck may pick, in blocks per transfer, largest first. Under
/// 10 blocks a transfer can hang a box.
pub const CHOICES: [usize; 4] = [24, 16, 12, 10];
/// The size every box streamed with before the choice: 3.5 ms.
pub const DEFAULT_BLOCKS: usize = 24;
/// The most IN transfers kept in flight.
pub const MAX_IN_FLIGHT: usize = 32;
/// The thread stall the queued IN transfers are sized for, in frames: 12
/// transfers of the default size (42 ms), as the stream always queued.
pub const QUEUED_FRAMES: usize = 12 * DEFAULT_BLOCKS * FRAMES_PER_BLOCK;

/// The allowed size nearest to `blocks` (a tie goes to the larger, safer
/// one); anything out of range is clamped first.
pub fn allowed(blocks: usize) -> usize {
    let lo = CHOICES[CHOICES.len() - 1];
    let hi = CHOICES[0];
    let b = blocks.clamp(lo, hi);
    CHOICES
        .iter()
        .copied()
        .min_by_key(|&c| (c.abs_diff(b), usize::MAX - c))
        .unwrap_or(DEFAULT_BLOCKS)
}

/// Frames one transfer of `blocks` carries (an allowed size).
pub fn frames(blocks: usize) -> u32 {
    (allowed(blocks) * FRAMES_PER_BLOCK) as u32
}

/// The time one transfer of `blocks` covers, ms.
pub fn period_ms(blocks: usize) -> f64 {
    f64::from(frames(blocks)) / SAMPLE_RATE * 1000.0
}

/// IN transfers to keep in flight with `blocks` per transfer: enough to
/// queue the same time as 12 transfers of the default size, so the stream
/// rides out the same thread stall whatever the size.
pub fn in_flight(blocks: usize) -> usize {
    let per = frames(blocks) as usize;
    QUEUED_FRAMES.div_ceil(per).min(MAX_IN_FLIGHT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choices_are_3_5_to_1_5_ms() {
        let ms: Vec<f64> = CHOICES.iter().map(|&b| period_ms(b)).collect();
        assert!((ms[0] - 3.5).abs() < 1e-9);
        assert!((ms[1] - 7.0 / 3.0).abs() < 1e-9);
        assert!((ms[2] - 1.75).abs() < 1e-9);
        assert!((ms[3] - 70.0 / 48.0).abs() < 1e-9);
        assert_eq!(CHOICES.map(frames), [168, 112, 84, 70]);
    }

    #[test]
    fn any_size_becomes_an_allowed_one() {
        for c in CHOICES {
            assert_eq!(allowed(c), c);
        }
        assert_eq!(allowed(0), 10);
        assert_eq!(allowed(6), 10);
        assert_eq!(allowed(500), 24);
        assert_eq!(allowed(11), 12, "a tie: the larger");
        assert_eq!(allowed(14), 16, "a tie: the larger");
        assert_eq!(allowed(20), 24, "a tie: the larger");
        assert_eq!(allowed(19), 16);
    }

    #[test]
    fn smaller_transfers_keep_more_in_flight_for_the_same_stall() {
        assert_eq!(CHOICES.map(in_flight), [12, 18, 24, 29]);
        for c in CHOICES {
            let queued = in_flight(c) * frames(c) as usize;
            assert!(queued >= QUEUED_FRAMES, "{c} blocks queue {queued}");
            // what the queue rides out: (in flight - 1) periods, never
            // under the 33.3 ms worst gap measured on 2026-12-17
            let headroom = (in_flight(c) - 1) as f64 * period_ms(c);
            assert!(headroom >= 33.3, "{c} blocks: {headroom} ms");
        }
    }
}
