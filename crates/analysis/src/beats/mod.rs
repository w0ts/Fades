//! Beats and downbeats found by the beat-tracking model (MIT code and
//! weights): what the model reads ([`features`], a log-mel spectrogram),
//! the windows it reads them in ([`windows`]), and the beats picked from
//! what it gives back ([`peaks`]). The model itself runs in
//! `fades-separate` (`beats`), with the other models; everything here is
//! plain arithmetic and runs without it.

mod features;
mod peaks;
mod windows;

pub use features::{BANDS, FPS, HOP, features};
pub use peaks::{Detected, detect};
pub use windows::{Activations, BORDER, WINDOW, assemble, input, starts};
