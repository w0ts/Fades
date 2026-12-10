//! The Fades Share manager on its own: nothing listens until it is asked
//! to, and its settings read tolerantly. Send and accept between two apps
//! is tested in `app/tests/wifi_send.rs`.

use std::time::Instant;

use super::{Config, WifiSync, WifiSyncSettings};

#[test]
fn nothing_listens_and_nothing_is_identified_until_asked() {
    let mut sync = WifiSync::new(Config::offline());
    sync.tick(&WifiSyncSettings::default(), false, false, Instant::now());
    assert!(!sync.listening() && sync.port().is_none());
    assert!(sync.hashing().is_none(), "no identity worker");
    let view = sync.view();
    assert!(view.error.is_none() && view.givers.is_empty() && !view.busy);
    // A Fades Sync device needs every track's identity: the worker starts,
    // and still nothing listens.
    sync.tick(&WifiSyncSettings::default(), false, true, Instant::now());
    assert!(sync.hashing().is_some());
    assert!(!sync.listening());
    sync.tick(&WifiSyncSettings::default(), false, false, Instant::now());
    assert!(sync.hashing().is_none(), "stopped when no longer needed");
}

#[test]
fn settings_files_from_before_load_and_a_bad_field_falls_back() {
    use crate::prefs::Settings;
    let (old, _) = Settings::from_json("{}");
    assert_eq!(old.wifi_sync, WifiSyncSettings::default());
    // The earlier own-device sync's fields are read past, the rest kept.
    let (earlier, _) = Settings::from_json(
        r#"{"wifi_sync": {"enabled": true, "sync_mappings": true, "sync_prefs": ["decks"], "name": "Studio"}}"#,
    );
    assert_eq!(earlier.wifi_sync.name, "Studio");
    let (named, _) = Settings::from_json(r#"{"wifi_sync": {"name": "Studio", "later_field": 1}}"#);
    assert_eq!(named.wifi_sync.name, "Studio");
    let (wrong, _) = Settings::from_json(r#"{"wifi_sync": 5}"#);
    assert_eq!(wrong.wifi_sync, WifiSyncSettings::default());
}

#[test]
fn writing_identities_is_on_by_default_and_an_older_file_without_it_reads_as_on() {
    assert!(WifiSyncSettings::default().burn_identity.0);
    let older: WifiSyncSettings =
        serde_json::from_str(r#"{"enabled":true,"name":"Studio"}"#).unwrap();
    assert!(
        older.burn_identity.0,
        "tolerant: a missing field is the default"
    );
    let off: WifiSyncSettings = serde_json::from_str(r#"{"burn_identity":false}"#).unwrap();
    assert!(!off.burn_identity.0);
    let again: WifiSyncSettings =
        serde_json::from_str(&serde_json::to_string(&off).unwrap()).unwrap();
    assert!(!again.burn_identity.0, "off is kept");
}
