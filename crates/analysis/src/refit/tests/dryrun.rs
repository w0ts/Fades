//! A dry run of the tempo-change detection on real music, opt-in. It reads
//! the audio files under a folder (read only, never writes anything) and
//! prints, for each track: the steady tempo found (as [`crate::analyze`]
//! finds it), whether the track is flagged as changing tempo, the verdict,
//! the windows read and how many are clear, the usual tempo, the longest
//! stretch at another tempo and how far off it is, the map's pins and main
//! tempo, how far the best steady grid misses the map's beats at worst,
//! where the counted beats sit against the grid, and the timings.
//!
//! Run it on a copy of the music, one thread at the lowest priority:
//!
//! ```text
//! FADES_TEMPO_DRYRUN=/path/to/a/copy FADES_TEMPO_DRYRUN_MAX=200 nice -n 19 cargo test --release -j 6 -p fades-analysis --lib refit::tests::dryrun -- --ignored --nocapture --test-threads=1
//! ```
//!
//! `FADES_TEMPO_DRYRUN_MAX` caps the tracks (200 when not set) and
//! `FADES_TEMPO_DRYRUN_SKIP` skips the first ones in name order (none when
//! not set), to read another set.

use std::path::{Path, PathBuf};
use std::time::Instant;

use super::super::{Verdict, detect};
use crate::Options;
use crate::onset::envelopes;
use crate::signal::mono_at_analysis_rate;
use crate::tempo::estimate;

const AUDIO: [&str; 10] = [
    "mp3", "flac", "wav", "aif", "aiff", "m4a", "mp4", "aac", "ogg", "opus",
];
const DEFAULT_MAX: usize = 200;

/// Up to `max` audio files under `dir`, in name order, links not followed.
fn audio_files(dir: &Path, max: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        eprintln!("cannot read {}", dir.display());
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
    paths.sort();
    for path in paths {
        if out.len() >= max {
            return;
        }
        let Ok(kind) = std::fs::symlink_metadata(&path).map(|m| m.file_type()) else {
            continue;
        };
        let audio = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| AUDIO.contains(&e.to_ascii_lowercase().as_str()));
        if kind.is_dir() {
            audio_files(&path, max, out);
        } else if kind.is_file() && audio {
            out.push(path);
        }
    }
}

fn number(name: &str, default: usize) -> usize {
    fades_formats::env::var(name)
        .and_then(|m| m.parse().ok())
        .unwrap_or(default)
}

fn or_dash(value: Option<f64>) -> String {
    value.map_or_else(|| "-".into(), |b| format!("{b:.2}"))
}

#[test]
#[ignore = "needs FADES_TEMPO_DRYRUN pointing to a folder of music (a copy)"]
fn tempo_changes_on_real_music() {
    let dir = fades_formats::env::var("FADES_TEMPO_DRYRUN").expect("FADES_TEMPO_DRYRUN not set");
    let (max, skip) = (
        number("FADES_TEMPO_DRYRUN_MAX", DEFAULT_MAX),
        number("FADES_TEMPO_DRYRUN_SKIP", 0),
    );
    let mut files = Vec::new();
    audio_files(Path::new(&dir), skip + max, &mut files);
    println!(
        "track\testimate_bpm\tflagged\tverdict\twindows\tclear\tsharpness\tusual_bpm\tchanged_bars\tchange_pct\tpins\tmain_bpm\tworst_miss_ms\tphase_beats\testimate_ms\tdetect_ms"
    );
    let (mut flagged, mut done) = (0, 0);
    for path in files.iter().skip(skip) {
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let track = match fades_decode::decode_file(path) {
            Ok(track) => track,
            Err(e) => {
                println!("{name}\tcannot decode: {e}");
                continue;
            }
        };
        let started = Instant::now();
        let env = envelopes(&mono_at_analysis_rate(&track));
        let Some(grid) = estimate(&env, Options::default().bpm_range) else {
            println!("{name}\tno tempo");
            continue;
        };
        let estimate_ms = started.elapsed().as_secs_f64() * 1e3;
        let started = Instant::now();
        let found = detect(&env, &grid);
        let detect_ms = started.elapsed().as_secs_f64() * 1e3;
        let changes = found.verdict == Verdict::Changes;
        done += 1;
        flagged += usize::from(changes);
        println!(
            "{name}\t{:.2}\t{changes}\t{:?}\t{}\t{}\t{:.1}\t{}\t{}\t{:.2}\t{}\t{}\t{:.1}\t{:.2}\t{estimate_ms:.0}\t{detect_ms:.1}",
            grid.bpm,
            found.verdict,
            found.windows,
            found.clear,
            found.sharpness,
            or_dash(found.usual_bpm),
            found.changed_bars,
            found.change * 100.0,
            found.pins,
            or_dash(found.main_bpm),
            found.worst_miss_s * 1e3,
            found.phase,
        );
    }
    println!("{done} tracks analysed, {flagged} flagged as changing tempo");
}
