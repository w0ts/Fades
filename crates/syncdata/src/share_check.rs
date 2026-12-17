//! What a record of someone else's device may look like, as pure functions:
//! a whitelist of kinds, groups, key shapes, clocks and values. Anything not
//! named here is refused, never repaired into something else (names, notes
//! and comments are cleaned the way the library cleans what is typed).

use std::collections::BTreeSet;

use fades_library::playlist_notes::{clean_comment, clean_note};
use fades_library::playlists::valid_name;
use fades_library::sound;
use serde_json::{Value, json};

use crate::clock::Clock;
use crate::record::{EXISTS, Kind, Register};
use crate::track_map;

/// The most changes of a guest applied in one round; the rest wait.
pub(crate) const MAX_CHANGES: usize = 5_000;
/// The most entries a shared playlist may have for a guest to add to it.
pub(crate) const MAX_ENTRIES: usize = 20_000;
/// The most tracks one guest may bring in all.
pub(crate) const MAX_BROUGHT: usize = 5_000;
/// All record files of a guest together: more is not read at all.
pub(crate) const MAX_RECORD_BYTES: u64 = 64 << 20;
/// How far ahead of this device's time a guest's clock may be.
pub(crate) const MAX_AHEAD_MS: u64 = 5 * 60 * 1000;

const MAX_COUNTER: u32 = 1_000_000;
const MAX_NAME_CHARS: usize = 200;
const MAX_TEXT_BYTES: usize = 64 << 10;
const MAX_ORDER_BYTES: usize = 128;

/// Whether the clock is the guest's own and not from the future (a far
/// future clock would win over every later edit).
pub(crate) fn clock_ok(clock: &Clock, guest: &str, now_ms: u64) -> bool {
    clock.device == guest
        && clock.wall <= now_ms.saturating_add(MAX_AHEAD_MS)
        && clock.counter <= MAX_COUNTER
}

/// The milliseconds since 1970 now, the time clocks are told in.
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Whether a record of a list the host shares may be taken in: a clock not
/// from the future (it would win over every later edit and drag this
/// device's clock along) and a value of the shape this app writes. The host
/// is someone else: what it sends is checked as a guest's is.
pub(crate) fn host_record(r: &Register, now_ms: u64) -> bool {
    let clock =
        r.clock.wall <= now_ms.saturating_add(MAX_AHEAD_MS) && r.clock.counter <= MAX_COUNTER;
    clock && host_value(r.kind, &r.group, &r.value)
}

fn host_value(kind: Kind, group: &str, value: &Value) -> bool {
    let text = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .is_some_and(|s| s.len() <= MAX_TEXT_BYTES)
    };
    let text_or_null = |v: Option<&Value>| v.is_none_or(Value::is_null) || text(v);
    match (kind, group) {
        (_, EXISTS) => value.get("alive").is_some_and(Value::is_boolean),
        // Another model's sound vector is kept and passed on as it is.
        (Kind::Track, group) if group != track_map::SOUND && group.starts_with("sound:") => {
            value.as_str().is_some_and(|s| s.len() <= MAX_TEXT_BYTES)
        }
        (Kind::Track, group) => track_value(group, value),
        (Kind::Entry, group) => entry_value(group, value).is_some(),
        (Kind::Node, "info") => {
            text(value.get("name")) && text(value.get("kind")) && text_or_null(value.get("query"))
        }
        (Kind::Node, "notes") => text(value.get("notes")),
        (Kind::Node, "place") => {
            text_or_null(value.get("parent")) && entry_value("pos", value).is_some()
        }
        _ => false,
    }
}

