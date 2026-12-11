//! A shadow engine (`Command::Shadow`) taken off goes back to whoever
//! handed it over, when they asked for it (`Renderer::shadow_return`),
//! rather than to the garbage queue.
//!
//! The garbage queue is emptied by the app's frames. While the screen is
//! off (an iPad that locks itself during the device test) no frame runs,
//! and every engine the test handed over stayed in that queue with its
//! decks, material and keylock sets: a few hundred megabytes a scenario.
//! The test takes its engine back on its own thread and frees it there.
//!
//! Nothing is freed on the audio thread: the engine goes into a ring the
//! test holds, and the ring's sending end (small) goes to the garbage
//! queue.

use crate::{Garbage, Renderer};

/// The receiving end of a shadow engine's way back.
#[derive(Debug)]
pub struct ShadowReturn(rtrb::Consumer<Box<Renderer>>);

impl ShadowReturn {
    /// The engine, once the stream has taken it off; `None` before.
    pub fn take(&mut self) -> Option<Box<Renderer>> {
        self.0.pop().ok()
    }
}

impl Renderer {
    /// Asks that this engine, once handed to a stream as its shadow and
    /// taken off again, comes back through the returned end. Allocates:
    /// call it before handing the engine over.
    pub fn shadow_return(&mut self) -> ShadowReturn {
        let (home, back) = rtrb::RingBuffer::new(1);
        self.shadow_home = Some(home);
        ShadowReturn(back)
    }

    /// A shadow taken off: to its way back if it has one, else (or if that
    /// is full) to the garbage queue. On the audio thread: moves only.
    pub(crate) fn retire_shadow(&mut self, mut old: Box<Renderer>) {
        let Some(mut home) = old.shadow_home.take() else {
            drop(self.garbage.push(Garbage::Shadow(old)));
            return;
        };
        let refused = home.push(old).err();
        drop(self.garbage.push(Garbage::ShadowWay(home)));
        if let Some(rtrb::PushError::Full(old)) = refused {
            drop(self.garbage.push(Garbage::Shadow(old)));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::{Command, DeckCommand, Garbage, Track, channel_with_workers};

    const RATE: u32 = 48_000;

    #[test]
    fn a_shadow_taken_off_comes_back_to_whoever_asked_and_not_to_the_garbage() {
        let (mut stream, mut controller) = channel_with_workers(RATE, 0);
        let (mut shadow, mut shadow_controller) = channel_with_workers(RATE, 0);
        let track = Track::from_stereo(RATE, vec![0.1; 2 * RATE as usize]);
        shadow_controller
            .send(Command::Deck(0, DeckCommand::Load(Arc::new(track))))
            .expect("room");
        let mut back = shadow.shadow_return();
        let ring = Arc::downgrade(&shadow_controller.callback_ring());
        let mut out = vec![0.0f32; 512];
        controller
            .send(Command::Shadow(Some(Box::new(shadow))))
            .expect("room");
        stream.render(&mut out, 2, None);
        assert!(back.take().is_none(), "it plays in the stream");
        controller.send(Command::Shadow(None)).expect("room");
        stream.render(&mut out, 2, None);
        let engine = back.take().expect("it came back");
        drop(engine);
        drop(shadow_controller);
        assert!(ring.upgrade().is_none(), "freed here, not by the stream");
        // Only its (empty) way back waits in the garbage queue.
        assert!(matches!(
            controller.garbage.pop(),
            Ok(Garbage::ShadowWay(_))
        ));
        assert!(controller.garbage.pop().is_err());
    }

    #[test]
    fn a_shadow_nobody_waits_for_goes_to_the_garbage_as_before() {
        let (mut stream, mut controller) = channel_with_workers(RATE, 0);
        let (shadow, _shadow_controller) = channel_with_workers(RATE, 0);
        let mut out = vec![0.0f32; 512];
        controller
            .send(Command::Shadow(Some(Box::new(shadow))))
            .expect("room");
        stream.render(&mut out, 2, None);
        controller.send(Command::Shadow(None)).expect("room");
        stream.render(&mut out, 2, None);
        assert!(matches!(controller.garbage.pop(), Ok(Garbage::Shadow(_))));
    }
}
