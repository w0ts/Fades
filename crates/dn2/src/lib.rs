// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! An Overbridge box as a deck, its audio taken over USB by Fades itself.
//!
//! - `usb`: the boxes on USB, and one box's stream into a shared ring;
//! - `shm`: read the box's channels from that ring;
//! - `audio`: turn them into the deck's buses at the output's rate;
//! - `follow`: where the deck is in the music, for the stream to lock the
//!   Digitone II's sequencer to (`hostsync` carries it);
//! - `wishes`: a Digitone II running Wishes, over its MIDI port;
//! - `recall`: snapshots of a box's whole project.
//!
//! The pure parts build everywhere; the USB side builds on macOS and Linux.
//! On Windows the maker's own driver holds the box, so Fades does not take
//! it there.

pub mod audio;
pub mod follow;
pub mod recall;
pub mod resample;
pub mod ring;
pub mod route;
pub mod usb;
pub mod wishes;

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod hostsync;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod mem;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod shm;
#[cfg(target_os = "linux")]
#[path = "sys_linux.rs"]
mod sys;
#[cfg(target_os = "macos")]
mod sys;
