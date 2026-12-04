//! Helpers: points the user placed on a track, each saying what it is (a
//! beat, a downbeat, or the first beat of bar N). The grid is fitted to
//! them; they are kept with the map, at their own times (an edit of the
//! grid never moves them).

use serde_json::{Value, json};

use super::TempoMap;

/// What a helper says about its point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperKind {
    /// A beat.
    Beat,
    /// The first beat of a bar.
    Downbeat,
    /// The first beat of bar `n` (bar 1 starts at beat 0).
    Bar(i64),
}

/// A point the user placed on the track, and what it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Helper {
    pub time_s: f64,
    pub kind: HelperKind,
}

impl Helper {
    /// Whether the point starts a bar (a downbeat, or bar N).
    pub fn starts_bar(self) -> bool {
        !matches!(self.kind, HelperKind::Beat)
    }

    /// The stored form: `[seconds, "beat"]`, `[seconds, "down"]` or
    /// `[seconds, "bar", n]`.
    pub(super) fn to_json(self) -> Value {
        match self.kind {
            HelperKind::Beat => json!([self.time_s, "beat"]),
            HelperKind::Downbeat => json!([self.time_s, "down"]),
            HelperKind::Bar(n) => json!([self.time_s, "bar", n]),
        }
    }

    /// One stored helper; `None` when it cannot be read (it is then left
    /// out, the others kept).
    pub(super) fn from_json(value: &Value) -> Option<Self> {
        let parts = value.as_array()?;
        let time_s = parts.first()?.as_f64().filter(|t| t.is_finite())?;
        let kind = match (parts.get(1)?.as_str()?, parts.get(2)) {
            ("beat", _) => HelperKind::Beat,
            ("down", _) => HelperKind::Downbeat,
            ("bar", Some(n)) => HelperKind::Bar(n.as_i64()?),
            _ => return None,
        };
        Some(Self { time_s, kind })
    }
}

impl TempoMap {
    /// The helpers, in time order.
    pub fn helpers(&self) -> &[Helper] {
        &self.helpers
    }

    /// The same grid with these helpers (sorted by time; those without a
    /// finite time left out).
    #[must_use]
    pub fn with_helpers(mut self, mut helpers: Vec<Helper>) -> Self {
        helpers.retain(|h| h.time_s.is_finite());
        helpers.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
        self.helpers = helpers;
        self
    }

    /// An edited map keeps this map's helpers.
    pub(super) fn keeping_helpers(&self, edited: Option<Self>) -> Option<Self> {
        edited.map(|m| m.with_helpers(self.helpers.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helpers() -> Vec<Helper> {
        vec![
            Helper {
                time_s: 9.5,
                kind: HelperKind::Bar(5),
            },
            Helper {
                time_s: 1.25,
                kind: HelperKind::Beat,
            },
            Helper {
                time_s: 4.0,
                kind: HelperKind::Downbeat,
            },
        ]
    }

    #[test]
    fn helpers_are_kept_in_time_order() {
        let map = TempoMap::constant(120.0, 0.0)
            .unwrap()
            .with_helpers(helpers());
        let times: Vec<f64> = map.helpers().iter().map(|h| h.time_s).collect();
        assert_eq!(times, [1.25, 4.0, 9.5]);
        assert!(!map.helpers()[0].starts_bar());
        assert!(map.helpers()[1].starts_bar() && map.helpers()[2].starts_bar());
    }

    #[test]
    fn helpers_come_back_from_their_stored_form() {
        for h in helpers() {
            assert_eq!(Helper::from_json(&h.to_json()), Some(h));
        }
        for bad in [
            json!([1.0]),
            json!(["x", "beat"]),
            json!([1.0, "bar"]),
            json!([1.0, "tick"]),
        ] {
            assert_eq!(Helper::from_json(&bad), None, "{bad}");
        }
    }

    #[test]
    fn edits_keep_the_helpers_where_they_are() {
        let map = TempoMap::constant(120.0, 0.0)
            .unwrap()
            .with_helpers(helpers());
        let edited = map
            .with_bpm_at(3.0, 126.0)
            .and_then(|m| m.with_marker_at(8.0))
            .and_then(|m| m.with_anchor_moved(1, 8.1))
            .unwrap();
        assert_eq!(edited.helpers(), map.helpers());
        assert_eq!(map.retimed(128.0, 0.2).unwrap().helpers(), map.helpers());
    }
}
