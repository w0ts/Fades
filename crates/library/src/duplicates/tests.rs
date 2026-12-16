use std::collections::{HashMap, HashSet};

use rusqlite::params;

use super::store::joined_comment;
use super::*;
use crate::clock::LocalTime;
use crate::{CuePoint, FileFacts, Library, NodeKind};

fn facts(id: i64, uid: Option<&str>, duration_s: f64) -> Facts {
    Facts {
        id,
        uid: uid.map(str::to_owned),
        audio_id: None,
        duration_s: Some(duration_s),
    }
}

/// A unit vector leaning from `base` towards another direction by `turn`:
/// its similarity with `base`'s vector is `cos(turn)`.
fn vector(base: usize, turn: f32) -> Vec<f32> {
    let mut v = vec![0.0; 8];
    v[base] = turn.cos();
    v[(base + 1) % 8] = turn.sin();
    v
}

fn no_pairs() -> HashSet<(i64, i64)> {
    HashSet::new()
}

#[test]
fn copies_with_one_audio_identity_are_one_group_whatever_their_lengths() {
    let all = [
        facts(5, Some("h1"), 200.0),
        facts(2, Some("h1"), 260.0),
        facts(3, Some("h2"), 200.0),
        facts(9, None, 200.0),
    ];
    assert_eq!(groups(&all, &HashMap::new(), &no_pairs()), [vec![2, 5]]);
}

#[test]
fn an_imported_audio_identity_joins_tracks_and_a_short_one_does_not() {
    let long = "A".repeat(SHORTEST_AUDIO_ID);
    let mut all = vec![
        facts(1, None, 100.0),
        facts(2, None, 300.0),
        facts(3, None, 1.0),
    ];
    all[0].audio_id = Some(long.clone());
    all[1].audio_id = Some(long);
    all[2].audio_id = Some("AAAA".into());
    let mut four = facts(4, None, 2.0);
    four.audio_id = Some("AAAA".into());
    all.push(four);
    assert_eq!(groups(&all, &HashMap::new(), &no_pairs()), [vec![1, 2]]);
}

#[test]
fn the_same_sound_in_another_quality_joins_only_with_a_close_length() {
    let all = [
        facts(1, None, 300.0),
        facts(2, None, 300.9),
        facts(3, None, 302.0),
        facts(4, None, 300.2),
        facts(5, None, 300.1),
    ];
    let sounds = HashMap::from([
        (1, vector(0, 0.0)),
        // cos(0.2) = 0.980: one recording.
        (2, vector(0, 0.2)),
        // The same sound, over 1 s longer than both: another edit.
        (3, vector(0, 0.1)),
        // cos(0.4) = 0.921 with 1, cos(0.6) = 0.825 with 2: under the threshold.
        (4, vector(0, -0.4)),
        // Track 5 is not measured yet.
    ]);
    assert_eq!(groups(&all, &sounds, &no_pairs()), [vec![1, 2]]);
}

#[test]
fn groups_are_transitive_and_in_a_stable_order() {
    let all = [
        facts(30, None, 200.0),
        facts(10, Some("x"), 200.0),
        facts(20, Some("x"), 500.0),
        facts(7, Some("y"), 90.0),
        facts(8, Some("y"), 95.0),
    ];
    // 30 sounds like 10, 10 is the same audio as 20: one group of three.
    let sounds = HashMap::from([(30, vector(2, 0.0)), (10, vector(2, 0.1))]);
    let found = groups(&all, &sounds, &no_pairs());
    assert_eq!(found, [vec![7, 8], vec![10, 20, 30]]);
    let mut reversed = all.to_vec();
    reversed.reverse();
    assert_eq!(
        groups(&reversed, &sounds, &no_pairs()),
        found,
        "the same in any order"
    );
}

#[test]
fn a_group_set_aside_stays_away_until_another_track_joins_it() {
    let mut all = vec![facts(1, Some("h"), 10.0), facts(2, Some("h"), 10.0)];
    let aside = HashSet::from([(1, 2)]);
    assert_eq!(
        groups(&all, &HashMap::new(), &aside),
        Vec::<Vec<i64>>::new()
    );
    all.push(facts(3, Some("h"), 10.0));
    assert_eq!(groups(&all, &HashMap::new(), &aside), [vec![1, 2, 3]]);
}

#[test]
fn only_tracks_with_a_likely_copy_are_read_for_an_identity() {
    let copy = |id, identified, extension: &str, duration_s, size_kib| CopyFacts {
        id,
        identified,
        extension: extension.into(),
        duration_s: Some(duration_s),
        size_kib: Some(size_kib),
    };
    let tracks = [
        copy(1, false, "mp3", 200.0, 8000),
        // The same length and nearly the same size: maybe a copy of 1.
        copy(2, true, "mp3", 200.02, 8100),
        // The same length but another kind of file.
        copy(3, false, "flac", 200.0, 8000),
        // Another length.
        copy(4, false, "mp3", 201.0, 8000),
        // The same length, twice the size.
        copy(5, false, "mp3", 200.0, 16_000),
    ];
    assert_eq!(worth_identifying(&tracks), [1]);
}

