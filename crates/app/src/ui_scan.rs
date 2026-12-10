//! The interface ratchet: a source scan that counts the ways views bypass the
//! toolkit and the theme, per file, and fails when any count rises above
//! `ui_scan_baseline.txt`. A count that falls prints a hint to tighten the
//! baseline. Refresh the file with `UI_SCAN_WRITE=1 cargo test -p fades-app ui_scan`
//! (it may only shrink; a rise needs a reason in the diff).
//!
//! Counted: code outside `toolkit/`, `theme.rs`, tests and this file; comment
//! lines and everything after a top-level `#[cfg(test)]` are skipped.
//! Raw text colours are guarded separately by the `ink` scan; two palettes
//! cannot return (`toolkit::Palette` derives from `Theme`, a unit test checks it).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const BASELINE: &str = include_str!("ui_scan_baseline.txt");

/// One family of bypass: a name and the needles that count as one hit each.
struct Family {
    name: &'static str,
    /// A needle ending in `#` must be followed by a digit (a literal).
    needles: &'static [&'static str],
    /// Paths (substring) where the family is legitimate (data-viz, hardware screens).
    allowed: &'static [&'static str],
}

const DATA_VIZ: &[&str] = &[
    "waveform",
    "spectro",
    "/screen",
    "screen.rs",
    "learn_mode",
    "platter",
    "camera_scan",
];

const FAMILIES: &[Family] = &[
    Family {
        name: "stock_button",
        needles: &["egui::Button::new(", "ui.button(", "small_button("],
        allowed: &[],
    },
    Family {
        name: "raw_slider",
        needles: &["egui::Slider::new(", " Slider::new("],
        allowed: &[],
    },
    Family {
        name: "raw_drag_value",
        needles: &["DragValue::new("],
        allowed: &[],
    },
    Family {
        name: "selectable_as_radio",
        needles: &["selectable_label(", "selectable_value("],
        allowed: &[],
    },
    Family {
        name: "raw_choice",
        needles: &["ComboBox::", "ui.checkbox(", "egui::Checkbox", "ui.radio("],
        allowed: &[],
    },
    Family {
        name: "space_literal",
        needles: &["add_space(#", ".spacing([#"],
        allowed: &[],
    },
    Family {
        name: "font_size_literal",
        needles: &[
            ".size(#",
            "FontId::proportional(#",
            "FontId::monospace(#",
            "sans(#",
            "digits(#",
        ],
        allowed: &[],
    },
    Family {
        name: "width_literal",
        needles: &["desired_width(#"],
        allowed: &[],
    },
    Family {
        name: "raw_window_area",
        needles: &["Window::new(", "Area::new("],
        allowed: &[],
    },
    Family {
        name: "literal_color",
        needles: &[
            "Color32::from_rgb",
            "Color32::from_gray",
            "Color32::from_black_alpha",
            "Color32::from_white_alpha",
            "Color32::BLACK",
            "Color32::WHITE",
            "Color32::RED",
            "Color32::GREEN",
            "Color32::BLUE",
            "Color32::YELLOW",
            "Color32::GRAY",
            "Color32::LIGHT_",
            "Color32::DARK_",
        ],
        allowed: DATA_VIZ,
    },
    Family {
        name: "weak_note",
        needles: &[".weak()"],
        allowed: &[],
    },
    Family {
        name: "ios_size_fork",
        needles: &["cfg!(target_os = \"ios\")"],
        allowed: &["density.rs", "stems.rs"],
    },
];

fn source_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "toolkit" && name != "tests" {
                source_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs")
            && !matches!(name.as_str(), "ui_scan.rs" | "theme.rs" | "tests.rs")
            && !name.ends_with("_tests.rs")
        {
            out.push(path);
        }
    }
}

/// Hits of one needle in one line; a `#` at the end asks for a digit next.
fn hits(line: &str, needle: &str) -> usize {
    let (head, digit) = needle
        .strip_suffix('#')
        .map_or((needle, false), |head| (head, true));
    line.match_indices(head)
        .filter(|(at, _)| {
            !digit
                || line[at + head.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit())
        })
        .count()
}

