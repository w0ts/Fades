//! The request numbers of this client. Several hosts talk to one Digitone
//! over the same port, and every reply comes back to all of them: each host
//! keeps to its own range of numbers and takes only the replies inside it.
//! This client counts `FIRST ..= LAST` and wraps inside it (bit 15, the
//! transfer's "pause the engine" mark, is never set).

/// The first number of this client's range.
pub const FIRST: u16 = 0x6000;
/// The last one; the next after it is `FIRST` again.
pub const LAST: u16 = 0x6FFF;
/// The size of the range, a power of two.
const SPAN: u16 = LAST - FIRST + 1;
/// `after` within this distance (exclusive of 0) is "after", beyond it
/// "before".
pub const HALF: u16 = SPAN / 2 - 1;

/// A reply with this number answers one of this client's requests.
#[must_use]
pub fn ours(seq: u16) -> bool {
    (FIRST..=LAST).contains(&seq)
}

/// The number after `seq` (the first one when `seq` is not in the range).
#[must_use]
pub fn next(seq: u16) -> u16 {
    if ours(seq) && seq != LAST {
        seq + 1
    } else {
        FIRST
    }
}

/// How far `a` is after `b`, both in the range: `0 .. SPAN`; "after" when
/// `1 ..= HALF`.
#[must_use]
pub fn after(a: u16, b: u16) -> u16 {
    a.wrapping_sub(b) & (SPAN - 1)
}

/// `a` was sent after `b`.
#[must_use]
pub fn is_after(a: u16, b: u16) -> bool {
    (1..=HALF).contains(&after(a, b))
}
