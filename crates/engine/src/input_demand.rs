//! The device's inputs open only while something reads them
//! (`Engine::want_inputs`), without touching the output stream.
//!
//! Opening or closing an input stream can wait on the device, so both run
//! in a job on any thread but the UI's. The renderer's feed is never set
//! under its lock: it travels in `Command::Input` through the command
//! queue, and the feed it replaces goes back through the garbage queue to
//! be freed off the audio thread.

use crate::{Command, Engine, MAX_BLOCK_FRAMES, input, stream_life};

/// An input stream to open or to close, ready to run on any thread
/// (`Engine::want_inputs`, `Engine::finish_inputs`).
pub struct InputsJob {
    /// The device's name and rate, when the inputs are to open.
    open: Option<(String, u32)>,
    /// The stream to close.
    old: Option<cpal::Stream>,
    session: Option<fn(bool)>,
}

impl std::fmt::Debug for InputsJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputsJob")
            .field("open", &self.open)
            .field("closes", &self.old.is_some())
            .finish_non_exhaustive()
    }
}

/// What an `InputsJob` opened (nothing for a close, or a device without
/// inputs).
#[derive(Debug)]
pub struct InputsDone {
    opened: Option<input::Opened>,
}

impl InputsJob {
    /// Closes the old stream, or opens the inputs. Every step can wait on
    /// the device: not for the UI thread.
    pub fn run(self) -> InputsDone {
        stream_life::close((None, self.old), stream_life::CLOSE_WAIT);
        let Some((device, rate)) = self.open else {
            if let Some(session) = self.session {
                session(false);
            }
            return InputsDone { opened: None };
        };
        if let Some(session) = self.session {
            session(true);
        }
        let opened = input::open(&device, rate, MAX_BLOCK_FRAMES);
        if opened.is_none() {
            log::info!("audio input: {device} has no inputs to open");
        }
        InputsDone { opened }
    }
}

impl Engine {
    /// Whether the inputs are to be open.
    pub fn inputs_wanted(&self) -> bool {
        self.inputs_wanted
    }

    /// Asks for the inputs open or closed. Cheap: the job it returns, if
    /// any, does the waiting on the device on another thread, and its
    /// answer goes to `finish_inputs`. While no output stream runs the
    /// wish is kept for the next reopen. The output stream is not touched.
    pub fn want_inputs(&mut self, wanted: bool) -> Option<InputsJob> {
        if wanted == self.inputs_wanted {
            return None;
        }
        self.inputs_wanted = wanted;
        if wanted {
            if self.stream.is_none() || self.input.is_some() {
                return None;
            }
            return Some(InputsJob {
                open: Some((self.info.device.clone(), self.info.sample_rate)),
                old: None,
                session: self.input_session,
            });
        }
        let old = self.take_input();
        (old.is_some() || self.input_session.is_some()).then_some(InputsJob {
            open: None,
            old,
            session: self.input_session,
        })
    }

    /// Takes what an `InputsJob` opened. Inputs no longer wanted by then
    /// (or that came after the output stream went) come back as a job that
    /// closes them, for the same thread.
    pub fn finish_inputs(&mut self, done: InputsDone) -> Option<InputsJob> {
        let opened = done.opened?;
        if self.inputs_wanted && self.stream.is_some() && self.input.is_none() {
            self.info.inputs = opened.channels;
            self.put_input(opened);
            return None;
        }
        // A second stream while the inputs are still wanted: the session
        // stays as it is.
        Some(InputsJob {
            open: None,
            old: Some(opened.stream),
            session: self.input_session.filter(|_| !self.inputs_wanted),
        })
    }

    /// Takes the input stream away (to be closed by the caller's job): the
    /// meters go, and the renderer lets go of the feed.
    pub(crate) fn take_input(&mut self) -> Option<cpal::Stream> {
        let old = self.input.take()?;
        self.input_meters = None;
        if self.controller.send(Command::Input(None)).is_err() {
            log::warn!("audio input: the command queue is full, the old feed stays in");
        }
        Some(old)
    }

    /// Puts opened inputs in: the stream and meters here, the feed to the
    /// renderer through the command queue.
    pub(crate) fn put_input(&mut self, opened: input::Opened) {
        let input::Opened {
            stream,
            feed,
            meters,
            ..
        } = opened;
        if self
            .controller
            .send(Command::Input(Some(Box::new(feed))))
            .is_err()
        {
            log::warn!("audio input: the command queue is full, the inputs play nothing");
        }
        self.input = Some(stream);
        self.input_meters = Some(meters);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_stream_the_wish_is_kept_and_nothing_opens() {
        let (mut engine, _renderer) = Engine::offline(48_000);
        assert!(!engine.inputs_wanted());
        assert!(engine.want_inputs(true).is_none(), "no output: no job");
        assert!(engine.inputs_wanted());
        assert!(engine.want_inputs(true).is_none(), "the same wish: nothing");
        assert!(engine.want_inputs(false).is_none(), "nothing open to close");
        assert!(!engine.inputs_wanted());
    }

    #[test]
    fn a_close_still_tells_the_session() {
        fn session(_: bool) {}
        let (mut engine, _renderer) = Engine::offline(48_000);
        engine.input_session = Some(session);
        assert!(engine.want_inputs(true).is_none());
        let job = engine.want_inputs(false).expect("the session goes back");
        assert!(job.open.is_none() && job.old.is_none());
        assert!(job.run().opened.is_none());
    }

    #[test]
    fn the_input_feed_swaps_through_the_queue_and_the_old_one_is_freed_off_thread() {
        let (mut engine, mut renderer) = Engine::offline(48_000);
        let feed = |n| {
            let (_p, c) = rtrb::RingBuffer::<f32>::new(64);
            Box::new(input::InputFeed::new(c, n, 16))
        };
        engine
            .controller()
            .send(Command::Input(Some(feed(2))))
            .unwrap();
        engine
            .controller()
            .send(Command::Input(Some(feed(4))))
            .unwrap();
        engine.controller().send(Command::Input(None)).unwrap();
        let mut out = vec![0.0; 64];
        renderer.render(&mut out, 2, None);
        assert!(renderer.input.is_none(), "the last command took it off");
        let mut retired = 0;
        while let Ok(g) = engine.controller().garbage.pop() {
            retired += usize::from(matches!(g, crate::Garbage::Input(_)));
        }
        assert_eq!(retired, 2, "both feeds replaced came back to be freed");
    }
}
