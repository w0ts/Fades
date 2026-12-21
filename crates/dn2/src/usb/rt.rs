// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Real-time scheduling for the USB audio thread: the Mach time-constraint
//! policy on macOS, `SCHED_FIFO` on Linux (granted only to users allowed
//! real-time priorities; else the threads keep theirs).
//!
//! Why: the box is the clock master. An IN transfer is filled by the host
//! controller on its own; but once every queued transfer is full and none
//! was resubmitted, the box's blocks are dropped. Two threads sit between a
//! filled transfer and its resubmit: the USB library's event thread runs
//! the system's completion callback and wakes the pipe's thread, which
//! resubmits. The user-interactive class is not real-time: on a loaded Mac
//! either thread can wait tens of ms. A time-constraint thread is scheduled
//! ahead of every class, as the sound system's own threads are.
//!
//! The numbers (`RtPolicy::for_period`), for a transfer period P (24 blocks
//! × 7 frames / 48 kHz = 3.5 ms):
//! - period = P: one wake per completed transfer;
//! - computation = 0.5 ms (at most P / 4): the work per wake is a decode of
//!   168 × 42 samples, one submit and the ring's stores;
//! - constraint = P / 2: that work is done within half a transfer of the
//!   wake. The real deadline is (in flight − 1) × P before the queue runs
//!   dry, so this is strict on purpose;
//! - preemptible.
//!
//! The kernel refuses computation > constraint and constraint > period;
//! `RtPolicy::check` enforces the same before the call.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::Relaxed};
use std::task::{Wake, Waker};
use std::thread::{Thread, ThreadId};
use std::time::Duration;

use crate::sys;

/// Work allowed per period, before the P / 4 cap.
pub const COMPUTATION: Duration = Duration::from_micros(500);

/// Result codes kept in `AtomicI64`s: not tried yet, applied, or the
/// kernel's error (> 0).
pub const RT_NOT_TRIED: i64 = -1;
pub const RT_OK: i64 = 0;
/// The kernel's code for arguments it refuses.
const KERN_INVALID_ARGUMENT: i64 = 4;
/// Linux refused `SCHED_FIFO` (no real-time rights for this user).
#[cfg(target_os = "linux")]
const RT_REFUSED: i64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RtPolicy {
    pub period_ns: u64,
    pub computation_ns: u64,
    pub constraint_ns: u64,
}

/// ticks × numer / denom = ns (Apple silicon 125 / 3, Intel 1 / 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timebase {
    pub numer: u32,
    pub denom: u32,
}

impl RtPolicy {
    pub fn for_period(period: Duration) -> Self {
        let period_ns = period.as_nanos() as u64;
        let computation_ns = (COMPUTATION.as_nanos() as u64).min(period_ns / 4);
        Self {
            period_ns,
            computation_ns,
            constraint_ns: period_ns / 2,
        }
    }

    /// The kernel's own rules, checked here first.
    pub fn check(&self) -> Result<(), String> {
        if self.computation_ns == 0
            || self.computation_ns > self.constraint_ns
            || self.constraint_ns > self.period_ns
        {
            return Err(format!(
                "bad time-constraint policy {self:?}: need 0 < computation <= constraint <= period"
            ));
        }
        Ok(())
    }

    /// (period, computation, constraint) in Mach absolute-time ticks.
    pub fn ticks(&self, tb: Timebase) -> [u32; 3] {
        let t = |ns: u64| {
            (u128::from(ns) * u128::from(tb.denom) / u128::from(tb.numer.max(1)))
                .min(u128::from(u32::MAX)) as u32
        };
        [
            t(self.period_ns),
            t(self.computation_ns),
            t(self.constraint_ns),
        ]
    }
}

/// Text for an `RT_*` / kernel result code.
pub fn describe(code: i64) -> String {
    match code {
        RT_NOT_TRIED => "not set".into(),
        RT_OK => "real-time".into(),
        c => format!("refused ({c})"),
    }
}

/// Frames of the box's 48 kHz stream in one period of `p`.
#[cfg(any(target_os = "linux", test))]
pub fn period_frames(p: &RtPolicy) -> u32 {
    u32::try_from(p.period_ns * 48 / 1_000_000).unwrap_or(u32::MAX)
}

/// Put the calling thread under `p`. Returns `RT_OK` or the kernel's error
/// code (> 0).
pub fn set_current_thread(p: &RtPolicy) -> i64 {
    if p.check().is_err() {
        return KERN_INVALID_ARGUMENT;
    }
    #[cfg(target_os = "macos")]
    {
        let (numer, denom) = sys::timebase();
        let [period, computation, constraint] = p.ticks(Timebase { numer, denom });
        sys::set_time_constraint(period, computation, constraint)
    }
    #[cfg(target_os = "linux")]
    {
        if sys::promote(period_frames(p)) {
            RT_OK
        } else {
            RT_REFUSED
        }
    }
}