fn row(id: i64, path: &str, bitrate: Option<u32>, size: Option<u64>) -> TrackRow {
    TrackRow {
        id,
        path: path.into(),
        bitrate,
        filesize_kib: size,
        ..TrackRow::default()
    }
}

#[test]
fn the_best_copy_is_lossless_then_the_higher_bitrate_then_the_larger_file() {
    let mp3 = row(1, "/m/a.mp3", Some(320_000), Some(9000));
    let flac = row(2, "/m/a.FLAC", Some(900_000), Some(30_000));
    let small = row(3, "/m/a.mp3", Some(128_000), Some(4000));
    let alac = row(4, "/m/a.m4a", Some(1_000_000), Some(1000));
    let aac = row(5, "/m/a.m4a", Some(256_000), Some(8000));
    assert_eq!(best([&mp3, &flac, &small]), Some(2));
    assert_eq!(best([&mp3, &small]), Some(1));
    assert!(is_lossless(&alac) && !is_lossless(&aac));
    assert_eq!(best([&aac, &alac, &mp3]), Some(4));
    let twin = row(6, "/m/b.mp3", Some(320_000), Some(9500));
    assert_eq!(best([&mp3, &twin]), Some(6), "the larger file");
    let same = row(7, "/m/c.mp3", Some(320_000), Some(9000));
    assert_eq!(best([&same, &mp3]), Some(1), "then the first one");
    assert_eq!(best([]), None);
    assert_eq!(extension("/m/x.Mp3#2"), "mp3");
}

#[test]
fn comments_are_joined_once() {
    assert_eq!(joined_comment("warm up", ""), "warm up");
    assert_eq!(joined_comment("", "peak"), "peak");
    assert_eq!(joined_comment("warm up", "peak"), "warm up / peak");
    assert_eq!(joined_comment("warm up / peak", "peak"), "warm up / peak");
    assert_eq!(joined_comment("peak", "peak time"), "peak time");
}

