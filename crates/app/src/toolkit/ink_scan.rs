//! The guard that keeps the one text style one: a source scan that fails when
//! a raw colour literal (`Color32::WHITE`, `from_rgb(..)`, `from_gray(..)`...)
//! is handed to a call that colours text. Text takes its colour from
//! `toolkit::ink` (an `Ink`, or `readable_on` for a known fill); `theme.rs`,
//! `toolkit/ink.rs` and `toolkit/mod.rs` (the palette) define the colours and
//! are not scanned. The contrast audit (`contrast_audit.rs`) is the second
//! guard: it judges what is really painted.

use std::path::{Path, PathBuf};

/// Calls whose arguments colour text.
const SINKS: &[&str] = &[
    ".color(",
    ".text(",
    ".galley(",
    "layout_no_wrap(",
    "hud_job(",
    "paint_text(",
    "paint_picture(",
];

/// What makes a colour a literal.
const LITERALS: &[&str] = &[
    "Color32::BLACK",
    "Color32::WHITE",
    "Color32::RED",
    "Color32::GREEN",
    "Color32::BLUE",
    "Color32::YELLOW",
    "Color32::GRAY",
    "Color32::DARK_",
    "Color32::LIGHT_",
    "Color32::from_rgb",
    "Color32::from_rgba",
    "Color32::from_gray",
    "Color32::from_black_alpha",
    "Color32::from_white_alpha",
    "Color32::from_hex",
];

/// Files not scanned, each with its reason.
const SKIPPED_FILES: &[(&str, &str)] = &[
    ("theme.rs", "defines the theme colours"),
    ("toolkit/ink.rs", "defines the inks"),
    ("toolkit/mod.rs", "defines the palette"),
    ("toolkit/ink_scan.rs", "this scan"),
    ("contrast_audit.rs", "the audit's own self test"),
    (
        "screen",
        "the controller's pixel screens (screen.rs, screen/): drawn into their own canvas, not egui text",
    ),
    ("waveform", "graphics: waveforms, spectrograms, swatches"),
];

/// A call allowed to carry a literal: the file, a piece of the call and why.
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "widgets.rs",
        "hud_job(\"sync\"",
        "measures a width: the colour is never painted",
    ),
    (
        "toolkit/tabs.rs",
        "hud_job(\"Lookups\"",
        "measures a width: the colour is never painted",
    ),
    (
        "deck_view/dvs_rows.rs",
        "layout_no_wrap(tr(l)",
        "measures a width: the colour is never painted",
    ),
    (
        "toolkit/picture.rs",
        "paint_picture(",
        "an image is tinted white: not text",
    ),
    (
        "toolkit/button/pad_icons.rs",
        "paint(ui.painter(), c, Color32::WHITE)",
        "an icon drawn white in a test sheet, not text",
    ),
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("source dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The text between the parenthesis opened just before `from` and its match.
fn arguments(source: &str, from: usize) -> &str {
    let mut depth = 1;
    for (i, c) in source[from..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &source[from..from + i];
                }
            }
            _ => {}
        }
    }
    &source[from..]
}

/// The calls in `source` that colour text with a raw literal.
fn offenders(file: &str, source: &str) -> Vec<String> {
    // Tests come last in a file and may use any colour.
    let source = source.split("#[cfg(test)]").next().unwrap_or(source);
    let mut found = Vec::new();
    for sink in SINKS {
        for (at, _) in source.match_indices(sink) {
            let args = arguments(source, at + sink.len());
            if !LITERALS.iter().any(|l| args.contains(l)) {
                continue;
            }
            let call = format!("{sink}{args}");
            if ALLOWED
                .iter()
                .any(|(f, piece, _)| *f == file && call.contains(piece))
            {
                continue;
            }
            let line = source[..at].matches('\n').count() + 1;
            found.push(format!("{file}:{line}: {}", call.replace('\n', " ")));
        }
    }
    // A text colour bound to a name: `let ink = ..`, `const GREY_TEXT: Color32 = ..`.
    for (n, line) in source.lines().enumerate() {
        let binds_text = line.trim_start().starts_with("let ink")
            || line.trim_start().starts_with("let fg")
            || (line.contains("const ") && (line.contains("_TEXT:") || line.contains("_INK:")));
        if binds_text && LITERALS.iter().any(|l| line.contains(l)) {
            found.push(format!("{file}:{}: {}", n + 1, line.trim()));
        }
    }
    found
}

#[test]
fn no_text_is_coloured_with_a_raw_colour_literal() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    let mut found = Vec::new();
    for path in files {
        let rel = path.strip_prefix(&root).expect("under src");
        let rel = rel.to_string_lossy().replace('\\', "/");
        if rel.contains("/tests/")
            || rel.ends_with("tests.rs")
            || rel.contains("_tests")
            || SKIPPED_FILES.iter().any(|(f, _)| rel.starts_with(f))
        {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("source");
        found.extend(offenders(&rel, &source));
    }
    assert!(
        found.is_empty(),
        "text coloured with a raw literal: use a `toolkit::ink::Ink` (or `readable_on` on a known fill):\n  {}",
        found.join("\n  ")
    );
}

#[test]
fn the_scan_finds_a_literal_and_lets_an_ink_pass() {
    let bad = "fn f(ui: &mut Ui) { ui.label(RichText::new(\"x\").color(Color32::BLACK)); }";
    assert_eq!(offenders("x.rs", bad).len(), 1);
    let good = "fn f(ui: &mut Ui) { ui.label(RichText::new(\"x\").color(Ink::Dim.color())); }";
    assert_eq!(offenders("x.rs", good), Vec::<String>::new());
    let painter = "p.text(pos, A, \"x\", font, Color32::from_gray(10));";
    assert_eq!(offenders("x.rs", painter).len(), 1);
}
