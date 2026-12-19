//! Finding the next track: every track scored against the playing one on
//! the dimensions the User switches on (tempo, key, tags, what the
//! similarity model hears, what the signal measures, how the track is
//! built), each with its weight and target, best match first.

pub mod dims;
pub mod meta;
pub mod rank;
pub mod sample;
pub mod scores;
pub mod sound;
pub mod stats;

pub use dims::{DIMS, Dim, Group, Kind, Place, Scale, dim_of};
pub use rank::{Axis, Cell, Filters, Pool, Ranked, Sources, absolute_axes, rank, rank_absolute};
pub use scores::{Factor, Wheel};
