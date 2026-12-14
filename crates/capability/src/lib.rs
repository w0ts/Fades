//! What a device can do, measured by the device test (`device_test` in the
//! app) and turned into limits. Pure: no audio, no model, no screen, so the
//! rules are tested with numbers.
//!
//! - [`model`]: the result of one test ([`Capability`]).
//! - [`score`]: the rules from a result to [`Limits`] (decks, live stems,
//!   stem model), with the lines they are drawn at.
//! - [`choice`]: what the person sets by hand against the automatic values.
//! - [`store`]: the capability file, read tolerantly and versioned, and the
//!   rules for when a result no longer applies.

pub mod choice;
pub mod derive;
pub mod grid;
pub mod model;
pub mod score;
pub mod store;

pub use choice::{Choice, Effective, LimitChoices, effective_keylock};
pub use derive::{legacy_to_grid, offline_stems_decks};
pub use grid::{
    Fail, Measured, Scenario, Verdict, choose_backend, choose_model, cost_order, plan_next,
    scenario_passes, verdict,
};
pub use model::{
    AudioResult, Backend, BenchBackend, Capability, CaseSet, DeviceId, MeasuredIn, MemoryResult,
    ModelWindow, ScenarioResult, Skipped, StemBench, StemMode, StemsResult,
};
pub use score::{
    Allowed, Concurrent, Env, KeylockQuality, Limits, Reason, StemModel, Window, deck_factor,
    limits, pick_keylock, pick_stem_model, pick_stem_model_concurrent, realtime_factor,
};
pub use store::{Loaded, Setup, Store, Stream};
