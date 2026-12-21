// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The Wishes firmware's own `SysEx` channel, the part the deck needs: the
//! USB MODE command and the keeper that switches the DN2 to its Overbridge
//! mode while the deck uses it, and back after; and the probe that asks
//! first whether the box runs Wishes at all.

pub mod buildinfo;
pub mod cue_lease;
pub mod frame;
pub mod keeper;
pub mod probe;
pub mod usbmode;
