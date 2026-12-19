use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;

fn keys_of_settings() -> BTreeSet<String> {
    let Ok(Value::Object(all)) = serde_json::to_value(Settings::default()) else {
        panic!("Settings is not an object");
    };
    all.keys().cloned().collect()
}

/// A setting added to `Settings` must be decided here: portable (named under
/// a page) or never. This fails until it is.
#[test]
fn every_settings_field_is_decided() {
    let fields = keys_of_settings();
    let portable: Vec<&str> = PORTABLE
        .iter()
        .flat_map(|p| p.keys.iter().copied())
        .collect();
    let never: Vec<&str> = NEVER.to_vec();
    let decided: BTreeSet<String> = portable
        .iter()
        .chain(never.iter())
        .map(|s| (*s).to_owned())
        .collect();
    let undecided: Vec<&String> = fields.difference(&decided).collect();
    assert!(
        undecided.is_empty(),
        "decide in wifi_sync/portable.rs whether these are portable: {undecided:?}"
    );
    // Nothing is listed that Settings does not have (a renamed or removed
    // field would otherwise stay in the allowlist, naming nothing).
    let unwritten: BTreeSet<&str> = UNWRITTEN.iter().copied().collect();
    let stale: Vec<&&str> = portable
        .iter()
        .chain(never.iter())
        .filter(|k| !fields.contains(**k) && !unwritten.contains(**k))
        .collect();
    assert!(stale.is_empty(), "named but not in Settings: {stale:?}");
    // No field is both, or listed twice.
    let mut seen = BTreeSet::new();
    for key in portable.iter().chain(never.iter()) {
        assert!(seen.insert(*key), "{key} is listed twice");
    }
}

#[test]
fn what_never_travels_is_named_in_the_never_list() {
    for key in [
        "device",
        "buffer_frames",
        "sample_rate",
        "input_routing",
        "external_mixer",
        "inactive_devices",
        "audio_switch",
        "collections",
        "folder_scans",
        "library_xml",
        "music_xml",
        "recordings_dir",
        "samples_dir",
        "sets_dir",
        "stems_dir",
        "foreign_stems_dir",
        "stem_cache_gb",
        "realtime_stems",
        "layouts",
        "loaded_layout",
        "compact_hub",
        "hub_main",
        "screen_layout",
        "midi_clock_outputs",
        "midi_clock_offsets",
        "s4",
        "wifi_sync",
        "timecode",
        "live_input",
        "favorites",
        "hidden_tree_nodes",
        "show_track_editor",
        "tree_order",
        "date_lists",
        "deck_tempo_ranges",
        "fx_snapshots",
        "browser_columns",
    ] {
        assert!(NEVER.contains(&key), "{key} is portable");
        assert!(
            !PORTABLE.iter().any(|p| p.keys.contains(&key)),
            "{key} is on a page"
        );
    }
}

/// Settings with something recognisable in every field that must stay home.
fn loaded() -> Settings {
    Settings {
        device: Some("Secret DAC 9000".to_owned()),
        buffer_frames: Some(777),
        sample_rate: Some(96_000),
        recordings_dir: PathBuf::from("/Users/someone/Private recordings"),
        samples_dir: PathBuf::from("/Users/someone/Samples"),
        screen_logo: Some(PathBuf::from("/Users/someone/logo.png")),
        library_xml: Some(PathBuf::from("/Users/someone/library.xml")),
        favorites: vec!["/Users/someone/Music/fav".to_owned()],
        midi_clock_outputs: vec!["Secret MIDI port".to_owned()],
        wifi_sync: crate::wifi_sync::WifiSyncSettings {
            name: "Someone's Mac".to_owned(),
            ..crate::wifi_sync::WifiSyncSettings::default()
        },
        tempo_range: 0.5,
        xfader_curve: 0.9,
        ..Settings::default()
    }
}

