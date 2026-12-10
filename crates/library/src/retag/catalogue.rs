//! A second source a lookup run may ask, after the release database: a
//! catalogue of tracks an add-on brings ([`TrackCatalogue`]). The app itself
//! names none and brings none; without one, a run asks the release database
//! alone.
//!
//! The catalogue is asked only about the tracks the database could not
//! settle. What it says about a track ([`TrackDetails`]) is kept in the
//! library ([`super::store`]); a sure match may fill its album, release date
//! and label ([`super::sources`]).

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::client::Transport;
use super::limiter::Clock;
use super::release::Query;

/// What a catalogue says about one track.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TrackDetails {
    /// The track's id in the catalogue (kept under an earlier name before).
    #[serde(alias = "spotify_id")]
    pub id: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    /// "2026-09-25", "2026-09" or "2026".
    pub release_date: String,
    pub track_number: Option<i64>,
    pub duration_s: f64,
    /// The album's label.
    pub label: String,
    pub isrc: String,
    /// The artists' genres (often empty).
    pub genres: Vec<String>,
    /// Length, song, remix and an artist agree: the same recording.
    pub sure: bool,
    /// The album's largest image.
    pub cover_url: String,
}

/// Why a catalogue gave no answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CatalogueError {
    #[error("stopped")]
    Stopped,
    /// Its allowance is used up: the rest of the run leaves it alone.
    #[error("{0}")]
    UsedUp(String),
    /// This request failed (network, refusal); what was found before stays.
    #[error("{0}")]
    Failed(String),
}

/// What a run lends its catalogue: the network, the time, and the run's stop.
#[derive(Clone)]
pub struct RunContext {
    pub transport: Arc<dyn Transport>,
    pub clock: Arc<dyn Clock>,
    /// How the app names itself to web services.
    pub user_agent: String,
    pub stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for RunContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunContext")
            .field("user_agent", &self.user_agent)
            .finish_non_exhaustive()
    }
}

/// A catalogue a lookup run asks about the tracks the release database could
/// not settle.
pub trait TrackCatalogue: Send + Sync {
    /// Its name, as the user sees it.
    fn name(&self) -> String;
    /// Whether it can be asked now (its keys are set).
    fn ready(&self) -> bool;
    /// While it is not ready: what the user must set for it, said when a lookup
    /// starts without it. `None`: nothing to say.
    fn not_ready_note(&self) -> Option<String> {
        None
    }
    /// Tracks one run asks it about; the rest wait for the next run.
    fn per_run(&self) -> usize;
    /// One run's session, shared by the run's threads (its pace, its token).
    fn session(&self, context: RunContext) -> Box<dyn CatalogueSession>;
}

/// A catalogue during one run.
pub trait CatalogueSession: Send + Sync {
    /// What the catalogue knows about the track `query`; `None` when it finds
    /// nothing. `known`: artist keys known to stand alone
    /// ([`super::credits::known_artists`]).
    fn find(
        &self,
        query: &Query,
        known: &HashSet<String>,
    ) -> Result<Option<TrackDetails>, CatalogueError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_kept_under_the_earlier_id_name_still_read() {
        let old: TrackDetails =
            serde_json::from_str(r#"{"spotify_id": "abc", "label": "Warp", "sure": true}"#)
                .unwrap();
        assert_eq!(old.id, "abc");
        assert_eq!(old.label, "Warp");
        assert!(old.sure);
        let back = serde_json::to_string(&old).unwrap();
        assert!(back.contains(r#""id":"abc""#), "{back}");
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let d: TrackDetails = serde_json::from_str(r#"{"id": "x", "popularity": 3}"#).unwrap();
        assert_eq!(d.id, "x");
    }
}
