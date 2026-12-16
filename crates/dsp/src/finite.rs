//! Keeps samples that are not numbers (NaN, infinity) out of the sound. One
//! of them in a recursive filter, a delay line or a limiter stays there for
//! good and silences everything after it, so each part of the audio path
//! looks at what it made, a whole block at a time: a block with such a
//! sample plays as silence, and the part that made it starts over.
//!
//! What is caught is counted here (atomics only, safe on the audio thread)
//! and logged by the engine's reporter thread.

use std::sync::atomic::{AtomicU64, Ordering};

/// Where in the audio path a block was caught.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// A deck, a sample deck or the preview player, with its stem controls.
    Source,
    /// A device input.
    Input,
    /// The effects and the stems' mastering.
    Effects,
    /// A mixer channel's EQ and filter.
    Channel,
    /// The master, the headphones or the outputs to an external mixer.
    Master,
}

impl Place {
    pub const ALL: [Self; 5] = [
        Self::Source,
        Self::Input,
        Self::Effects,
        Self::Channel,
        Self::Master,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Input => "input",
            Self::Effects => "effects",
            Self::Channel => "mixer channel",
            Self::Master => "master",
        }
    }
}

/// Blocks caught so far, per place, ever.
static CAUGHT: [AtomicU64; Place::ALL.len()] = [const { AtomicU64::new(0) }; Place::ALL.len()];

/// Blocks caught so far in each place (`Place::ALL`'s order).
pub fn caught() -> [u64; Place::ALL.len()] {
    std::array::from_fn(|i| CAUGHT[i].load(Ordering::Relaxed))
}

/// Counts a block caught in `place`.
pub fn note(place: Place) {
    CAUGHT[place as usize].fetch_add(1, Ordering::Relaxed);
}

/// Whether every sample is a finite number. Looks at the bits (an exponent
/// of all ones is NaN or infinity) without a branch per sample, so it runs
/// on vectors of samples.
#[inline]
pub fn all_finite(block: &[f32]) -> bool {
    const EXPONENT: u32 = 0x7f80_0000;
    block
        .iter()
        .fold(0u32, |most, x| most.max(x.to_bits() & EXPONENT))
        < EXPONENT
}

/// Whether `block` may play. If not it is silenced and counted, and the
/// caller makes the part it came from start over. A block that may play is
/// left as it is.
#[inline]
#[must_use]
pub fn keep(place: Place, block: &mut [f32]) -> bool {
    if all_finite(block) {
        return true;
    }
    silence(place, block);
    false
}

#[cold]
fn silence(place: Place, block: &mut [f32]) {
    block.fill(0.0);
    note(place);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_sample_that_is_not_a_number_is_found_wherever_it_is() {
        for len in [1usize, 2, 7, 8, 64, 513] {
            for at in 0..len {
                for bad in [f32::NAN, -f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                    let mut block = vec![0.25f32; len];
                    assert!(all_finite(&block));
                    block[at] = bad;
                    assert!(!all_finite(&block), "{bad} at {at} of {len}");
                }
            }
        }
        assert!(all_finite(&[]));
    }

    #[test]
    fn a_block_of_numbers_is_left_bit_for_bit() {
        let numbers = [
            0.0,
            -0.0,
            1.0,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            f32::from_bits(1),
            -1e-42,
        ];
        let mut block = numbers;
        assert!(keep(Place::Source, &mut block));
        assert_eq!(block.map(f32::to_bits), numbers.map(f32::to_bits));
    }

    #[test]
    fn a_block_that_is_not_kept_is_silent_and_counted() {
        let before = caught()[Place::Input as usize];
        let mut block = [0.5, f32::NAN, 0.5];
        assert!(!keep(Place::Input, &mut block));
        assert_eq!(block, [0.0; 3]);
        assert_eq!(caught()[Place::Input as usize], before + 1);
    }
}
