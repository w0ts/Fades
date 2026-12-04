//! A different handful of tracks at each launch while nothing is playing:
//! drawn at random, shown in the list's own order, and kept while the app
//! runs so the list does not move under the hand.

/// How many tracks are shown.
pub const SAMPLE: usize = 200;
/// A ranked list is drawn from its best tracks only.
pub const RANKED_POOL: usize = 600;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// `n` of `items` drawn with `seed`, in their order; from the best
/// [`RANKED_POOL`] when `ranked`.
pub fn sample<T: Clone>(items: &[T], ranked: bool, n: usize, seed: u64) -> Vec<T> {
    let pool = if ranked {
        &items[..items.len().min(RANKED_POOL)]
    } else {
        items
    };
    if pool.len() <= n {
        return pool.to_vec();
    }
    let mut state = seed;
    let mut index: Vec<usize> = (0..pool.len()).collect();
    for i in 0..n {
        let j = i + (next(&mut state) % (pool.len() - i) as u64) as usize;
        index.swap(i, j);
    }
    let mut chosen = index[..n].to_vec();
    chosen.sort_unstable();
    chosen.into_iter().map(|i| pool[i].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draw_keeps_order_and_repeats_with_its_seed() {
        let items: Vec<usize> = (0..1000).collect();
        let a = sample(&items, true, SAMPLE, 7);
        assert_eq!(a.len(), SAMPLE);
        assert!(a.windows(2).all(|w| w[0] < w[1]));
        assert!(a.iter().all(|i| *i < RANKED_POOL));
        assert_eq!(a, sample(&items, true, SAMPLE, 7));
        assert_ne!(a, sample(&items, true, SAMPLE, 8));
        assert!(
            sample(&items, false, SAMPLE, 7)
                .iter()
                .any(|i| *i >= RANKED_POOL)
        );
        assert_eq!(sample(&items[..5], false, SAMPLE, 1), [0, 1, 2, 3, 4]);
    }
}
