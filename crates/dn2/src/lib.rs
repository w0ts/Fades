// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! An Overbridge box as a deck, its audio taken over USB by Fades itself.
//!
//! - `usb`: the boxes on USB, and one box's stream into a shared ring;
//! - `shm`: read the box's channels from that ring;
//! - `audio`: turn them into the deck's buses at the output's rate;
//! - `follow`: where the deck is in the music, for the stream to lock the
//!   Digitone II's sequencer to (`hostsync` carries it);
//! - `wishes`: the cue lease and BUILDINFO question Fades asks a Digitone II
//!   running Wishes, over its MIDI port;
//! - `recall`: snapshots of a box's whole project.
//!
//! The pure parts build everywhere; USB and the shared memory are macOS
//! only for now.

pub mod audio;
pub mod follow;
pub mod recall;
pub mod resample;
pub mod ring;
pub mod route;
pub mod usb;
pub mod wishes;

#[cfg(target_os = "macos")]
pub mod hostsync;
#[cfg(target_os = "macos")]
pub mod shm;
#[cfg(target_os = "macos")]
mod sys;
