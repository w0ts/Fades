//! Which preferences Wi-Fi sync may carry between a person's own devices.
//!
//! An ALLOWLIST: a setting travels only when it is named under one of the
//! Preferences pages below. Everything else is in [`NEVER`], and a test
//! (`every_settings_field_is_decided`) fails when `Settings` gains a field
//! that is in neither list, so nobody adds a setting without deciding
//! whether it is portable.
//!
//! Never synced, and why: audio devices, routing, buffer and sample rate
//! (the hardware differs); music folders and every path (they exist on one
//! device only); controller selection, MIDI ports and the controllers' own
//! options; secrets (they are not in `Settings` at all: `secrets.json`);
//! the stem model and caches; window, layout and screen state, saved
//! layouts; recording settings and paths; the Wi-Fi sync settings
//! themselves; add-on settings; and anything that describes one device.
//!
//! A page travels as one item: `{"v":1,"page":"decks","values":{..}}`.
//! The receiver reads only the keys of the page it asked for, so a payload
//! that carries more (an older or a hostile sender) changes nothing else.

use serde_json::{Map, Value};

use crate::prefs::Settings;

/// One Preferences page's portable settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageDef {
    /// The item name and the key in the switches.
    pub id: &'static str,
    /// The page's title, as Preferences shows it.
    pub title: &'static str,
    /// The `Settings` fields that travel with the page.
    pub keys: &'static [&'static str],
}

pub(crate) const PORTABLE: [PageDef; 7] = [
    PageDef {
        id: "decks",
        title: "Decks",
        keys: &[
            "tempo_range",
            "bend_sensitivity",
            "bend_progressive",
            "keylock_scratch_range",
            "end_warning_s",
            "section_warning_bars",
            "played_state_delay",
            "own_tempo_start",
            "snap",
            "quantize",
            "load_only_stopped",
            "duplicate_same_track",
            "cue_to_marker",
            "auto_cue",
            "auto_cue_level_db",
            "fill_hotcues",
            "deck_tint",
            "deck_tint_cover",
            "wave_mode",
            "overview_wave_mode",
            "wave_palette",
            "wave_custom",
            "stems_default_load",
        ],
    },
    PageDef {
        id: "mixer",
        title: "Mixer",
        keys: &[
            "xfader_curve",
            "filter_model",
            "filter_resonance",
            "eq_model",
            "limiter_model",
            "mixer_fx_slots",
        ],
    },
    PageDef {
        id: "library",
        title: "Library",
        keys: &[
            "tags_serialization",
            "retag",
            "key_notation",
            "key_notation_exported",
            "key_highlight",
            "key_reference_focus",
            "bpm_range_mode",
            "row_height",
            "list_inplace_edit",
            "played_window",
            "auto_analyze_import",
            "auto_analyze_on_load",
        ],
    },
    PageDef {
        id: "next",
        title: "Next",
        keys: &["matching", "automation"],
    },
    PageDef {
        id: "effects",
        title: "Effects",
        keys: &[
            "fx_units",
            "fx_routing",
            "fx_restore_params",
            "fx_selection",
            "fx_catalogue",
        ],
    },
    PageDef {
        id: "sampler",
        title: "Sampler",
        keys: &[
            "sample_auto_play",
            "sample_one_shot_ignores_punch",
            "sample_one_shot_ignores_quantize",
            "sample_auto_gain",
            "sample_autosave_sets",
            "sample_decks_master",
        ],
    },
    PageDef {
        id: "features",
        title: "Features",
        keys: &["features"],
    },
];

