//! Retagging from the release database (and an add-on's catalogue): the keys, the
//! network, the background runs and the fill plan. The rules are in
//! `fades_library::retag`; the Tagging page in `browser::retag_page`.

pub mod fill;
pub mod http;
pub mod jobs;
pub mod secrets;
pub mod settings;

pub use settings::RetagSettings;