#[test]
fn the_audio_identity_is_read_from_the_imported_entry() {
    assert_eq!(
        audio_id_in(r#"<ENTRY><INFO AUDIO_ID="AbC=" />"#).as_deref(),
        Some("AbC=")
    );
    assert_eq!(audio_id_in(r#"<ENTRY AUDIO_ID="" />"#), None);
    assert_eq!(audio_id_in("<ENTRY />"), None);
}

/// A library of `n` tracks, `/music/<i>.mp3`.
fn library(n: usize) -> (Library, Vec<i64>) {
    let mut lib = Library::open_in_memory().unwrap();
    let files = (0..n)
        .map(|i| (format!("/music/{i}.mp3").into(), FileFacts::default()))
        .collect();
    let ids = lib
        .add_read_files(files)
        .unwrap()
        .into_iter()
        .map(Option::unwrap)
        .collect();
    (lib, ids)
}

fn set(lib: &Library, id: i64, column: &str, value: impl rusqlite::ToSql) {
    lib.conn
        .execute(
            &format!("UPDATE tracks SET {column} = ?2 WHERE id = ?1"),
            params![id, value],
        )
        .unwrap();
}

fn cue(start_s: f64, hotcue: Option<u8>) -> CuePoint {
    CuePoint {
        kind: CuePoint::CUE,
        name: String::new(),
        start_s,
        len_s: 0.0,
        hotcue,
        display_order: 0,
        repeats: -1,
        color: None,
    }
}

#[test]
fn a_merge_moves_the_places_and_the_plays_to_the_kept_track() {
    let (mut lib, ids) = library(4);
    let (keep, other, x, y) = (ids[0], ids[1], ids[2], ids[3]);
    let list = lib
        .create_node(None, NodeKind::Playlist, "Set", None)
        .unwrap();
    lib.add_to_playlist(list, &[x, other, y]).unwrap();
    let both = lib
        .create_node(None, NodeKind::Playlist, "Both", None)
        .unwrap();
    lib.add_to_playlist(both, &[keep, x, other]).unwrap();
    let now = LocalTime {
        year: 2026,
        month: 12,
        day: 15,
        seconds: 3600,
    };
    let session = lib.start_history_session(now).unwrap();
    lib.add_history_entry(session, other, 0, now).unwrap();
    lib.merge_duplicates(keep, &[other]).unwrap();
    assert_eq!(
        lib.node_tracks(list).unwrap(),
        [x, keep, y],
        "the same place"
    );
    assert_eq!(
        lib.node_tracks(both).unwrap(),
        [keep, x],
        "not twice in a list"
    );
    assert_eq!(
        lib.history_entries(session).unwrap()[0].track_id,
        Some(keep)
    );
    assert!(lib.track(other).unwrap().is_none(), "out of the collection");
    assert!(lib.track(keep).unwrap().is_some());
}

#[test]
fn a_merge_keeps_the_best_of_the_fields_and_the_cues_of_one_copy() {
    let (mut lib, ids) = library(3);
    let (keep, a, b) = (ids[0], ids[1], ids[2]);
    set(&lib, keep, "rating", 2);
    set(&lib, a, "rating", 4);
    set(&lib, b, "rating", 3);
    set(&lib, keep, "playcount", 1);
    set(&lib, a, "playcount", 5);
    set(&lib, b, "playcount", 2);
    set(&lib, a, "color", 3);
    set(&lib, b, "color", 6);
    set(&lib, keep, "comment", "warm up");
    set(&lib, b, "comment", "peak");
    lib.save_cues(a, &[cue(1.0, Some(0)), cue(30.0, Some(1))])
        .unwrap();
    lib.save_cues(b, &[cue(99.0, Some(0))]).unwrap();
    lib.merge_duplicates(keep, &[a, b]).unwrap();
    let kept = lib.track(keep).unwrap().unwrap();
    assert_eq!(kept.rating, 4, "the highest");
    assert_eq!(kept.playcount, 8, "the sum");
    assert_eq!(kept.color, 3, "the first colour, as it had none");
    assert_eq!(kept.comment, "warm up / peak");
    let starts: Vec<f64> = lib.cues(keep).unwrap().iter().map(|c| c.start_s).collect();
    assert_eq!(starts, [1.0, 30.0], "one copy's cues, not mixed");
}

#[test]
fn the_kept_tracks_own_cues_and_colour_stay() {
    let (mut lib, ids) = library(2);
    let (keep, other) = (ids[0], ids[1]);
    set(&lib, keep, "color", 1);
    set(&lib, other, "color", 5);
    lib.save_cues(keep, &[cue(5.0, Some(2))]).unwrap();
    lib.save_cues(other, &[cue(1.0, Some(0))]).unwrap();
    lib.merge_duplicates(keep, &[other]).unwrap();
    assert_eq!(lib.track(keep).unwrap().unwrap().color, 1);
    let starts: Vec<f64> = lib.cues(keep).unwrap().iter().map(|c| c.start_s).collect();
    assert_eq!(starts, [5.0]);
}

#[test]
fn the_removed_tracks_identities_answer_for_the_kept_one() {
    let (mut lib, ids) = library(3);
    let (keep, a, b) = (ids[0], ids[1], ids[2]);
    assert!(lib.set_track_uid(keep, "same").unwrap());
    assert!(lib.set_track_uid(a, "same").unwrap());
    assert!(lib.set_track_uid(b, "lossy").unwrap());
    lib.conn
        .execute(
            "INSERT INTO uid_aliases (old_uid, track_id) VALUES ('older', ?1)",
            [b],
        )
        .unwrap();
    lib.merge_duplicates(keep, &[a, b]).unwrap();
    for uid in ["same", "lossy", "older"] {
        assert_eq!(lib.track_by_uid(uid).unwrap(), Some(keep), "{uid}");
    }
    assert!(
        !lib.is_replaced_uid("same").unwrap(),
        "its own identity is no alias"
    );
    assert!(lib.is_replaced_uid("lossy").unwrap());
}

#[test]
fn a_merge_into_a_track_gone_changes_nothing() {
    let (mut lib, ids) = library(2);
    lib.delete_tracks(&[ids[0]]).unwrap();
    assert!(lib.merge_duplicates(ids[0], &[ids[1]]).is_err());
    assert!(lib.track(ids[1]).unwrap().is_some());
}

#[test]
fn groups_set_aside_are_kept_and_leave_with_their_tracks() {
    let (mut lib, ids) = library(3);
    lib.set_not_duplicates(&[ids[2], ids[0], ids[1]]).unwrap();
    let pairs = lib.not_duplicates().unwrap();
    assert_eq!(
        pairs,
        HashSet::from([(ids[0], ids[1]), (ids[0], ids[2]), (ids[1], ids[2])])
    );
    lib.delete_tracks(&[ids[0]]).unwrap();
    assert_eq!(
        lib.not_duplicates().unwrap(),
        HashSet::from([(ids[1], ids[2])])
    );
}

#[test]
fn the_facts_hold_the_identities_and_lengths() {
    let (lib, ids) = library(2);
    set(&lib, ids[0], "uid", "h");
    set(&lib, ids[0], "duration_s", 12.5);
    set(
        &lib,
        ids[1],
        "nml_raw",
        r#"<ENTRY><INFO AUDIO_ID="QUJDREVGR0hJSktMTU5PUA==" /></ENTRY>"#,
    );
    let found = lib.duplicate_facts().unwrap();
    assert_eq!(found[0].uid.as_deref(), Some("h"));
    assert_eq!(found[0].duration_s, Some(12.5));
    assert_eq!(
        found[1].audio_id.as_deref(),
        Some("QUJDREVGR0hJSktMTU5PUA==")
    );
    let copies = lib.copy_facts().unwrap();
    assert!(copies[0].identified && !copies[1].identified);
    assert_eq!(copies[1].extension, "mp3");
    assert_eq!(lib.file_path(), None, "in memory");
}
