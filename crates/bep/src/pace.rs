//! How the engine and a sync round let the application pace them: a turn is
//! taken before each piece of work (a folder's scan, a message and what it
//! leads to) and held until the piece ends. The application decides what a
//! turn costs: nothing while it is quiet, a wait (and a lower thread
//! priority) while it plays.

use std::any::Any;
use std::sync::Arc;

/// Gives a turn: the value returned is dropped when the piece of work ends.
#[derive(Clone)]
pub struct Pacer(Arc<dyn Fn() -> Box<dyn Any> + Send + Sync>);

impl Pacer {
    pub fn new(f: impl Fn() -> Box<dyn Any> + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    /// Waits for a turn; hold the value for the length of the work.
    pub fn turn(&self) -> Box<dyn Any> {
        (self.0)()
    }
}

impl std::fmt::Debug for Pacer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pacer(..)")
    }
}

/// A turn of `pacer`, when there is one.
pub fn turn(pacer: Option<&Pacer>) -> Option<Box<dyn Any>> {
    pacer.map(Pacer::turn)
}
