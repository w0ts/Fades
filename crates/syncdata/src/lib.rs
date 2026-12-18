//! Fades Sync data layer: the user's own devices share one library through
//! the Syncthing-compatible engine in `fades-bep`.
//!
//! A live `SQLite` file cannot be file-synced, so each device exports its
//! library as **record files** in a synced folder (`records/<device>/...`),
//! one directory per device so no file is ever written twice, and merges the
//! other devices' files back, in steps that each leave the library whole. The rules are in
//! `docs/fades-sync-data.md`; the short version: every field group of every
//! record has a hybrid logical clock, the later edit wins, deletes are
//! tombstones that a later edit beats, playlist order is a fractional index,
//! and paths never travel.
//!
//! Entry points: [`Exporter`], [`Importer`], [`SettingsPack`], the
//! [`PolicyResolver`] for the engine, and [`SyncData`], which runs
//! export, engine, import on a worker thread.

pub mod arrived;
pub mod bring_back;
pub mod capture;
mod capture_lists;
pub mod clock;
pub mod compact;
pub mod coordinator;
pub mod db;
pub mod error;
pub mod exporter;
pub mod fracindex;
pub mod given;
mod import_steps;
pub mod importer;
pub mod leaving;
pub mod let_go;
pub mod list_merge;
pub mod offers;
pub mod pair;
pub mod place_db;
pub mod places;
pub mod policy;
pub mod project;
mod project_lists;
pub mod record;
mod rehearsal;
pub mod scope;
pub mod scope_db;
pub mod scope_file;
pub mod settings;
pub mod shard;
pub mod share_answer;
pub mod share_back;
mod share_check;
pub mod share_export;
pub mod share_in;
pub mod share_intake;
pub mod share_lock;
pub mod snapshot;
pub mod sound_catch_up;
pub mod track_map;
mod turns;

pub use clock::{Clock, Hlc};
pub use coordinator::{
    EngineTransport, Incoming, Progress, RunOptions, ScopeSource, Shares, SyncConfig, SyncData,
    SyncHandle, SyncSummary, SyncTransport, Wait,
};
pub use error::{Error, Result};
pub use exporter::{ExportOptions, ExportReport, Exporter};
pub use importer::{ImportIssue, ImportOptions, ImportOutcome, ImportPlan, ImportReport, Importer};
pub use policy::{
    FOLDER_AUDIO, FOLDER_CATALOG, FOLDER_LIBRARY, FOLDER_SETTINGS, PolicyResolver, audio_folder,
};
pub use record::{Kind, Register};
pub use scope::{Catalog, CatalogList, CollectionInfo, Left, ListKind, Parts, Resolved, Scope};
pub use scope_file::{
    Filter, Holds, Local, Published, Short, Summary, SummaryCollection, SummaryList, Take, Taken,
    Takes,
};
pub use settings::{Change, Item, Ledger, Seen, SettingsPack, SettingsStore, Switches};
pub use shard::FORMAT;
pub use share_back::BackOut;
pub use share_intake::{Intake, IntakeReport, awaited, kept_from, writable_lists};
pub use track_map::{
    PLACEHOLDER_PREFIX, is_placeholder, link_file, relink_library, remove_placeholders, stand_ins,
    unlink_files,
};

#[cfg(test)]
mod tests;