#[test]
fn nothing_that_stays_home_is_in_any_page_that_travels() {
    let s = loaded();
    let mut text = String::new();
    for page in &PORTABLE {
        text.push_str(&String::from_utf8(encode(&s, page)).unwrap());
    }
    for home in [
        "Secret DAC",
        "777",
        "96000",
        "/Users/",
        "someone",
        "Secret MIDI",
        "library.xml",
        "Someone's Mac",
    ] {
        assert!(!text.contains(home), "{home} would leave this device");
    }
    assert!(text.contains("0.5"), "the portable values do travel");
}

#[test]
fn a_page_carries_only_its_own_keys() {
    let s = loaded();
    for page in &PORTABLE {
        let Value::Object(map) =
            serde_json::from_slice::<Value>(&encode(&s, page)).unwrap()["values"].clone()
        else {
            panic!("no values");
        };
        let got: BTreeSet<&str> = map.keys().map(String::as_str).collect();
        let want: BTreeSet<&str> = page.keys.iter().copied().collect();
        assert_eq!(got, want, "{}", page.id);
    }
}

#[test]
fn a_hostile_payload_changes_only_the_allowlisted_keys_of_its_page() {
    let mine = loaded();
    // The sender's whole settings, with a different value everywhere.
    let mut theirs = serde_json::to_value(Settings::default()).unwrap();
    theirs["device"] = json!("Evil Device");
    theirs["recordings_dir"] = json!("/etc");
    theirs["buffer_frames"] = json!(1);
    theirs["tempo_range"] = json!(0.16);
    theirs["xfader_curve"] = json!(0.1);
    let payload = serde_json::to_vec(&json!({"v": 1, "page": "decks", "values": theirs})).unwrap();
    let decks = page("decks").unwrap();
    let sent = decode(&payload, decks).unwrap();
    let got: BTreeSet<&str> = sent.keys().map(String::as_str).collect();
    assert!(
        got.is_subset(&decks.keys.iter().copied().collect()),
        "{got:?}"
    );
    let (after, refused) = applied(&mine, decks, &sent);
    assert_eq!(refused, Vec::<String>::new());
    assert!(
        (after.tempo_range - 0.16).abs() < 1e-6,
        "the page's own key"
    );
    // Everything outside the page is as it was, field for field: putting the
    // page's own values back gives the original settings.
    let (back, _) = applied(&after, decks, &values(&mine, decks));
    assert_eq!(back, mine, "nothing outside the page was touched");
    assert_eq!(after.device, mine.device);
    assert_eq!(after.recordings_dir, mine.recordings_dir);
    assert_eq!(after.buffer_frames, mine.buffer_frames);
    assert!(
        (after.xfader_curve - mine.xfader_curve).abs() < 1e-6,
        "another page"
    );
}

#[test]
fn a_payload_for_another_page_or_without_values_is_refused() {
    let decks = page("decks").unwrap();
    let mixer_payload = encode(&Settings::default(), page("mixer").unwrap());
    assert!(decode(&mixer_payload, decks).is_err());
    assert!(decode(b"not json", decks).is_err());
    assert!(decode(br#"{"page":"decks"}"#, decks).is_err());
    assert_eq!(
        decode(br#"{"page":"decks","values":{"unknown":1}}"#, decks).unwrap(),
        Map::new()
    );
}

#[test]
fn applying_what_was_taken_from_the_same_settings_changes_nothing() {
    let s = loaded();
    for page in &PORTABLE {
        let sent = values(&s, page);
        let (after, refused) = applied(&s, page, &sent);
        assert_eq!(refused, Vec::<String>::new(), "{}", page.id);
        assert_eq!(after, s, "{}", page.id);
    }
}

#[test]
fn a_value_that_does_not_read_back_is_left_out_and_the_rest_applies() {
    let mine = Settings::default();
    let decks = page("decks").unwrap();
    let mut sent = values(&mine, decks);
    sent.insert("tempo_range".into(), json!("not a number"));
    sent.insert("snap".into(), json!(!mine.snap));
    let (after, refused) = applied(&mine, decks, &sent);
    assert_eq!(refused, vec!["tempo_range".to_owned()]);
    assert_eq!(after.snap, !mine.snap);
    assert!((after.tempo_range - mine.tempo_range).abs() < 1e-9);
}
