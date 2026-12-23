//! A different handful of tracks while nothing is playing: drawn at random
//! and kept until the next draw, so the list does not move under the hand.
//! A ranked draw shows in the ranking's order; any other in the draw's own,
//! random order (the User, 2026-12-23).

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

/// `n` of `items` drawn with `seed`: from the best [`RANKED_POOL`] and in
/// their order when `ranked`, otherwise in the order drawn.
pub fn sample<T: Clone>(items: &[T], ranked: bool, n: usize, seed: u64) -> Vec<T> {
    let pool = if ranked {
        &items[..items.len().min(RANKED_POOL)]
    } else {
        items
    };
    let n = n.min(pool.len());
    let mut state = seed;
    let mut index: Vec<usize> = (0..pool.len()).collect();
    for i in 0..n {
        let j = i + (next(&mut state) % (pool.len() - i) as u64) as usize;
        index.swap(i, j);
    }
    let mut chosen = index[..n].to_vec();
    if ranked {
        chosen.sort_unstable();
    }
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
        assert_eq!(sample(&items[..5], true, SAMPLE, 1), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn an_unranked_draw_shows_in_a_new_order_with_each_seed() {
        let items: Vec<usize> = (0..1000).collect();
        let a = sample(&items, false, SAMPLE, 7);
        assert!(a.iter().any(|i| *i >= RANKED_POOL));
        assert!(!a.windows(2).all(|w| w[0] < w[1]));
        let b = sample(&items, false, SAMPLE, 8);
        assert_ne!(a[..10], b[..10]);
        // A small list is all shown, its order still drawn.
        let mut few = sample(&items[..5], false, SAMPLE, 3);
        assert_ne!(few, sample(&items[..5], false, SAMPLE, 4));
        few.sort_unstable();
        assert_eq!(few, [0, 1, 2, 3, 4]);
    }
}
