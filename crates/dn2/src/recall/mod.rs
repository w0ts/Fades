// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Snapshots: a box's whole live project (patterns, kits, sounds), read
//! and written over its parameter channel exactly as the box's own recall
//! does it.
//!
//! - `project`: the project's two LZ4 layers, checked; the inner layer is
//!   what is kept, byte for byte, trailers included;
//! - `wire`: its bodies on the parameter channel;
//! - `job`: a copy and a load as jobs without I/O; `same`: whether a load
//!   read back holds what was sent;
//! - `usb`: the jobs on a real box (macOS and Linux).
//!
//! Only reads (a copy) and the load itself go out: never a save, never a
//! numbered project, never a slot.

pub mod job;
pub mod project;
pub mod same;
pub mod wire;

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod usb;

pub use project::{Layout, Project, Trailers};