/// The lines of `text` before its inline test module (`#[cfg(test)]` over
/// `mod name {`); a `#[cfg(test)]` on another item only skips that line.
fn code_lines(text: &str) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    let end = lines
        .iter()
        .enumerate()
        .find(|(i, l)| {
            **l == "#[cfg(test)]"
                && lines.get(i + 1).is_some_and(|next| {
                    let next = next
                        .trim_start_matches("pub ")
                        .trim_start_matches("pub(crate) ");
                    next.starts_with("mod ") && next.ends_with('{')
                })
        })
        .map_or(lines.len(), |(i, _)| i);
    lines[..end].to_vec()
}

/// `family -> relative path -> count`, zero counts left out.
fn scan() -> BTreeMap<String, usize> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    source_files(&root, &mut files);
    let mut counts = BTreeMap::new();
    for path in files {
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for line in code_lines(&text) {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for family in FAMILIES {
                if family.allowed.iter().any(|a| rel.contains(a)) {
                    continue;
                }
                let n: usize = family.needles.iter().map(|n| hits(line, n)).sum();
                if n > 0 {
                    *counts.entry(format!("{}\t{rel}", family.name)).or_insert(0) += n;
                }
            }
        }
    }
    counts
}

fn parse_baseline(text: &str) -> BTreeMap<String, usize> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let (key, n) = l.rsplit_once('\t')?;
            Some((key.to_string(), n.parse().ok()?))
        })
        .collect()
}

fn render(counts: &BTreeMap<String, usize>) -> String {
    let mut out = String::from(
        "# ui_scan baseline: family<TAB>file<TAB>count. May only shrink; see ui_scan.rs.\n",
    );
    for (key, n) in counts {
        let _ = writeln!(out, "{key}\t{n}");
    }
    out
}

fn totals(counts: &BTreeMap<String, usize>) -> BTreeMap<&str, usize> {
    let mut by_family = BTreeMap::new();
    for (key, n) in counts {
        let family = key.split('\t').next().unwrap_or_default();
        *by_family.entry(family).or_insert(0) += n;
    }
    by_family
}

#[test]
fn ui_scan_counts_never_rise_above_the_baseline() {
    let now = scan();
    if std::env::var_os("UI_SCAN_WRITE").is_some() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui_scan_baseline.txt");
        std::fs::write(path, render(&now)).expect("write the baseline");
        return;
    }
    let base = parse_baseline(BASELINE);
    let mut rises = Vec::new();
    let mut falls = Vec::new();
    for (key, n) in &now {
        let before = base.get(key).copied().unwrap_or(0);
        if *n > before {
            rises.push(format!("{key}: {before} -> {n}"));
        }
    }
    for (key, before) in &base {
        let n = now.get(key).copied().unwrap_or(0);
        if n < *before {
            falls.push(format!("{key}: {before} -> {n}"));
        }
    }
    if !falls.is_empty() {
        println!(
            "ui_scan: {} counts fell, tighten the baseline with \
             `UI_SCAN_WRITE=1 cargo test -p fades-app ui_scan`:\n  {}",
            falls.len(),
            falls.join("\n  ")
        );
    }
    assert!(
        rises.is_empty(),
        "ui_scan: views bypass the toolkit or the theme more than the baseline allows \
         (use toolkit controls, theme colours, ui scales; see AGENTS.md):\n  {}",
        rises.join("\n  ")
    );
}

#[test]
fn ui_scan_baseline_names_only_known_families() {
    // A family cleaned down to zero has no line left; every line that is
    // there must belong to a family the scan still counts.
    let base = parse_baseline(BASELINE);
    assert!(!base.is_empty(), "the baseline is empty");
    for family in totals(&base).keys() {
        assert!(
            FAMILIES.iter().any(|f| f.name == *family),
            "baseline names an unknown family {family}"
        );
    }
}
