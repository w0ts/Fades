//! The stored form of a tempo map: versioned JSON,
//! `{"v":1,"bpm":124.0,"anchors":[[0.25,0],[96.4,192]]}`, and the user's
//! helpers when there are any (`"helpers":[[12.5,"bar",9]]`). Read field by
//! field: a missing version is the first, a missing tempo comes from the
//! first stretch, and keys of later versions are passed over.

use serde_json::{Value, json};

use super::{Anchor, Helper, TempoMap};

/// The version written.
pub const FORMAT_VERSION: u64 = 1;

/// Why a stored map could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unreadable tempo map: {0}")]
pub struct MapError(pub String);

fn error(why: &str) -> MapError {
    MapError(why.to_owned())
}

fn anchor(value: &Value) -> Option<Anchor> {
    match value.as_array()?.as_slice() {
        [time, beat] => Some(Anchor {
            time_s: time.as_f64()?,
            beat: beat.as_i64()?,
        }),
        _ => None,
    }
}

impl TempoMap {
    pub fn to_json(&self) -> String {
        let anchors: Vec<Value> = self
            .anchors
            .iter()
            .map(|a| json!([a.time_s, a.beat]))
            .collect();
        let mut value = json!({"v": FORMAT_VERSION, "bpm": self.bpm, "anchors": anchors});
        if !self.helpers.is_empty() {
            let helpers: Vec<Value> = self.helpers.iter().map(|h| h.to_json()).collect();
            value["helpers"] = Value::Array(helpers);
        }
        value.to_string()
    }

    pub fn from_json(text: &str) -> Result<Self, MapError> {
        let value: Value = serde_json::from_str(text).map_err(|e| MapError(e.to_string()))?;
        let fields = value.as_object().ok_or_else(|| error("not an object"))?;
        let anchors: Vec<Anchor> = fields
            .get("anchors")
            .and_then(Value::as_array)
            .ok_or_else(|| error("no anchors"))?
            .iter()
            .map(anchor)
            .collect::<Option<_>>()
            .ok_or_else(|| error("an anchor is not [seconds, beat]"))?;
        let stretch_bpm = match anchors.as_slice() {
            [a, b, ..] => Some(60.0 * (b.beat - a.beat) as f64 / (b.time_s - a.time_s)),
            _ => None,
        };
        let bpm = fields
            .get("bpm")
            .and_then(Value::as_f64)
            .filter(|b| b.is_finite() && *b > 0.0)
            .or(stretch_bpm)
            .ok_or_else(|| error("no tempo"))?;
        // Helpers one by one: one that cannot be read is left out.
        let helpers = fields
            .get("helpers")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |list| {
                list.iter().filter_map(Helper::from_json).collect()
            });
        Self::new(anchors, bpm)
            .map(|map| map.with_helpers(helpers))
            .ok_or_else(|| error("the anchors do not rise"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_comes_back_exactly() {
        let map = TempoMap::from_legacy(127.993, 0.012_345_678_9, &[61.000_001, 122.3]).unwrap();
        let text = map.to_json();
        assert!(text.contains("[0.0123456789,0]"), "{text}");
        let back = TempoMap::from_json(&text).unwrap();
        assert_eq!(back, map);
        for (a, b) in back.anchors().iter().zip(map.anchors()) {
            assert_eq!(a.time_s.to_bits(), b.time_s.to_bits());
        }
        assert_eq!(back.bpm().to_bits(), map.bpm().to_bits());
    }

    #[test]
    fn missing_fields_take_their_earlier_meaning_and_later_keys_pass() {
        let old = TempoMap::from_json(r#"{"anchors":[[0.5,0],[8.5,16]],"helpers":[[1,"bar",2]]}"#)
            .unwrap();
        assert_eq!(old.anchors().len(), 2);
        assert!((old.bpm() - 120.0).abs() < 1e-12, "from the first stretch");
        let later = TempoMap::from_json(r#"{"v":7,"bpm":128,"anchors":[[0.1,0]],"x":{}}"#).unwrap();
        assert_eq!(later, TempoMap::constant(128.0, 0.1).unwrap());
    }

    #[test]
    fn helpers_are_stored_with_the_map_and_a_bad_one_is_left_out() {
        let map = TempoMap::constant(124.0, 0.2).unwrap().with_helpers(vec![
            Helper {
                time_s: 30.5,
                kind: crate::tempo::HelperKind::Bar(17),
            },
            Helper {
                time_s: 2.25,
                kind: crate::tempo::HelperKind::Downbeat,
            },
        ]);
        let text = map.to_json();
        assert!(
            text.contains(r#""helpers":[[2.25,"down"],[30.5,"bar",17]]"#),
            "{text}"
        );
        assert_eq!(TempoMap::from_json(&text).unwrap(), map);
        let plain = TempoMap::constant(124.0, 0.2).unwrap();
        assert!(!plain.to_json().contains("helpers"), "none: no field");
        let partly = TempoMap::from_json(
            r#"{"bpm":120,"anchors":[[0.1,0]],"helpers":[[1.5,"beat"],[2,"tock"],"x"]}"#,
        )
        .unwrap();
        assert_eq!(partly.helpers().len(), 1);
    }

    #[test]
    fn an_unreadable_map_says_why() {
        for bad in [
            "",
            "[]",
            r#"{"bpm":120}"#,
            r#"{"bpm":120,"anchors":[[0.1]]}"#,
            r#"{"bpm":120,"anchors":[[0.1,0.5]]}"#,
            r#"{"anchors":[[0.1,0]]}"#,
            r#"{"bpm":120,"anchors":[[2.0,0],[1.0,4]]}"#,
            r#"{"bpm":120,"anchors":[]}"#,
        ] {
            assert!(TempoMap::from_json(bad).is_err(), "{bad}");
        }
    }
}
