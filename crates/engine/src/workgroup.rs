//! The channel workers' audio work interval, on Apple platforms.
//!
//! The scheduler there serves real-time audio threads by workgroup: the
//! threads of one group work towards one deadline, and the system keeps
//! enough fast cores and clock for the group to meet it. The audio thread is
//! in the device's group (the system puts it there); a channel worker
//! outside any group is a lone real-time thread, which the scheduler may
//! put on the audio thread's own core while other work fills the rest.
//!
//! The device's own group is not reachable here (the audio library keeps
//! the output unit to itself), so each worker makes a work interval of its
//! own, joins it when it starts and leaves it when it stops. Each time the
//! audio thread sends it channels, the worker opens one instance of the
//! interval that began when the audio thread sent them and is due one
//! device period later (the callback's own deadline), and closes it when
//! the channels are back. The audio thread only notes the time it sends
//! (`workgroup_ffi::now_ticks`, one atomic store): the interval calls must
//! come from a member, and the audio thread is already in the device's group.
//!
//! On by default. `FADES_AUDIO_WORKGROUP=0` (or `1`) decides for a run; the
//! app may decide too ([`set_audio_workgroup`], from its diagnostic switches),
//! the environment winning. Read when the workers start.

use std::sync::atomic::{AtomicU8, Ordering};

use crate::workgroup_ffi::{self, Interval, Membership};

/// The environment variable that turns the work interval on (`1`) or off
/// (`0`) for a run.
pub const ENV: &str = "FADES_AUDIO_WORKGROUP";

/// The app's choice: none, off or on.
static APP_CHOICE: AtomicU8 = AtomicU8::new(NONE);
const NONE: u8 = 0;
const OFF: u8 = 1;
const ON: u8 = 2;

/// The app's choice for the workers started from now on (the environment
/// variable [`ENV`] wins over it).
pub fn set_audio_workgroup(on: bool) {
    APP_CHOICE.store(if on { ON } else { OFF }, Ordering::Relaxed);
}

fn app_choice() -> Option<bool> {
    match APP_CHOICE.load(Ordering::Relaxed) {
        OFF => Some(false),
        ON => Some(true),
        _ => None,
    }
}

/// Whether the workers join a work interval, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    On,
    Off(Why),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// Not an Apple platform with work intervals.
    Unsupported,
    /// [`ENV`] said so.
    Environment,
    /// The app said so ([`set_audio_workgroup`]).
    App,
}

impl Choice {
    pub(crate) fn describe(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off(Why::Unsupported) => "off (not on this platform)",
            Self::Off(Why::Environment) => "off (FADES_AUDIO_WORKGROUP)",
            Self::Off(Why::App) => "off (the app's diagnostic switch)",
        }
    }
}

/// A switch's value as on or off; `None` for anything else.
pub(crate) fn parse_switch(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// The choice from what is known: whether the platform has work intervals,
/// the environment variable's value as parsed and the app's choice. On when
/// neither says.
pub(crate) fn decide(supported: bool, env: Option<bool>, app: Option<bool>) -> Choice {
    match (supported, env, app) {
        (false, _, _) => Choice::Off(Why::Unsupported),
        (true, Some(false), _) => Choice::Off(Why::Environment),
        (true, None, Some(false)) => Choice::Off(Why::App),
        (true, Some(true) | None, _) => Choice::On,
    }
}

/// The choice for workers starting now: reads [`ENV`] and the app's choice.
/// Not for the audio thread (it reads the environment).
pub(crate) fn choice() -> Choice {
    let raw = fades_formats::env::var(ENV);
    let env = raw.as_deref().and_then(parse_switch);
    if let (Some(raw), None) = (&raw, env) {
        log::warn!("{ENV}={raw} is neither 0 nor 1: ignored");
    }
    decide(workgroup_ffi::SUPPORTED, env, app_choice())
}

/// `ns` nanoseconds in ticks of a clock of `numer / denom` ns per tick.
pub(crate) fn ticks_from_ns(ns: u64, (numer, denom): (u32, u32)) -> u64 {
    let ticks = u128::from(ns) * u128::from(denom) / u128::from(numer.max(1));
    u64::try_from(ticks).unwrap_or(u64::MAX)
}

/// One device period (`period_frames` at `sample_rate`) in mach ticks; 0
/// where the clock is unknown.
pub(crate) fn period_ticks(sample_rate: u32, period_frames: u32) -> u64 {
    let ns = u64::from(period_frames) * 1_000_000_000 / u64::from(sample_rate.max(1));
    workgroup_ffi::timebase().map_or(0, |timebase| ticks_from_ns(ns, timebase))
}

/// An instance begun at `start` is due one `period` later.
pub(crate) fn deadline(start: u64, period: u64) -> u64 {
    start.saturating_add(period)
}

/// The bit of worker `index` in the workers' status (`Shared::workgroup`,
/// the spike record's `workgroup`): low four bits, the worker is a member;
/// high four, its last instance did not open. Workers past the fourth have
/// none.
pub(crate) fn member_bit(index: usize) -> u8 {
    if index < 4 { 1 << index } else { 0 }
}

pub(crate) fn failed_bit(index: usize) -> u8 {
    member_bit(index) << 4
}

/// What joining gave a worker, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Joined {
    Off(Why),
    /// The system made no interval.
    NoInterval,
    /// The join failed with this errno.
    Failed(i32),
    /// A member; the system advises this many threads for it.
    Member(i32),
}

