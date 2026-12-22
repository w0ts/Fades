//! The RGB Launchpads: the lights and presses (`frame`), the models and
//! their sysex (`model`), what a press is (`decode`) and the light
//! messages from one frame to the next (`diff`).

pub mod decode;
pub mod diff;
pub mod frame;
pub mod model;

pub use diff::Shown;
pub use model::{Model, find};

#[cfg(test)]
mod tests;
