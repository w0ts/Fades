// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! A Digitone II running Wishes, as a deck: the client side of dn2d, the
//! helper that owns the DN2's USB audio.
//!
//! - `client`: connect to dn2d (starting it when installed), reconnect;
//! - `shm`: read the DN2's 42 channels from dn2d's ring;
//! - `audio`: turn them into the deck's buses at the output's rate;
//! - `follow`: where the deck is in the music, for dn2d to lock the DN2's
//!   sequencer to (`hostsync` carries it).
//!
//! The pure parts build everywhere; the connection and the shared memory
//! are macOS only for now.

pub mod audio;
pub mod follow;
pub mod proto;
pub mod resample;
pub mod ring;
pub mod wishes;

#[cfg(target_os = "macos")]
pub mod client;
#[cfg(target_os = "macos")]
pub mod hostsync;
#[cfg(target_os = "macos")]
pub mod shm;
#[cfg(target_os = "macos")]
mod sys;