/// Every other `Settings` field: decided, and not portable. Consulted by the
/// tests that stop a new setting from going unnoticed.
#[cfg(test)]
pub(crate) const NEVER: &[&str] = &[
    // Written back from the running app every frame (`app/settings.rs`), so
    // a synced value would be overwritten: decided against until each is
    // pushed into its owner.
    "deck_tempo_ranges",
    // What this device can do (the device test): never carried to another.
    "limits",
    // How this device reaches its controllers.
    "bridge_box_only",
    // The Overbridge boxes plugged into this device: their routes, buffer
    // and latency belong to this device.
    "overbridge",
    "deck_count_wanted",
    "fx_panel_mode",
    "fx_snapshots",
    "browser_columns",
    "device",
    "buffer_frames",
    "sample_rate",
    "monitor",
    "main_output",
    "master_mono",
    "monitor_mono",
    "deck_sizes",
    "deck_parts",
    "beat_jump_pages",
    "pad_modes",
    // A log of this device's own turntables, for finding a fault.
    "dvs_log",
    "dvs_clips",
    "screen_layout",
    "screen_layout_wide",
    "screen_idle_logo",
    "screen_quit_logo",
    "screen_logo",
    "input_routing",
    "external_mixer",
    "status",
    "slip_pause",
    "auto_master",
    "link_lead",
    "wifi_sync",
    "fades_sync",
    "clock_source_link",
    "on_air_master",
    "jog_seconds_per_turn",
    "jog_sensitivity",
    "jog_nudge_sensitivity",
    "jog_tension",
    "jog_turntable",
    "tempo_fader_relative",
    "s4",
    "platter_45",
    "deck_count",
    "show_fx",
    "global_left_loop_recorder",
    "loop_recorder_decay",
    "loop_recorder_latency_ms",
    "show_crossfader",
    "compact_hub",
    "hub_main",
    "main_four",
    "match_cards",
    "main_cd",
    "fx_pattern_kits",
    "storage_root",
    "storage_before",
    "storage_root_kind",
    "storage_move",
    "setup",
    "recordings_dir",
    "recording_prefix",
    "recording_split_mb",
    "confirm_recording",
    "recording_gain",
    "recording_format",
    "midi_clock_send",
    "midi_clock_outputs",
    "midi_clock_all_ports",
    "midi_clock_stop_after_s",
    "audio_switch",
    "inactive_devices",
    "midi_clock_offset_ms",
    "midi_clock_offsets",
    "samples_dir",
    "sets_dir",
    "stems_dir",
    "stems_beside_track",
    "realtime_stems",
    "realtime_stems_keep",
    "stem_cache_gb",
    "foreign_stems_dir",
    "layouts",
    "auto_save_layouts",
    "loaded_layout",
    "browser_left_width",
    "strip_scales",
    "browser_sources_hidden",
    "collections",
    "folder_scans",
    "library_xml",
    "music_use_xml",
    "music_xml",
    "import_folders_at_startup",
    "factory_kits_installed",
    "factory_kits",
    "hidden_tree_nodes",
    "show_track_editor",
    "tree_order",
    "not_guest_drives",
    "guest_collections",
    "favorites",
    "show_favorites",
    "show_preview_player",
    "micro_decks_with_browser",
    "show_tooltips",
    "dismissed_version",
    "addon_answers",
    "track_editor_wave",
    "wave_zoom_s",
    "strip_zoom_s",
    "date_lists",
    "live_input",
    "launchpad",
    "timecode",
    // The Diagnose recorder is switched on to study one device's audio.
    "diagnose",
];

/// Fields `Settings` reads but never writes (so they are not in its JSON):
/// listed so that the test can still see them.
#[cfg(test)]
pub(crate) const UNWRITTEN: &[&str] = &["slip_pause", "date_lists"];

pub(crate) fn page(id: &str) -> Option<&'static PageDef> {
    PORTABLE.iter().find(|p| p.id == id)
}

/// Every field of the settings, as JSON (done once for all the pages).
pub(crate) fn all_fields(settings: &Settings) -> Map<String, Value> {
    match serde_json::to_value(settings) {
        Ok(Value::Object(all)) => all,
        _ => Map::new(),
    }
}

/// The values of one page out of every field: only its allowlisted keys.
pub(crate) fn values_of(all: &Map<String, Value>, page: &PageDef) -> Map<String, Value> {
    page.keys
        .iter()
        .filter_map(|k| Some(((*k).to_owned(), all.get(*k)?.clone())))
        .collect()
}

/// The values of one page, from the settings: only its allowlisted keys.
pub(crate) fn values(settings: &Settings, page: &PageDef) -> Map<String, Value> {
    values_of(&all_fields(settings), page)
}

