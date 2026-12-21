// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The Wishes firmware's own `SysEx` channel, the part Fades asks itself:
//! the frames, the cue lease that holds the DN2's cue pair while a deck
//! uses it, and the BUILDINFO question. Whether the box runs Wishes and the
//! keeper of its Overbridge mode are Wishes' own (`wishmidi`, in the app).

pub mod buildinfo;
pub mod cue_lease;
pub mod frame;
