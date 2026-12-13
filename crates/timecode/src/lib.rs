// SPDX-License-Identifier: GPL-3.0-only
//
// Copyright (C) 2026 Mark Hills <mark@xwax.org>
//
// This file is part of "xwax".
//
// "xwax" is free software; you can redistribute it and/or modify it
// under the terms of the GNU General Public License, version 3 as
// published by the Free Software Foundation.
//
// "xwax" is distributed in the hope that it will be useful, but
// WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU
// General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program; if not, see <https://www.gnu.org/licenses/>.
//
// Modified 2026-12-06 for Fades: ported to Rust. These changes are
// under the same licence (GPL-3.0-only).

//! Timecode record and CD decoder, derived from xwax 1.10
//! (<https://xwax.org/>, Copyright (C) 2026 Mark Hills, GPL-3.0-only).
//! This crate is GPL-3.0-only as a whole, our additions included.
//!
//! A timecode record carries two tones in quadrature. The order of their
//! zero crossings gives the direction, their rate gives the pitch, and the
//! peaks of the primary tone carry one bit per cycle from a shift register;
//! once enough bits match the register, a table gives the absolute
//! position.
//!
//! ```
//! use std::sync::Arc;
//! use fades_timecode::{Config, Format, Table, Timecoder};
//!
//! let table = Arc::new(Table::build(Format::MixvibesV2)); // allocates: once
//! let mut decoder = Timecoder::new(table, Config::new(48_000));
//! let out = decoder.process(&[0.0; 256], &[0.0; 256]); // no allocation
//! assert!(out.position.is_none());
//! ```

mod decoder;
mod detect;
mod format;
mod generator;
mod long_code;
mod lut;
mod offset;
mod pitch;
mod upsample;

pub use decoder::{Config, Output, Position, SPEED_33, SPEED_45, Timecoder, VALID_BITS};
pub use detect::{Candidate, Detection, Detector};
pub use format::{Definition, Format};
pub use generator::Generator;
pub use lut::Table;
pub use upsample::{Upsample, Upsampler};

#[cfg(test)]
mod tests;
