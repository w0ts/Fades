//! The hybrid logical clock that orders every edit.
//!
//! A [`Clock`] is the wall time in milliseconds, a counter for edits in the
//! same millisecond, and the device that made the edit. Clocks compare in that
//! order, so two devices never produce equal clocks and a tie in wall time
//! is settled the same way everywhere. A device keeps an [`Hlc`] that moves
//! forward past every clock it has seen, so an edit made after receiving
//! another device's edit always orders after it, even when the two
//! wall clocks disagree.

use std::fmt;

/// One edit's position in the global order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Clock {
    pub wall: u64,
    pub counter: u32,
    pub device: String,
}

impl Clock {
    pub fn new(wall: u64, counter: u32, device: impl Into<String>) -> Self {
        Self {
            wall,
            counter,
            device: device.into(),
        }
    }

    /// A clock for a change made at `now_ms` by `device`, past `latest` (the
    /// latest one it has to win over).
    pub fn after(latest: Option<&Self>, now_ms: u64, device: &str) -> Self {
        match latest {
            Some(l) if l.wall >= now_ms => Self::new(l.wall, l.counter.saturating_add(1), device),
            _ => Self::new(now_ms, 0, device),
        }
    }

    /// `<wall:16 digits>-<counter:8 digits>-<device>`: the text order is the
    /// clock order, so SQL can compare clocks as text.
    pub fn text(&self) -> String {
        format!("{:016}-{:08}-{}", self.wall, self.counter, self.device)
    }

    /// The clock a text names, `None` for anything that is not one.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.splitn(3, '-');
        let wall = parts.next()?.parse().ok()?;
        let counter = parts.next()?.parse().ok()?;
        let device = parts.next()?;
        (!device.is_empty()).then(|| Self::new(wall, counter, device))
    }
}

impl fmt::Display for Clock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

/// A device's own clock state: the highest `(wall, counter)` it has made or
/// seen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hlc {
    wall: u64,
    counter: u32,
}

impl Hlc {
    /// Reads the state saved by [`Hlc::text`].
    pub fn parse(text: &str) -> Self {
        let mut parts = text.split(',');
        let wall = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let counter = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        Self { wall, counter }
    }

    pub fn text(self) -> String {
        format!("{},{}", self.wall, self.counter)
    }

    /// The clock for an edit made at `change_ms` by `device`: later than
    /// everything this state has made or seen.
    pub fn tick(&mut self, change_ms: u64, device: &str) -> Clock {
        if change_ms > self.wall {
            self.wall = change_ms;
            self.counter = 0;
        } else {
            self.counter = self.counter.saturating_add(1);
        }
        Clock::new(self.wall, self.counter, device)
    }

    /// Moves past a clock received from another device.
    pub fn observe(&mut self, seen: &Clock) {
        if (seen.wall, seen.counter) > (self.wall, self.counter) {
            self.wall = seen.wall;
            self.counter = seen.counter;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trips_and_orders_like_the_clock() {
        let a = Clock::new(5, 0, "AAA-BBB");
        let b = Clock::new(5, 1, "AAA-BBB");
        let c = Clock::new(6, 0, "A");
        assert_eq!(Clock::parse(&a.text()), Some(a.clone()));
        assert!(a < b && b < c);
        assert!(a.text() < b.text() && b.text() < c.text());
        assert_eq!(Clock::parse("nonsense"), None);
        assert_eq!(Clock::parse("1-2-"), None);
    }

    #[test]
    fn ticks_are_strictly_increasing_and_follow_seen_clocks() {
        let mut hlc = Hlc::default();
        let first = hlc.tick(1000, "A");
        let second = hlc.tick(900, "A");
        assert!(second > first);
        hlc.observe(&Clock::new(5000, 3, "B"));
        let third = hlc.tick(1100, "A");
        assert!(third > Clock::new(5000, 3, "B"));
        assert_eq!(Hlc::parse(&hlc.text()), hlc);
    }
}