/// A track identity as it may appear in a guest's entry: letters and digits
/// only, so it can never be a path or a pattern.
fn plain_uid(uid: &str) -> bool {
    !uid.is_empty() && uid.len() <= 64 && uid.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The list and the track of an entry key `<list>/u:<uid>/<n>`; `None` for
/// every other shape (an entry that names a file by its path among them).
pub(crate) fn entry_key(key: &str) -> Option<(&str, &str)> {
    let mut parts = key.split('/');
    let (list, target, n) = (parts.next()?, parts.next()?, parts.next()?);
    let uid = target.strip_prefix("u:").filter(|u| plain_uid(u))?;
    let number = !n.is_empty()
        && n.len() <= 5
        && n.bytes().all(|b| b.is_ascii_digit())
        && (n == "0" || !n.starts_with('0'));
    (parts.next().is_none() && !list.is_empty() && number).then_some((list, uid))
}

/// The value of an entry's field group as this device would write it.
pub(crate) fn entry_value(group: &str, value: &Value) -> Option<Value> {
    match group {
        EXISTS => Some(json!({ "alive": value.get("alive")?.as_bool()? })),
        "pos" => {
            let order = value.get("order")?.as_str()?;
            let fine = !order.is_empty()
                && order.len() <= MAX_ORDER_BYTES
                && order.bytes().all(|b| b.is_ascii_alphanumeric());
            fine.then(|| json!({ "order": order }))
        }
        "comment" => {
            let comment = value.get("comment")?.as_str()?;
            Some(json!({ "comment": clean_comment(comment) }))
        }
        _ => None,
    }
}

/// A playlist name a guest may give.
pub(crate) fn name(value: &Value) -> Option<&str> {
    let name = value.get("name")?.as_str()?;
    (valid_name(name)
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.chars().any(char::is_control))
    .then_some(name)
}

/// A playlist note a guest may give.
pub(crate) fn notes(value: &Value) -> Option<String> {
    value.get("notes")?.as_str().map(clean_note)
}

#[derive(Clone, Copy)]
enum Col {
    Text,
    TextOrNull,
    Int(i64, i64),
    IntOrNull(i64, i64),
    Real,
    RealOrNull,
}

fn column_fits(col: Col, v: &Value) -> bool {
    let text = |v: &Value| v.as_str().is_some_and(|s| s.len() <= MAX_TEXT_BYTES);
    let int = |v: &Value, lo, hi| v.as_i64().is_some_and(|n| (lo..=hi).contains(&n));
    match col {
        Col::Text => text(v),
        Col::TextOrNull => v.is_null() || text(v),
        Col::Int(lo, hi) => int(v, lo, hi),
        Col::IntOrNull(lo, hi) => v.is_null() || int(v, lo, hi),
        Col::Real => v.is_number(),
        Col::RealOrNull => v.is_null() || v.is_number(),
    }
}

/// An object with exactly these columns, each of its type.
fn row(value: &Value, columns: &[(&str, Col)]) -> bool {
    value.as_object().is_some_and(|o| {
        o.len() == columns.len()
            && columns
                .iter()
                .all(|(name, col)| o.get(*name).is_some_and(|v| column_fits(*col, v)))
    })
}

fn rows(value: &Value, most: usize, columns: &[(&str, Col)]) -> bool {
    value
        .as_array()
        .is_some_and(|a| a.len() <= most && a.iter().all(|v| row(v, columns)))
}

/// No two rows with the same value in column `name`.
fn unique(value: &Value, name: &str) -> bool {
    let mut seen = BTreeSet::new();
    value.as_array().is_some_and(|a| {
        a.iter()
            .all(|v| v.get(name).is_some_and(|x| seen.insert(x.to_string())))
    })
}

const U32: i64 = u32::MAX as i64;
const I32: (i64, i64) = (i32::MIN as i64, i32::MAX as i64);

fn scalar_columns(group: &str) -> Option<Vec<(&'static str, Col)>> {
    let (_, names) = track_map::SCALAR.iter().find(|(g, _)| *g == group)?;
    let col = |name: &str| match name {
        "track_number" | "bitrate" | "analysis_version" => Col::IntOrNull(0, U32),
        "musical_key" => Col::IntOrNull(0, 255),
        "rating" | "color" => Col::Int(0, 255),
        "locked" | "analyzed" => Col::Int(0, 1),
        "playcount" => Col::Int(0, U32),
        "filesize_kib" => Col::IntOrNull(0, 1 << 40),
        "bpm" | "grid_anchor_s" | "duration_s" | "lufs" => Col::RealOrNull,
        "grid_map" => Col::TextOrNull,
        _ => Col::Text,
    };
    Some(names.iter().map(|n| (*n, col(n))).collect())
}

/// Whether a field group of a track a guest brings has exactly the shape the
/// library writes: a wrong type would make the library unreadable.
pub(crate) fn track_value(group: &str, value: &Value) -> bool {
    if let Some(columns) = scalar_columns(group) {
        return row(value, &columns);
    }
    match group {
        "cues" => rows(
            value,
            512,
            &[
                ("kind", Col::Int(I32.0, I32.1)),
                ("name", Col::Text),
                ("start_s", Col::Real),
                ("len_s", Col::Real),
                ("hotcue", Col::Int(-1, 255)),
                ("display_order", Col::Int(I32.0, I32.1)),
                ("repeats", Col::Int(I32.0, I32.1)),
                ("color", Col::TextOrNull),
            ],
        ),
        "acues" => {
            let part = |name: &str| value.get(name).unwrap_or(&Value::Null);
            let grid = part("grid");
            rows(
                part("cues"),
                2048,
                &[
                    ("start_s", Col::Real),
                    ("kind", Col::Text),
                    ("name", Col::TextOrNull),
                    ("strength", Col::Real),
                ],
            ) && (grid.is_null()
                || row(
                    grid,
                    &[
                        ("bpm", Col::RealOrNull),
                        ("anchor_s", Col::RealOrNull),
                        ("grid_map", Col::TextOrNull),
                    ],
                ))
                && rows(
                    part("slots"),
                    64,
                    &[
                        ("slot", Col::Int(0, 255)),
                        ("start_s", Col::RealOrNull),
                        ("taken_back", Col::Int(0, 1)),
                    ],
                )
                && unique(part("slots"), "slot")
        }
        "measures" => {
            rows(
                value,
                512,
                &[
                    ("family", Col::Text),
                    ("name", Col::Text),
                    ("value", Col::Real),
                ],
            ) && unique(value, "name")
        }
        track_map::SOUND => value
            .as_str()
            .and_then(sound::unpack)
            .is_some_and(|v| v.len() == sound::LEN),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_guests_own_present_clock_is_taken() {
        let ok = |wall, counter, device: &str| {
            clock_ok(&Clock::new(wall, counter, device), "G", 1_000_000)
        };
        assert!(ok(1_000_000, 0, "G"));
        assert!(ok(1_000_000 + MAX_AHEAD_MS, 3, "G"));
        assert!(!ok(1_000_001 + MAX_AHEAD_MS, 0, "G"), "far ahead");
        assert!(!ok(5, 0, "HOST"), "someone else's clock");
        assert!(!ok(5, u32::MAX, "G"), "a counter that would stick");
    }

    #[test]
    fn a_hosts_record_is_taken_only_with_a_present_clock_and_the_shape_written_here() {
        let now = 1_000_000;
        let record = |kind, group: &str, value: Value, wall| Register {
            kind,
            key: "k".into(),
            group: group.into(),
            clock: Clock::new(wall, 0, "HOST"),
            value,
        };
        let ok = |kind, group, value| host_record(&record(kind, group, value, now), now);
        assert!(ok(Kind::Track, "rating", json!({"rating": 3})));
        assert!(
            !ok(Kind::Track, "rating", json!({"rating": "x"})),
            "a wrong type"
        );
        assert!(!ok(Kind::Track, "rating", json!({"rating": 3, "more": 1})));
        assert!(!ok(Kind::Track, "unknown", json!({})));
        assert!(
            ok(Kind::Track, "sound:another-model", json!("AAAA")),
            "kept"
        );
        assert!(ok(Kind::Track, EXISTS, json!({"alive": false})));
        assert!(ok(Kind::Entry, "pos", json!({"order": "V1"})));
        assert!(!ok(Kind::Entry, "pos", json!({"order": 7})));
        let info = json!({"name": "Warm up", "kind": "playlist", "query": null});
        assert!(ok(Kind::Node, "info", info.clone()));
        assert!(!ok(
            Kind::Node,
            "info",
            json!({"name": 1, "kind": "playlist"})
        ));
        assert!(ok(
            Kind::Node,
            "place",
            json!({"parent": null, "order": "a0"})
        ));
        assert!(!ok(Kind::Session, "row", json!({})), "not shared");
        let ahead = record(Kind::Node, "info", info, now + MAX_AHEAD_MS + 1);
        assert!(!host_record(&ahead, now), "from the future");
    }

    #[test]
    fn an_entry_key_names_a_list_and_a_track_and_never_a_path() {
        assert_eq!(entry_key("list/u:ab12/0"), Some(("list", "ab12")));
        assert_eq!(entry_key("p:1f/u:ab12/12"), Some(("p:1f", "ab12")));
        for bad in [
            "list/k:Macintosh HD/:Users/:x.mp3/0",
            "list/u:../0",
            "list/u:a*/0",
            "list/u:a/0/1",
            "list/u:a",
            "list/u:a/01",
            "list/u:a/x",
            "/u:a/0",
            "list/u:/0",
        ] {
            assert_eq!(entry_key(bad), None, "{bad}");
        }
    }

    #[test]
    fn entry_values_are_rebuilt_from_what_they_may_say() {
        assert_eq!(
            entry_value(EXISTS, &json!({"alive": false, "moved_to": "x"})),
            Some(json!({"alive": false}))
        );
        assert_eq!(entry_value(EXISTS, &json!({})), None);
        assert_eq!(
            entry_value("pos", &json!({"order": "V1"})),
            Some(json!({"order": "V1"}))
        );
        assert_eq!(entry_value("pos", &json!({"order": "a/b"})), None);
        assert_eq!(
            entry_value("comment", &json!({"comment": " a\nb "})),
            Some(json!({"comment": "a b"}))
        );
        assert_eq!(entry_value("rating", &json!({})), None);
    }

    #[test]
    fn a_name_that_would_hide_or_break_a_list_is_refused() {
        let say = |n: &str| name(&json!({ "name": n })).map(str::to_owned);
        assert_eq!(say("Late set"), Some("Late set".to_owned()));
        for bad in ["", "  ", "_RECORDINGS", "a\\b", "a$b", "a\nb"] {
            assert_eq!(say(bad), None, "{bad:?}");
        }
        assert_eq!(say(&"x".repeat(201)), None);
    }

    #[test]
    fn track_groups_must_have_the_librarys_shape() {
        let rating = json!({"rating": 3});
        assert!(track_value("rating", &rating));
        assert!(!track_value("rating", &json!({"rating": "3"})));
        assert!(!track_value("rating", &json!({"rating": 999})));
        assert!(!track_value("rating", &json!({"rating": 3, "path": "/x"})));
        assert!(!track_value("path", &json!({"path": "/x"})));
        assert!(track_value("cues", &json!([])));
        assert!(!track_value("cues", &json!([{"kind": 0}])));
        assert!(!track_value(
            "measures",
            &json!([{"family": "a", "name": "n", "value": 1.0},
                    {"family": "a", "name": "n", "value": 2.0}])
        ));
        assert!(track_value(
            "acues",
            &json!({"cues": [], "grid": null, "slots": []})
        ));
        let vector = |len: usize| json!(sound::pack(&vec![0.5; len]));
        assert!(track_value(track_map::SOUND, &vector(sound::LEN)));
        assert!(!track_value(track_map::SOUND, &vector(sound::LEN - 1)));
        assert!(!track_value(track_map::SOUND, &json!("not a vector")));
        assert!(!track_value(track_map::SOUND, &json!(null)));
        assert!(!track_value("sound:another", &vector(sound::LEN)));
    }

    /// What `track_map::read` gives for a real row passes, so an honest
    /// guest's track is never refused.
    #[test]
    fn what_the_library_reads_from_a_row_passes() {
        let mut lib = fades_library::Library::open_in_memory().expect("library");
        let conn = lib.sync_connection();
        crate::db::install(conn).expect("install");
        conn.execute(
            "INSERT INTO tracks (path, uid, title, bpm) VALUES ('/a.mp3', 'ab', 'A', 128.0)",
            [],
        )
        .expect("track");
        let id = conn.last_insert_rowid();
        sound::store(conn, id, sound::MODEL, &[0.5; sound::LEN]).expect("vector");
        let groups = track_map::read(conn, id).expect("read");
        for (group, value) in &groups {
            assert!(track_value(group, value), "{group}: {value}");
        }
        assert_eq!(groups.len(), track_map::GROUPS.len());
    }
}
