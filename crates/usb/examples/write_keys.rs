//! Writes the keys `readers/check.py` has other programs' readers open. Its one argument is
//! a JSON file: `today`, `offset_ms` and `exports`, run in order, each with its `dest`,
//! `merge`, `tracks` and `playlists` (indices into the tracks).

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use fades_usb::drive_file::Analyses;
use fades_usb::export::Options;
use fades_usb::job::{Job, Status, run};
use fades_usb::m3u::{PlaylistKey, Playlists};
use fades_usb::pdb::seed;
use fades_usb::track::{SourceCue, SourceTrack, device_track_from};
use serde_json::Value;

fn text(v: &Value, name: &str) -> String {
    v[name].as_str().expect(name).to_owned()
}

fn small(v: &Value) -> Option<u8> {
    v.as_u64().map(|n| u8::try_from(n).expect("fits"))
}

fn list(v: &Value) -> &[Value] {
    v.as_array().expect("array")
}

fn cue(v: &Value) -> SourceCue {
    SourceCue {
        kind: i32::try_from(v["kind"].as_i64().expect("kind")).expect("fits"),
        start_s: v["start_s"].as_f64().expect("start_s"),
        len_s: v["len_s"].as_f64().expect("len_s"),
        hotcue: small(&v["slot"]),
        name: text(v, "name"),
        color: v["color"].as_str().map(str::to_owned),
    }
}

fn track(v: &Value) -> SourceTrack {
    SourceTrack {
        path: text(v, "path"),
        title: text(v, "title"),
        artist: text(v, "artist"),
        album: text(v, "album"),
        genre: text(v, "genre"),
        musical_key: small(&v["musical_key"]),
        bpm: v["bpm"].as_f64(),
        grid_anchor_s: v["anchor_s"].as_f64(),
        duration_s: v["duration_s"].as_f64(),
        rating: small(&v["rating"]).expect("rating"),
        cues: list(&v["cues"]).iter().map(cue).collect(),
        ..SourceTrack::default()
    }
}

fn playlists(v: &Value) -> Playlists {
    list(v)
        .iter()
        .map(|p| {
            let folders = list(&p["folders"])
                .iter()
                .map(|f| f.as_str().expect("folder").to_owned())
                .collect();
            let tracks = list(&p["tracks"])
                .iter()
                .map(|i| usize::try_from(i.as_u64().expect("index")).expect("fits"))
                .collect();
            let name = text(p, "name");
            (PlaylistKey { folders, name }, tracks)
        })
        .collect()
}

fn main() {
    let path = std::env::args().nth(1).expect("the JSON file");
    let spec: Value =
        serde_json::from_slice(&std::fs::read(path).expect("read")).expect("valid JSON");
    let offset_ms = spec["offset_ms"].as_f64().expect("offset_ms");
    for one in list(&spec["exports"]) {
        let merge = one["merge"].as_bool().expect("merge");
        let job = Job {
            tracks: list(&one["tracks"])
                .iter()
                .map(|t| device_track_from(&track(t), offset_ms))
                .collect(),
            dest: PathBuf::from(text(one, "dest")),
            seed: seed::build(),
            playlists: playlists(&one["playlists"]),
            options: Options {
                merge,
                refresh_existing: true,
                reanalyse: false,
                today: text(&spec, "today"),
            },
            sweep_orphans: !merge,
            cache: None,
            offset_ms,
            pace: None,
            drive_analysis: Analyses::new(),
            engine: true,
        };
        let out = run(job, &Mutex::new(Status::default()), &AtomicBool::new(false));
        let report = out.report.expect("a report");
        assert!(report.ok(), "{:?}", report.errors);
        assert!(out.engine.is_some(), "the Engine library was not written");
        assert!(out.no_waveform.is_empty(), "{:?}", out.no_waveform);
    }
}