/// A page as it travels.
pub(crate) fn encode(settings: &Settings, page: &PageDef) -> Vec<u8> {
    encode_values(page, values(settings, page))
}

pub(crate) fn encode_values(page: &PageDef, values: Map<String, Value>) -> Vec<u8> {
    let payload = serde_json::json!({
        "v": 1,
        "page": page.id,
        "values": Value::Object(values),
    });
    serde_json::to_vec_pretty(&payload).unwrap_or_default()
}

/// The values of a page that arrived, keeping only the keys the page may
/// carry; anything else in the payload is ignored. An unreadable payload, or
/// one for another page, is an error.
pub(crate) fn decode(bytes: &[u8], page: &PageDef) -> Result<Map<String, Value>, String> {
    let payload: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if payload.get("page").and_then(Value::as_str) != Some(page.id) {
        return Err("not the page asked for".to_owned());
    }
    let Some(Value::Object(sent)) = payload.get("values") else {
        return Err("no values".to_owned());
    };
    Ok(page
        .keys
        .iter()
        .filter_map(|k| Some(((*k).to_owned(), sent.get(*k)?.clone())))
        .collect())
}

/// The page `now`, edited here, with what this version cannot read of
/// `last` (the page it was made from) put back; `None` when there is nothing
/// of the kind.
pub(crate) fn carried(page: &PageDef, now: &[u8], last: &[u8]) -> Option<Vec<u8>> {
    let last: Value = serde_json::from_slice(last).ok()?;
    let sent = last.get("values")?.as_object()?;
    let (read, refused) = applied(&Settings::default(), page, sent);
    let mut read = values(&read, page);
    read.retain(|key, _| !refused.contains(key));
    let mut payload: Value = serde_json::from_slice(now).ok()?;
    let own = payload.get_mut("values")?;
    let next = with_unread(own, &Value::Object(read), last.get("values")?);
    if next == *own {
        return None;
    }
    *own = next;
    serde_json::to_vec_pretty(&payload).ok()
}

/// `now` with what `last` holds and `read` (the same as this version reads
/// it) does not: fields as they came, names in a list at its end.
fn with_unread(now: &Value, read: &Value, last: &Value) -> Value {
    match (now, read, last) {
        (Value::Object(now), Value::Object(read), Value::Object(last)) => {
            let mut next = now.clone();
            for (key, value) in last {
                match (read.get(key), now.get(key)) {
                    (None, _) => next.insert(key.clone(), value.clone()),
                    (Some(read), Some(now)) => {
                        next.insert(key.clone(), with_unread(now, read, value))
                    }
                    (Some(_), None) => None,
                };
            }
            Value::Object(next)
        }
        (Value::Array(now), Value::Array(read), Value::Array(last)) => {
            let unread = last
                .iter()
                .filter(|v| v.is_string() && !read.contains(v) && !now.contains(v));
            Value::Array(now.iter().chain(unread).cloned().collect())
        }
        _ => now.clone(),
    }
}

/// The settings with the values of `sent` for the page's keys: a new value,
/// the old ones untouched. A value that does not read back (a later
/// version's) is left out and the rest still applies. Returns the new
/// settings and the fields that could not be taken.
pub(crate) fn applied(
    settings: &Settings,
    page: &PageDef,
    sent: &Map<String, Value>,
) -> (Settings, Vec<String>) {
    let Ok(mut current) = serde_json::to_value(settings) else {
        return (settings.clone(), Vec::new());
    };
    let (mut result, mut refused) = (settings.clone(), Vec::new());
    for key in page.keys {
        let Some(value) = sent.get(*key) else {
            continue;
        };
        let Some(slot) = current.get_mut(*key) else {
            continue;
        };
        let old = std::mem::replace(slot, value.clone());
        if let Ok(next) = serde_json::from_value::<Settings>(current.clone()) {
            result = next;
        } else {
            refused.push((*key).to_owned());
            current[*key] = old;
        }
    }
    (result.into_loaded(), refused)
}

#[cfg(test)]
mod tests;
