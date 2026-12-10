//! A fixed-size ring of the latest samples of one series. Nothing is
//! allocated after it is made, and it is `Copy`, so the screen takes a copy
//! under the lock in a few hundred bytes.

/// The last `N` values pushed, oldest first when read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring<const N: usize> {
    values: [f32; N],
    /// Where the next value goes.
    next: usize,
    len: usize,
}

impl<const N: usize> Default for Ring<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Ring<N> {
    pub const fn new() -> Self {
        Self {
            values: [0.0; N],
            next: 0,
            len: 0,
        }
    }

    /// Adds `value`; once the ring is full the oldest value goes.
    pub fn push(&mut self, value: f32) {
        if N == 0 {
            return;
        }
        self.values[self.next] = value;
        self.next = (self.next + 1) % N;
        self.len = (self.len + 1).min(N);
    }

    /// The newest value.
    pub fn last(&self) -> Option<f32> {
        (self.len > 0).then(|| self.values[(self.next + N - 1) % N])
    }

    /// The values from the oldest to the newest.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = f32> + Clone + '_ {
        let first = (self.next + N - self.len) % N.max(1);
        (0..self.len).map(move |i| self.values[(first + i) % N])
    }

    /// The largest value (`None` when empty).
    pub fn max(&self) -> Option<f32> {
        self.iter().reduce(f32::max)
    }
}

#[cfg(test)]
impl<const N: usize> Ring<N> {
    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_ring_has_nothing() {
        let r = Ring::<4>::new();
        assert!(r.is_empty());
        assert_eq!(r.last(), None);
        assert_eq!(r.max(), None);
        assert_eq!(r.iter().count(), 0);
    }

    #[test]
    fn values_come_back_oldest_first() {
        let mut r = Ring::<4>::new();
        for v in [1.0, 2.0, 3.0] {
            r.push(v);
        }
        assert_eq!(r.iter().collect::<Vec<_>>(), [1.0, 2.0, 3.0]);
        assert_eq!(r.last(), Some(3.0));
        assert_eq!(r.len(), 3);
    }

    #[test]
    fn the_oldest_goes_when_full() {
        let mut r = Ring::<3>::new();
        for v in 1..=5 {
            r.push(v as f32);
        }
        assert_eq!(r.iter().collect::<Vec<_>>(), [3.0, 4.0, 5.0]);
        assert_eq!(r.len(), 3);
        assert_eq!(r.max(), Some(5.0));
        assert_eq!(r.last(), Some(5.0));
    }

    #[test]
    fn a_ring_of_nothing_takes_nothing() {
        let mut r = Ring::<0>::new();
        r.push(1.0);
        assert!(r.is_empty());
    }
}
