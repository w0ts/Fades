//! The Digitone II's live control: the client (`Live`) that asks for it,
//! keeps its lease, builds every request and reads every answer and the
//! note push.

mod answers;
mod client;
mod replies;
mod requests;
pub mod seq;
mod status;
pub mod types;

pub use client::{CueMulti, Input, Live, Lpcmd, NOTES, STATUS_FRESH_MS};
pub use requests::StepEdit;

#[cfg(test)]
mod tests;
