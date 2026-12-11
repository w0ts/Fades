//! The Diagnose recorder: what happens, and why, when the audio callback
//! comes near its budget. Off by default (the Diagnose switch on the
//! Performance page); on, the engine records every callback
//! (`fades_engine::callback_ring`), the app records what else runs
//! (`events`), and a watcher thread writes a file around each spike to
//! `Logs/spikes/` with one line in the log (`watch`). The summariser
//! (`examples/spikes.rs`) reads the files on a computer (`summary`).

pub mod cores;
pub(crate) mod events;
pub mod file;
pub mod summary;
pub(crate) mod system;
pub mod trigger;
mod watch;

pub(crate) use events::{mark, span};
pub(crate) use watch::Recorder;
