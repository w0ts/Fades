//! The section maps of real tracks, printed for a person to read. Opt-in:
//! `FADES_SECTIONS_LIBRARY` points at a COPY of a library and
//! `FADES_SECTIONS_TRACKS` lists track ids (`1,4,9`); stems are looked for
//! in `FADES_SECTIONS_STEMS` (folders separated by `:`), else in the app's
//! own folder. The library copy is opened, so never give the original.
//! With `FADES_SECTIONS_DUMP` (a file) each track's bar levels are written
//! there too, for `fades_analysis::section_map`'s own opt-in test to read.

use std::path::PathBuf;

use std::fmt::Write as _;

use fades_analysis::section_map::{self, BarLevels, Placed};
use fades_library::Library;

use super::find;
use crate::stems::StemDirs;

fn bars_of(parts: &[Placed], bar_s: f64, end_s: f64) -> String {
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let next = parts.get(i + 1).map_or(end_s, |n| n.start_s);
            let bars = ((next - p.start_s) / bar_s).round();
            format!("{} {bars}", p.kind.key())
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

/// One track's levels as a line of the dump: `id|label|bar seconds|source|`
/// then per bar `kick,bass,drums,other,vocal,loud` (vocal `-` when none),
/// bars separated by `;`.
fn dump_line(id: i64, label: &str, bar_s: f64, source: &str, levels: &[BarLevels]) -> String {
    let mut line = format!("{id}|{}|{bar_s}|{source}|", label.replace(['|', '\n'], " "));
    for (i, l) in levels.iter().enumerate() {
        let vocal = l.vocal.map_or_else(|| "-".to_owned(), |v| v.to_string());
        let sep = if i == 0 { "" } else { ";" };
        write!(
            line,
            "{sep}{},{},{},{},{vocal},{}",
            l.kick, l.bass, l.drums, l.other, l.loud
        )
        .expect("a String takes any text");
    }
    line
}

fn stem_dirs() -> StemDirs {
    let mut dirs = std::env::var("FADES_SECTIONS_STEMS")
        .unwrap_or_default()
        .split(':')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect::<Vec<_>>()
        .into_iter();
    let own = dirs.next().unwrap_or_else(crate::stems::default_dir);
    StemDirs {
        own,
        earlier: Vec::new(),
        theirs: None,
        beside_track: false,
        cache: dirs.next(),
    }
}

#[test]
#[ignore = "needs a copy of a real library: FADES_SECTIONS_LIBRARY and FADES_SECTIONS_TRACKS"]
fn print_the_section_maps_of_real_tracks() {
    let Ok(path) = std::env::var("FADES_SECTIONS_LIBRARY") else {
        return;
    };
    assert!(
        !path.ends_with("Application Support/Fades/library.sqlite"),
        "give a copy of the library, never the original"
    );
    let lib = Library::open(&path).expect("the library copy opens");
    let dirs = stem_dirs();
    let ids: Vec<i64> = std::env::var("FADES_SECTIONS_TRACKS")
        .unwrap_or_default()
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    let mut dump = String::new();
    for id in ids {
        let Ok(Some(row)) = lib.track(id) else {
            println!("#{id}: not in the library");
            continue;
        };
        let (Some(map), Some(file)) = (
            fades_library::grid::track_map(&row, &[]),
            fades_library::paths::local_file(&row.path),
        ) else {
            println!("#{id}: no grid or no file");
            continue;
        };
        let Ok(mix) = fades_decode::decode_file(&file) else {
            println!("#{id}: cannot decode");
            continue;
        };
        let stems = lib
            .stem_hash(id)
            .ok()
            .flatten()
            .and_then(|h| dirs.find(h, Some(&file)))
            .and_then(|f| fades_decode::decode_stems(&f).ok());
        let bar_s = 240.0 / map.bpm();
        let end = mix.duration_s();
        println!(
            "\n#{id} {} - {} [{}] {:.0} BPM {:.0} s",
            row.artist,
            row.title,
            row.genre,
            map.bpm(),
            end
        );
        let label = format!("{} - {} [{}]", row.artist, row.title, row.genre);
        let bars = section_map::bar_starts(&map, end);
        if let Some(stems) = &stems {
            let found = find(&mix, Some(stems), &map);
            println!("  stems: {}", bars_of(&found.parts, bar_s, end));
            if let Some(levels) = section_map::from_stems(stems, &bars) {
                dump.push_str(&dump_line(id, &label, bar_s, "stems", &levels));
                dump.push('\n');
            }
        }
        let found = find(&mix, None, &map);
        println!("  mix:   {}", bars_of(&found.parts, bar_s, end));
        let levels = section_map::from_mix(&mix, &bars);
        dump.push_str(&dump_line(id, &label, bar_s, "mix", &levels));
        dump.push('\n');
        if let Ok(Some(auto)) = lib.automatic_cues(id) {
            let marks: Vec<String> = auto
                .cues
                .iter()
                .filter(|c| !super::is_section(c))
                .map(|c| format!("{} {:.0}", c.kind, (c.start_s / bar_s).round()))
                .collect();
            println!("  drops and breaks (bar): {}", marks.join(", "));
        }
    }
    if let Ok(file) = std::env::var("FADES_SECTIONS_DUMP") {
        std::fs::write(&file, dump).expect("the dump file is written");
    }
}
