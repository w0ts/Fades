//! Version vectors: one counter per device, as in the protocol. A file's
//! vector says who changed it how often; comparing two tells whether one
//! change includes the other or whether both devices changed the file
//! without knowing of each other (a conflict).

use std::cmp::Ordering as Cmp;

use crate::proto::{Counter, Vector};

/// How two vectors relate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Equal,
    /// The first includes everything of the second and more.
    Greater,
    /// The second includes everything of the first and more.
    Lesser,
    /// Each has changes the other lacks.
    Concurrent,
}

fn counters(v: Option<&Vector>) -> &[Counter] {
    v.map_or(&[], |v| v.counters.as_slice())
}

fn value_of(v: &[Counter], id: u64) -> u64 {
    v.iter().find(|c| c.id == id).map_or(0, |c| c.value)
}

/// Compares two vectors. A missing counter counts as 0.
pub fn compare(a: Option<&Vector>, b: Option<&Vector>) -> Order {
    let (a, b) = (counters(a), counters(b));
    let (mut a_more, mut b_more) = (false, false);
    for c in a.iter().chain(b.iter()) {
        match value_of(a, c.id).cmp(&value_of(b, c.id)) {
            Cmp::Greater => a_more = true,
            Cmp::Less => b_more = true,
            Cmp::Equal => {}
        }
    }
    match (a_more, b_more) {
        (false, false) => Order::Equal,
        (true, false) => Order::Greater,
        (false, true) => Order::Lesser,
        (true, true) => Order::Concurrent,
    }
}

fn sorted(mut list: Vec<Counter>) -> Vec<Counter> {
    list.sort_by_key(|c| c.id);
    list
}

/// The vector after `id` changed the file: its counter becomes the larger of
/// "one more than before" and the clock `now_secs` (so counters of devices
/// that never talked still order roughly by time).
pub fn bump(v: Option<&Vector>, id: u64, now_secs: u64) -> Vector {
    let mut list = counters(v).to_vec();
    match list.iter_mut().find(|c| c.id == id) {
        Some(c) => c.value = (c.value + 1).max(now_secs),
        None => list.push(Counter {
            id,
            value: now_secs.max(1),
        }),
    }
    Vector {
        counters: sorted(list),
    }
}

/// The smallest vector that includes both.
pub fn merge(a: Option<&Vector>, b: Option<&Vector>) -> Vector {
    let mut list = counters(a).to_vec();
    for c in counters(b) {
        match list.iter_mut().find(|x| x.id == c.id) {
            Some(x) => x.value = x.value.max(c.value),
            None => list.push(c.clone()),
        }
    }
    Vector {
        counters: sorted(list),
    }
}

/// A vector with a single counter.
pub fn single(id: u64, value: u64) -> Vector {
    Vector {
        counters: vec![Counter {
            id,
            value: value.max(1),
        }],
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(pairs: &[(u64, u64)]) -> Vector {
        Vector {
            counters: pairs
                .iter()
                .map(|&(id, value)| Counter { id, value })
                .collect(),
        }
    }

    #[test]
    fn comparison_covers_the_four_cases() {
        let a = v(&[(1, 2), (2, 1)]);
        assert_eq!(compare(Some(&a), Some(&a)), Order::Equal);
        assert_eq!(compare(Some(&a), Some(&v(&[(1, 1)]))), Order::Greater);
        assert_eq!(compare(Some(&v(&[(1, 1)])), Some(&a)), Order::Lesser);
        assert_eq!(
            compare(Some(&a), Some(&v(&[(1, 1), (3, 5)]))),
            Order::Concurrent
        );
        assert_eq!(compare(None, None), Order::Equal);
        assert_eq!(compare(Some(&a), None), Order::Greater);
        assert_eq!(compare(None, Some(&a)), Order::Lesser);
    }

    #[test]
    fn bump_grows_and_keeps_order() {
        let a = bump(None, 5, 100);
        assert_eq!(a.counters[0].value, 100);
        let b = bump(Some(&a), 5, 50);
        assert_eq!(b.counters[0].value, 101, "never goes back");
        let c = bump(Some(&b), 2, 10);
        assert_eq!(c.counters.iter().map(|c| c.id).collect::<Vec<_>>(), [2, 5]);
        assert_eq!(compare(Some(&c), Some(&a)), Order::Greater);
    }

    #[test]
    fn merge_includes_both_and_resolves_a_conflict() {
        let a = v(&[(1, 3)]);
        let b = v(&[(2, 4)]);
        assert_eq!(compare(Some(&a), Some(&b)), Order::Concurrent);
        let m = merge(Some(&a), Some(&b));
        assert_eq!(compare(Some(&m), Some(&a)), Order::Greater);
        assert_eq!(compare(Some(&m), Some(&b)), Order::Greater);
        let resolved = bump(Some(&m), 1, 0);
        assert_eq!(compare(Some(&resolved), Some(&m)), Order::Greater);
    }
}
