//! What the Link thread tells the log: a line only when something changes,
//! and one line per kind of failure.

use std::collections::HashSet;
use std::hash::Hash;
use std::io::ErrorKind;
use std::net::SocketAddr;

use crate::wire::NodeId;

/// A node id as four hex digits: enough to tell nodes apart in a log.
pub(crate) fn short(id: NodeId) -> String {
    format!("{:02x}{:02x}", id.0[0], id.0[1])
}

/// A list of ids as `[ab12, cd34]`.
pub(crate) fn short_list(ids: &[NodeId]) -> String {
    let parts: Vec<String> = ids.iter().copied().map(short).collect();
    format!("[{}]", parts.join(", "))
}

/// Remembers what was last reported; `changed` is true only when the new
/// value differs, so a steady state logs once.
#[derive(Debug)]
pub(crate) struct OnChange<T: PartialEq> {
    last: Option<T>,
}

impl<T: PartialEq> OnChange<T> {
    pub(crate) fn new() -> Self {
        Self { last: None }
    }

    pub(crate) fn changed(&mut self, now: T) -> bool {
        if self.last.as_ref() == Some(&now) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// A socket step and, for a send, where it went.
pub(crate) type Step = (&'static str, Option<SocketAddr>);

/// The failures of one interface's sockets, already reported.
pub(crate) type Failures = Once<(Step, ErrorKind)>;

/// Whether this result is a failure to report. Each destination counts on
/// its own: a send that works does not let another destination's failure be
/// reported again.
pub(crate) fn news(failed: &mut Failures, step: Step, r: &std::io::Result<()>) -> bool {
    match r {
        Ok(()) => {
            failed.clear_all(step);
            false
        }
        Err(e) => e.kind() != ErrorKind::WouldBlock && failed.first((step, e.kind())),
    }
}

/// What to add to a failed send, when the error has a likely reason.
pub(crate) fn hint(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::HostUnreachable => {
            "; the system or a firewall may be keeping this app off the local network"
        }
        _ => "",
    }
}

/// Lets each failure through once: the key is where and what failed.
#[derive(Debug)]
pub(crate) struct Once<K: Hash + Eq> {
    seen: HashSet<K>,
}

impl<S: Hash + Eq + Copy, K: Hash + Eq + Copy> Once<(S, K)> {
    /// Every failure of one step may be reported again.
    pub(crate) fn clear_all(&mut self, step: S) {
        self.seen.retain(|(s, _)| *s != step);
    }
}

impl<K: Hash + Eq> Once<K> {
    pub(crate) fn new() -> Self {
        Self {
            seen: HashSet::new(),
        }
    }

    pub(crate) fn first(&mut self, key: K) -> bool {
        self.seen.insert(key)
    }

    /// A key that works again may be reported again if it fails later.
    pub(crate) fn clear(&mut self, key: &K) {
        self.seen.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_four_hex_digits() {
        let id = NodeId([0xab, 0x12, 0xff, 0, 0, 0, 0, 0]);
        assert_eq!(short(id), "ab12");
        assert_eq!(
            short_list(&[id, NodeId([1, 2, 0, 0, 0, 0, 0, 0])]),
            "[ab12, 0102]"
        );
        assert_eq!(short_list(&[]), "[]");
    }

    #[test]
    fn a_steady_value_is_reported_once() {
        let mut c = OnChange::new();
        assert!(c.changed(0));
        assert!(!c.changed(0));
        assert!(c.changed(1));
        assert!(c.changed(0));
    }

    #[test]
    fn a_working_destination_does_not_repeat_another_ones_failure() {
        let mut failed = Failures::new();
        let group = ("send", Some("224.76.78.75:20808".parse().unwrap()));
        let peer = ("send", Some("192.168.1.7:20809".parse().unwrap()));
        let refused = || Err(std::io::Error::from(ErrorKind::HostUnreachable));
        assert!(news(&mut failed, group, &refused()));
        for _ in 0..3 {
            assert!(!news(&mut failed, peer, &Ok(())));
            assert!(!news(&mut failed, group, &refused()), "already said");
        }
        assert!(news(&mut failed, peer, &refused()), "its own first failure");
        assert!(!news(&mut failed, group, &Ok(())));
        assert!(news(&mut failed, group, &refused()), "worked in between");
        let busy = Err(std::io::Error::from(ErrorKind::WouldBlock));
        assert!(!news(&mut failed, ("receive", None), &busy));
    }

    #[test]
    fn a_failure_is_reported_once_until_it_clears() {
        let mut o = Once::new();
        assert!(o.first(("en0", "join")));
        assert!(!o.first(("en0", "join")));
        assert!(o.first(("en1", "join")));
        o.clear(&("en0", "join"));
        assert!(o.first(("en0", "join")));
        o.clear_all("en1");
        assert!(o.first(("en1", "join")));
    }
}
