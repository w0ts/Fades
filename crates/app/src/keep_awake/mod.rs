//! Keeps the screen on while a deck plays, on mains power or on battery. While nothing plays the system's
//! own screen saver and display sleep stay as they are.
//!
//! The screen is held on by an [`Inhibitor`], a trait so the wiring is
//! tested with a fake (`App::offline` uses [`KeepAwake::none`]); the
//! system's own is in `system`.

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod helper;
mod system;

/// Holds the screen on until released.
pub trait Inhibitor: std::fmt::Debug {
    /// Holds the screen on; an error says why it could not.
    fn hold(&mut self) -> Result<(), String>;
    fn release(&mut self);
}

/// The state machine: holds the screen on when it is wanted and
/// releases it as soon as it no longer is.
#[derive(Debug)]
pub struct KeepAwake {
    inhibitor: Box<dyn Inhibitor>,
    held: bool,
    /// Holding failed: not tried again until it is no longer wanted.
    failed: bool,
}

impl KeepAwake {
    pub fn new(inhibitor: Box<dyn Inhibitor>) -> Self {
        Self {
            inhibitor,
            held: false,
            failed: false,
        }
    }

    /// The system's screen inhibitor.
    pub fn system() -> Self {
        Self::new(system::inhibitor())
    }

    /// Never holds anything (the wiring tests).
    pub fn none() -> Self {
        Self::new(Box::new(system::NoInhibitor))
    }

    /// One frame: whether a deck plays (or something else needs the
    /// screen on).
    pub fn update(&mut self, playing: bool) {
        let want = playing;
        if want == self.held {
            if !want {
                self.failed = false;
            }
            return;
        }
        if want {
            if self.failed {
                return;
            }
            match self.inhibitor.hold() {
                Ok(()) => {
                    log::info!("keep awake: the screen stays on while a deck plays");
                    self.held = true;
                }
                Err(e) => {
                    log::warn!("keep awake: cannot keep the screen on: {e}");
                    self.failed = true;
                }
            }
        } else {
            self.inhibitor.release();
            self.held = false;
            self.failed = false;
            log::info!("keep awake: the screen follows the system's settings again");
        }
    }

    /// Whether the screen is held on now.
    #[cfg(test)]
    pub fn held(&self) -> bool {
        self.held
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        if self.held {
            self.inhibitor.release();
        }
    }
}

#[cfg(test)]
pub mod fake {
    //! An inhibitor the tests set and read.

    use std::cell::Cell;
    use std::rc::Rc;

    use super::Inhibitor;

    /// Counts holds and releases; `fails` makes holding fail.
    #[derive(Debug, Clone, Default)]
    pub struct FakeInhibitor {
        pub held: Rc<Cell<bool>>,
        pub holds: Rc<Cell<usize>>,
        pub releases: Rc<Cell<usize>>,
        pub fails: Rc<Cell<bool>>,
    }

    impl Inhibitor for FakeInhibitor {
        fn hold(&mut self) -> Result<(), String> {
            self.holds.set(self.holds.get() + 1);
            if self.fails.get() {
                return Err("refused".into());
            }
            self.held.set(true);
            Ok(())
        }

        fn release(&mut self) {
            self.releases.set(self.releases.get() + 1);
            self.held.set(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeInhibitor;
    use super::*;

    fn keep() -> (KeepAwake, FakeInhibitor) {
        let inhibitor = FakeInhibitor::default();
        (KeepAwake::new(Box::new(inhibitor.clone())), inhibitor)
    }

    #[test]
    fn it_holds_once_and_releases_on_stop() {
        let (mut keep, fake) = keep();
        keep.update(true);
        keep.update(true);
        assert!(keep.held() && fake.held.get());
        assert_eq!(fake.holds.get(), 1, "held once, not every frame");
        keep.update(false);
        assert!(!fake.held.get(), "stopped");
        keep.update(true);
        assert!(fake.held.get(), "playing again");
        keep.update(false);
        assert_eq!((fake.holds.get(), fake.releases.get()), (2, 2));
    }

    #[test]
    fn a_refused_hold_is_not_tried_every_frame() {
        let (mut keep, fake) = keep();
        fake.fails.set(true);
        for _ in 0..10 {
            keep.update(true);
        }
        assert_eq!(fake.holds.get(), 1);
        assert!(!keep.held());
        keep.update(false);
        fake.fails.set(false);
        keep.update(true);
        assert!(keep.held(), "tried again at the next start");
    }

    #[test]
    fn dropping_it_releases_the_screen() {
        let (mut keep, fake) = keep();
        keep.update(true);
        drop(keep);
        assert!(!fake.held.get());
    }
}
