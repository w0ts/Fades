//! A Launchpad (X, Mini MK3, MK2, Pro) playing a Digitone II that runs
//! Wishes, through its live control: what a press asks of the Digitone,
//! what the pads show, and the live-control requests that carry it. Pure:
//! the host gives the Launchpad's MIDI, the Digitone's answers, the clock
//! and the time, and sends the bytes this crate returns.

pub mod act;
pub mod host;
pub mod live;
pub mod lpx;
pub mod mixer;
pub mod note;
pub mod patterns;
pub mod prefs;
pub mod scales;
pub mod step;
pub mod surface;
pub mod transport;
