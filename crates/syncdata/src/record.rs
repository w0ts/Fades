//! Records, registers and the merge rule.
//!
//! The synced state is a set of **registers**: one per (record kind, record
//! key, field group). Each register holds a JSON value and the [`Clock`] of
//! the edit that wrote it. Merging two registers is last-writer-wins by
//! clock, except for the `plays` group, which only grows (the larger play
//! count wins). The merge is commutative, associative and idempotent, so any
//! order of arrival gives the same state.
//!
//! The register named [`EXISTS`] says whether the record is alive
//! (`{"alive":true}`) or deleted (`{"alive":false}`, optionally with
//! `"moved_to"`: the record's identity changed). A record is **visible**
//! when it is alive, or when it is deleted but some field was edited after
//! the delete: a later edit beats an older delete, an older edit loses to a
//! newer delete.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::clock::Clock;

/// The register that says whether a record is alive.
pub const EXISTS: &str = "@";
/// The field group whose merge is "the larger play count wins".
pub const PLAYS: &str = "plays";

/// What a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// A library track, keyed by its identity (`FADES_UID` or content hash).
    Track,
    /// A playlist, smart list or folder, keyed by its uuid.
    Node,
    /// One entry of one playlist.
    Entry,
    /// A history session, keyed by its name.
    Session,
    /// One play in a history session.
    Play,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Track,
        Self::Node,
        Self::Entry,
        Self::Session,
        Self::Play,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Node => "node",
            Self::Entry => "entry",
            Self::Session => "session",
            Self::Play => "play",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == text)
    }
}

/// A register's content.
pub type Cell = (Clock, Value);

/// All registers of one record, by field group.
pub type Regs = BTreeMap<String, Cell>;

/// One register with its address: what a record file line carries.
#[derive(Debug, Clone, PartialEq)]
pub struct Register {
    pub kind: Kind,
    pub key: String,
    pub group: String,
    pub clock: Clock,
    pub value: Value,
}

/// `{"alive": alive}`.
pub fn exists_value(alive: bool) -> Value {
    json!({ "alive": alive })
}

/// Whether an [`EXISTS`] value says alive (anything unreadable counts as
/// alive: a record is never deleted by a value this version cannot read).
pub fn is_alive(value: &Value) -> bool {
    value.get("alive").and_then(Value::as_bool).unwrap_or(true)
}

/// Whether the record with these registers is visible (see the module doc).
pub fn visible(regs: &Regs) -> bool {
    let Some((dead_at, value)) = regs.get(EXISTS) else {
        return regs.keys().any(|g| g != EXISTS);
    };
    is_alive(value)
        || regs
            .iter()
            .any(|(g, (clock, _))| g != EXISTS && clock > dead_at)
}

fn plays_key(value: &Value) -> (u64, &str) {
    (
        value.get("playcount").and_then(Value::as_u64).unwrap_or(0),
        value
            .get("last_played")
            .and_then(Value::as_str)
            .unwrap_or(""),
    )
}

/// The result of merging `incoming` into `current`: `Some(new cell)` when the
/// register changes, `None` when the incoming one adds nothing.
pub fn merge(group: &str, current: Option<&Cell>, incoming: &Cell) -> Option<Cell> {
    let Some(cur) = current else {
        return Some(incoming.clone());
    };
    let merged = if group == PLAYS {
        let value = if plays_key(&incoming.1) > plays_key(&cur.1) {
            incoming.1.clone()
        } else {
            cur.1.clone()
        };
        (cur.0.clone().max(incoming.0.clone()), value)
    } else {
        let newer = match incoming.0.cmp(&cur.0) {
            Ordering::Greater => true,
            Ordering::Less => false,
            // The same clock twice: only a corrupt file does that; the
            // larger text wins so every device picks the same one.
            Ordering::Equal => {
                let (a, b) = (incoming.1.to_string(), cur.1.to_string());
                a > b
            }
        };
        if newer { incoming.clone() } else { cur.clone() }
    };
    (merged != *cur).then_some(merged)
}

/// Whether a local value should replace the register's value: for `plays`
/// only when it is larger, for every other group when it differs.
pub fn local_differs(group: &str, state: Option<&Cell>, local: &Value) -> bool {
    match state {
        None => true,
        Some((_, value)) if group == PLAYS => plays_key(local) > plays_key(value),
        Some((_, value)) => value != local,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(wall: u64, dev: &str, v: Value) -> Cell {
        (Clock::new(wall, 0, dev), v)
    }

    #[test]
    fn lww_is_commutative_and_idempotent() {
        let a = cell(1, "A", json!(1));
        let b = cell(2, "B", json!(2));
        let ab = merge("g", Some(&a), &b).unwrap_or(a.clone());
        let ba = merge("g", Some(&b), &a).unwrap_or(b.clone());
        assert_eq!(ab, ba);
        assert_eq!(merge("g", Some(&ab), &a), None);
        assert_eq!(merge("g", Some(&ab), &b), None);
    }

    #[test]
    fn plays_only_grow() {
        let a = cell(5, "A", json!({"playcount": 3, "last_played": "x"}));
        let b = cell(2, "B", json!({"playcount": 7, "last_played": "y"}));
        let ab = merge(PLAYS, Some(&a), &b).unwrap_or(a.clone());
        let ba = merge(PLAYS, Some(&b), &a).unwrap_or(b.clone());
        assert_eq!(ab, ba);
        assert_eq!(ab.1["playcount"], 7);
        assert_eq!(ab.0.wall, 5);
    }

    #[test]
    fn a_later_edit_beats_an_older_delete_and_not_the_reverse() {
        let mut regs = Regs::new();
        regs.insert(EXISTS.into(), cell(10, "A", exists_value(false)));
        regs.insert("tags".into(), cell(5, "B", json!({})));
        assert!(!visible(&regs));
        regs.insert("tags".into(), cell(11, "B", json!({})));
        assert!(visible(&regs));
        regs.insert(EXISTS.into(), cell(12, "A", exists_value(false)));
        assert!(!visible(&regs));
        regs.insert(EXISTS.into(), cell(13, "B", exists_value(true)));
        assert!(visible(&regs));
    }
}
