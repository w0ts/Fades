//! Our side of the equivalence check against the earlier app's writer. Opt-in: set
//! `FADES_USB_EQUIV` to a folder holding `spec.json` and `tk_analysis.json` (written by
//! the reference side) and run with `--ignored`. Writes `my_key_<n>/`, `my_report_<n>.json`
//! and `my_analysis.json` there, for a byte-by-byte comparison of the two trees.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fades_usb::anlz::Cue;
use fades_usb::export::{Options, Quiet, export};
use fades_usb::m3u::{PlaylistKey, Playlists, write_playlists};
use fades_usb::orphans::{find_orphans, remove_orphans};
use fades_usb::pdb::seed;
use fades_usb::plan::strip_macos_metadata;
use fades_usb::track::DeviceTrack;
use fades_usb::waveform::{Waveform, analyse_file};
use serde_json::{Value, json};

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("dir");
    for e in std::fs::read_dir(from).expect("read").flatten() {
        let target = to.join(e.file_name());
        if e.file_type().expect("type").is_dir() {
            copy_tree(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), &target).expect("copy");
        }
    }
}

fn ints(v: &Value) -> Vec<i32> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|x| i32::try_from(x.as_i64().expect("int")).expect("fits"))
        .collect()
}

fn waveform(v: &Value) -> Waveform {
    Waveform {
        preview: ints(&v["preview"]),
        detail: ints(&v["detail"]),
        colour: v["colour"]
            .as_array()
            .expect("colours")
            .iter()
            .map(|c| {
                let c = ints(c);
                (c[0], c[1], c[2])
            })
            .collect(),
    }
}

fn cue(v: &Value) -> Cue {
    Cue {
        time_ms: v["time_ms"].as_i64().expect("time"),
        hot_cue: u32::try_from(v["hot_cue"].as_u64().expect("hot")).expect("fits"),
        loop_end_ms: v["loop_end_ms"].as_i64(),
        rgb: v["rgb"].as_array().map(|c| {
            let c = ints(&Value::Array(c.clone()));
            (c[0] as u8, c[1] as u8, c[2] as u8)
        }),
        ..Cue::default()
    }
}

fn device_track(s: &Value) -> DeviceTrack {
    let text = |k: &str| s[k].as_str().expect("text").to_owned();
    let int = |k: &str| s[k].as_i64().expect("int");
    DeviceTrack {
        source: PathBuf::from(text("source")),
        title: text("title"),
        artist: text("artist"),
        album: text("album"),
        genre: text("genre"),
        key: text("key"),
        bpm: s["bpm"].as_f64().expect("bpm"),
        duration_s: int("duration_s"),
        bitrate_kbps: int("bitrate_kbps"),
        sample_rate: int("sample_rate"),
        rating: int("rating"),
        year: int("year"),
        first_beat_ms: s["first_beat_ms"].as_f64().expect("first beat"),
        cues: s["cues"]
            .as_array()
            .expect("cues")
            .iter()
            .map(cue)
            .collect(),
        ..DeviceTrack::default()
    }
}

fn index_list(v: &Value) -> Vec<usize> {
    v.as_array().map_or_else(Vec::new, |a| {
        a.iter()
            .map(|x| x.as_u64().expect("index") as usize)
            .collect()
    })
}

fn playlists(run: &Value) -> Playlists {
    run["playlists"]
        .as_array()
        .expect("playlists")
        .iter()
        .map(|p| {
            let folders = p["folders"]
                .as_array()
                .expect("folders")
                .iter()
                .map(|f| f.as_str().expect("folder").to_owned())
                .collect();
            let key = PlaylistKey {
                folders,
                name: p["name"].as_str().expect("name").to_owned(),
            };
            (key, index_list(&p["members"]))
        })
        .collect()
}

fn run_one(root: &Path, n: usize, run: &Value, spec: &[Value], analysis: &Value) -> Value {
    let dest = root.join(format!("my_key_{n}"));
    let _ = std::fs::remove_dir_all(&dest);
    if n > 0 {
        copy_tree(&root.join(format!("my_key_{}", n - 1)), &dest);
    }
    let analyse = index_list(&run["analyse"]);
    let move_cue = run["move_cue"].as_u64().map(|i| i as usize);
    let mut tracks: Vec<DeviceTrack> = index_list(&run["tracks"])
        .into_iter()
        .map(|i| {
            let mut t = device_track(&spec[i]);
            if move_cue == Some(i) {
                t.cues[0] = Cue {
                    time_ms: t.cues[0].time_ms + 250,
                    hot_cue: 1,
                    ..Cue::default()
                };
            }
            if analyse.contains(&i) {
                let w = waveform(&analysis[t.source.to_string_lossy().as_ref()]);
                t.waveform.clone_from(&w.preview);
                t.analysis = Some(w);
            }
            t
        })
        .collect();
    let lists = playlists(run);
    let options = Options {
        merge: run["merge"].as_bool().expect("merge"),
        refresh_existing: true,
        reanalyse: false,
        today: fades_formats::env::var("FADES_USB_TODAY").expect("FADES_USB_TODAY"),
    };
    let (report, _) = export(
        &mut tracks,
        &dest,
        &seed::build(),
        &lists,
        &options,
        0.0,
        &mut Quiet,
    );
    write_playlists(&dest, &tracks, &lists).expect("m3u8");
    strip_macos_metadata(&dest);
    let orphans = find_orphans(&dest);
    let mut out = json!({
        "errors": report.errors, "on_key": report.on_key, "added": report.added,
        "unchanged": report.unchanged, "replaced": report.replaced, "kept": report.kept,
        "reused": report.reused, "copied": report.copied,
        "orphans": [orphans.count(), orphans.bytes],
    });
    if run["sweep"].as_bool() == Some(true) && !orphans.is_empty() {
        out["removed"] = json!(remove_orphans(&dest, &orphans).0);
    }
    out
}

#[test]
#[ignore = "needs the reference side's spec: set FADES_USB_EQUIV"]
fn equivalence_with_the_reference_writer() {
    let root = PathBuf::from(fades_formats::env::var("FADES_USB_EQUIV").expect("FADES_USB_EQUIV"));
    let spec: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("spec.json")).expect("spec"))
            .expect("json");
    let analysis: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("tk_analysis.json")).expect("analysis"),
    )
    .expect("json");
    let tracks = spec["tracks"].as_array().expect("tracks");
    for (n, run) in spec["runs"].as_array().expect("runs").iter().enumerate() {
        let report = run_one(&root, n, run, tracks, &analysis);
        std::fs::write(
            root.join(format!("my_report_{n}.json")),
            serde_json::to_string_pretty(&report).expect("json"),
        )
        .expect("report");
    }
    let mine: BTreeMap<String, Value> = tracks
        .iter()
        .map(|t| {
            let path = t["source"].as_str().expect("source");
            let w = analyse_file(Path::new(path)).expect("analysed");
            (
                path.to_owned(),
                json!({"preview": w.preview, "detail": w.detail, "colour": w.colour}),
            )
        })
        .collect();
    std::fs::write(
        root.join("my_analysis.json"),
        serde_json::to_string(&mine).expect("json"),
    )
    .expect("analysis");
}
