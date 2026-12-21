// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Waiting on USB transfers from plain threads: the waker unparks the waiting thread, whose `park_timeout` bounds
//! every wait, so a stop flag is always seen.

use std::sync::Arc;
use std::task::{Wake, Waker};
use std::thread::Thread;

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

/// A waker that unparks the calling thread.
pub fn thread_waker() -> Waker {
    Waker::from(Arc::new(Unpark(std::thread::current())))
}