/// A waker that unparks `owner` and, the first time it runs on another
/// thread (the USB library's event thread, which runs the completion
/// callbacks), puts that thread under the time-constraint policy too. The
/// result goes to `result`.
struct RtUnpark {
    owner: Thread,
    owner_id: ThreadId,
    policy: RtPolicy,
    done: AtomicBool,
    result: Arc<AtomicI64>,
}

impl RtUnpark {
    fn wake_now(&self) {
        if !self.done.load(Relaxed)
            && std::thread::current().id() != self.owner_id
            && !self.done.swap(true, Relaxed)
        {
            self.result.store(set_current_thread(&self.policy), Relaxed);
        }
        self.owner.unpark();
    }
}

impl Wake for RtUnpark {
    fn wake(self: Arc<Self>) {
        self.wake_now();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.wake_now();
    }
}

/// A waker for the calling thread that also raises the waking thread (see
/// `RtUnpark`).
pub fn rt_thread_waker(policy: RtPolicy, result: Arc<AtomicI64>) -> Waker {
    let owner = std::thread::current();
    let owner_id = owner.id();
    Waker::from(Arc::new(RtUnpark {
        owner,
        owner_id,
        policy,
        done: AtomicBool::new(false),
        result,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_for_the_default_transfer() {
        let p = RtPolicy::for_period(Duration::from_micros(3500));
        assert_eq!(
            p,
            RtPolicy {
                period_ns: 3_500_000,
                computation_ns: 500_000,
                constraint_ns: 1_750_000
            }
        );
        assert!(p.check().is_ok());
        // a short transfer (10 blocks = 1.46 ms): computation capped at P / 4
        let s = RtPolicy::for_period(Duration::from_nanos(1_458_333));
        assert_eq!(s.computation_ns, 1_458_333 / 4);
        assert!(s.check().is_ok());
    }

    #[test]
    fn check_matches_the_kernel_rules() {
        let ok = RtPolicy {
            period_ns: 10,
            computation_ns: 2,
            constraint_ns: 5,
        };
        assert!(ok.check().is_ok());
        assert!(
            RtPolicy {
                computation_ns: 6,
                ..ok
            }
            .check()
            .is_err()
        );
        assert!(
            RtPolicy {
                constraint_ns: 11,
                ..ok
            }
            .check()
            .is_err()
        );
        assert!(
            RtPolicy {
                computation_ns: 0,
                ..ok
            }
            .check()
            .is_err()
        );
        assert_eq!(
            set_current_thread(&RtPolicy {
                computation_ns: 0,
                ..ok
            }),
            KERN_INVALID_ARGUMENT
        );
    }

    #[test]
    fn ticks_follow_the_timebase() {
        let p = RtPolicy::for_period(Duration::from_micros(3500));
        assert_eq!(
            p.ticks(Timebase { numer: 1, denom: 1 }),
            [3_500_000, 500_000, 1_750_000]
        );
        assert_eq!(
            p.ticks(Timebase {
                numer: 125,
                denom: 3
            }),
            [84_000, 12_000, 42_000]
        );
    }

    #[test]
    fn a_period_in_frames_of_the_stream() {
        assert_eq!(
            period_frames(&RtPolicy::for_period(Duration::from_micros(3500))),
            168
        );
    }

    #[test]
    fn describe_codes() {
        assert_eq!(describe(RT_OK), "real-time");
        assert_eq!(describe(RT_NOT_TRIED), "not set");
        assert_eq!(describe(4), "refused (4)");
    }

    #[test]
    fn waker_applies_once_on_the_foreign_thread_and_unparks() {
        let result = Arc::new(AtomicI64::new(RT_NOT_TRIED));
        let w = rt_thread_waker(
            RtPolicy::for_period(Duration::from_micros(3500)),
            result.clone(),
        );
        w.wake_by_ref(); // own thread: no policy change
        assert_eq!(result.load(Relaxed), RT_NOT_TRIED);
        let w2 = w.clone();
        std::thread::spawn(move || w2.wake()).join().unwrap();
        let r = result.load(Relaxed);
        if cfg!(target_os = "macos") {
            assert_eq!(r, RT_OK, "time-constraint policy refused: {}", describe(r));
        } else {
            // Linux grants SCHED_FIFO only to users allowed real-time.
            assert_ne!(r, RT_NOT_TRIED, "tried on the foreign thread");
        }
    }
}
