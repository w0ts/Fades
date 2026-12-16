//! How the engine and a sync round let the application pace them: a turn is
//! taken before each piece of work (a folder's scan, a message and what it
//! leads to) and held until the piece ends. The application decides what a
//! turn costs: nothing while it is quiet, a wait (and a lower thread
//! priority) while it plays.

use std::any::Any;
use std::sync::Arc;

type Give = Arc<dyn Fn() -> Box<dyn Any> + Send + Sync>;

/// Gives a turn: the value returned is dropped when the piece of work ends.
#[derive(Clone)]
pub struct Pacer {
    turn: Give,
    hurry: Option<Give>,
}

impl Pacer {
    pub fn new(f: impl Fn() -> Box<dyn Any> + Send + Sync + 'static) -> Self {
        Self {
            turn: Arc::new(f),
            hurry: None,
        }
    }

    /// `f` gives what makes the thread go at its usual speed, for the
    /// moments of a turn in which the application may wait for it.
    #[must_use]
    pub fn with_hurry(mut self, f: impl Fn() -> Box<dyn Any> + Send + Sync + 'static) -> Self {
        self.hurry = Some(Arc::new(f));
        self
    }

    /// Waits for a turn; hold the value for the length of the work.
    pub fn turn(&self) -> Box<dyn Any> {
        (self.turn)()
    }

    /// Hold the value while the application may wait for this thread (a lock
    /// it needs too): dropped, the thread goes on at the turn's speed.
    pub fn hurry(&self) -> Option<Box<dyn Any>> {
        self.hurry.as_ref().map(|f| f())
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