/// Makes the calling worker's interval when `choice` says so: kept by the
/// caller for as long as the worker runs. Allocates: at the worker's start.
pub(crate) fn interval(choice: Choice) -> Option<Interval> {
    (choice == Choice::On)
        .then(|| Interval::create(c"fades-channel-worker"))
        .flatten()
}

/// Joins the calling worker to `interval`: the membership leaves when it is
/// dropped, on this thread.
pub(crate) fn join(
    choice: Choice,
    interval: Option<&Interval>,
) -> (Option<Membership<'_>>, Joined) {
    match (choice, interval) {
        (Choice::Off(why), _) => (None, Joined::Off(why)),
        (Choice::On, None) => (None, Joined::NoInterval),
        (Choice::On, Some(interval)) => match interval.join() {
            Ok(member) => (
                Some(member),
                Joined::Member(interval.max_parallel_threads()),
            ),
            Err(errno) => (None, Joined::Failed(errno)),
        },
    }
}

/// Opens an instance begun at `start` and due one `period` later: whether
/// it opened. Real-time safe.
pub(crate) fn open(member: &Membership<'_>, start: u64, period: u64) -> bool {
    member.start(start, deadline(start, period)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_the_usual_ways_of_saying_on_and_off() {
        for on in ["1", "on", "true", "yes", " ON "] {
            assert_eq!(parse_switch(on), Some(true), "{on}");
        }
        for off in ["0", "off", "false", "no", "Off"] {
            assert_eq!(parse_switch(off), Some(false), "{off}");
        }
        assert_eq!(parse_switch(""), None);
        assert_eq!(parse_switch("2"), None);
    }

    #[test]
    fn the_environment_wins_then_the_app_then_the_default() {
        assert_eq!(decide(true, None, None), Choice::On, "on by default");
        assert_eq!(decide(true, None, Some(false)), Choice::Off(Why::App));
        assert_eq!(decide(true, None, Some(true)), Choice::On);
        assert_eq!(
            decide(true, Some(false), Some(true)),
            Choice::Off(Why::Environment)
        );
        assert_eq!(decide(true, Some(true), Some(false)), Choice::On);
        assert_eq!(
            decide(false, Some(true), Some(true)),
            Choice::Off(Why::Unsupported),
            "nothing to join elsewhere"
        );
    }

    #[test]
    fn a_period_becomes_mach_ticks() {
        // Apple silicon's clock: 125 / 3 ns per tick (24 MHz); a part tick
        // is dropped.
        assert_eq!(ticks_from_ns(5_333_333, (125, 3)), 127_999);
        assert_eq!(ticks_from_ns(1_000_000, (125, 3)), 24_000);
        // A clock that counts nanoseconds.
        assert_eq!(ticks_from_ns(5_333_333, (1, 1)), 5_333_333);
        assert_eq!(ticks_from_ns(u64::MAX, (1, 2)), u64::MAX, "never wraps");
        assert_eq!(
            ticks_from_ns(10, (0, 1)),
            10,
            "a zero numerator counts as one"
        );
        assert_eq!(deadline(1_000, 128_000), 129_000);
        assert_eq!(deadline(u64::MAX - 1, 5), u64::MAX);
    }

    #[test]
    fn each_worker_has_its_own_bits() {
        assert_eq!(member_bit(0), 0b1);
        assert_eq!(member_bit(2), 0b100);
        assert_eq!(failed_bit(0), 0b1_0000);
        assert_eq!(failed_bit(3), 0b1000_0000);
        assert_eq!(member_bit(4), 0, "past the fourth: none");
        assert_eq!(failed_bit(9), 0);
    }

    /// Where the platform has work intervals, a thread makes one, joins it,
    /// opens and closes an instance due one period ahead, and leaves.
    #[test]
    fn a_thread_joins_its_interval_and_opens_an_instance() {
        let interval = interval(Choice::On);
        assert_eq!(interval.is_some(), workgroup_ffi::SUPPORTED);
        let (member, joined) = join(Choice::On, interval.as_ref());
        let Some(member) = member else {
            assert_eq!(joined, Joined::NoInterval, "the join failed");
            return;
        };
        assert!(matches!(joined, Joined::Member(_)), "{joined:?}");
        let period = period_ticks(48_000, 256);
        assert!(period > 0, "the clock is known");
        for _ in 0..3 {
            assert!(open(&member, workgroup_ffi::now_ticks(), period));
            assert_eq!(member.finish(), Ok(()));
        }
        assert!(member.finish().is_err(), "nothing open to close");
        // Left with an instance open, as by a worker that dies.
        assert!(open(&member, workgroup_ffi::now_ticks(), period));
        drop(member);
        let (none, off) = join(Choice::Off(Why::App), interval.as_ref());
        assert!(none.is_none());
        assert_eq!(off, Joined::Off(Why::App));
    }
}
