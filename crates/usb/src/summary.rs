//! What to say once an export is done: how many tracks the key
//! holds, what this run added, updated, left alone or deleted, and anything that went wrong.

use crate::job::Outcome;

/// How many names a list runs to before it is cut short.
const NAMED: usize = 10;

/// `1234567` as "1,234,567".
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Bytes as gigabytes with two decimals.
pub fn gb(bytes: u64) -> String {
    format!("{:.2}", bytes as f64 / 1e9)
}

fn counts(outcome: &Outcome, deleted: usize) -> String {
    let Some(r) = &outcome.report else {
        return String::new();
    };
    let named: Vec<String> = [
        ("added", r.added),
        ("updated", r.replaced),
        ("unchanged", r.unchanged + r.kept),
        ("deleted", deleted),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .map(|(what, n)| format!("{what} {n}"))
    .collect();
    let Some((first, rest)) = named.split_first() else {
        return String::new();
    };
    let mut chars = first.chars();
    let head: String = chars.next().map_or_else(String::new, |c| {
        c.to_uppercase().collect::<String>() + chars.as_str()
    });
    if rest.is_empty() {
        format!("{head}.")
    } else {
        format!("{head}, {}.", rest.join(", "))
    }
}

fn no_waveform(names: &[String]) -> String {
    let n = names.len();
    let said = if n == 1 {
        "1 track has no waveform — its audio could not be read:".to_owned()
    } else {
        format!("{n} tracks have no waveform — their audio could not be read:")
    };
    let listed = names
        .iter()
        .take(NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    let more = if n > NAMED {
        format!("\n… and {} more", n - NAMED)
    } else {
        String::new()
    };
    format!("{said}\n{listed}{more}")
}

/// What the Engine library write did, in one line.
fn engine_line(c: &crate::engine::Counts) -> String {
    let mut parts = vec![
        format!("{} added", c.added),
        format!("{} updated", c.updated),
    ];
    if c.removed > 0 {
        parts.push(format!("{} removed", c.removed));
    }
    if c.kept > 0 {
        parts.push(format!("{} others kept", c.kept));
    }
    format!("Denon (Engine) library: {}.", parts.join(", "))
}

/// (status line, full text) for a finished export.
pub fn summarise(
    outcome: &Outcome,
    playlists: usize,
    dest_name: &str,
    skipped: usize,
) -> (String, String) {
    let on_key = outcome.report.as_ref().map_or(0, |r| r.on_key);
    let stopped = if outcome.stopped {
        " (stopped early)"
    } else {
        ""
    };
    let status = format!(
        "{dest_name}: {} tracks, {playlists} playlists.{stopped}",
        thousands(on_key)
    );
    let mut lines = vec![status.clone()];
    let said = counts(outcome, outcome.orphans_removed);
    if !said.is_empty() {
        lines.push(said);
    }
    if let Some(e) = &outcome.engine {
        lines.push(engine_line(e));
    }
    if outcome.orphans_found > 0 && outcome.orphans_removed == 0 {
        lines.push(format!(
            "{} files on the key are not in its database ({} GB).",
            outcome.orphans_found,
            gb(outcome.orphans_bytes)
        ));
    }
    if outcome.stopped {
        lines.push("Stopped early — run it again to add the rest.".into());
    }
    if let Some(r) = outcome.report.as_ref().filter(|r| !r.missing.is_empty()) {
        lines.push(format!("{} missing from disk.", r.missing.len()));
    }
    if skipped > 0 {
        lines.push(format!("{skipped} playlist entries skipped."));
    }
    if !outcome.no_waveform.is_empty() {
        lines.push(no_waveform(&outcome.no_waveform));
    }
    if let Some(r) = outcome.report.as_ref().filter(|r| !r.errors.is_empty()) {
        let n = r.errors.len();
        let s = if n == 1 { "" } else { "s" };
        let listed = r
            .errors
            .iter()
            .take(NAMED)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        lines.push(format!("{n} problem{s}:\n{listed}"));
    }
    (status, lines.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::DeviceReport;

    #[test]
    fn the_engine_library_gets_its_line() {
        let outcome = Outcome {
            engine: Some(crate::engine::Counts {
                added: 2,
                updated: 1,
                kept: 4,
                ..crate::engine::Counts::default()
            }),
            ..Outcome::default()
        };
        let (_, text) = summarise(&outcome, 0, "STICK", 0);
        assert!(
            text.contains("Denon (Engine) library: 2 added, 1 updated, 4 others kept."),
            "{text}"
        );
    }

    #[test]
    fn the_numbers_and_the_problems() {
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(12), "12");
        let outcome = Outcome {
            report: Some(DeviceReport {
                on_key: 1200,
                added: 3,
                unchanged: 1,
                kept: 1,
                missing: vec!["a".into()],
                errors: vec!["x: bad".into()],
                ..DeviceReport::default()
            }),
            orphans_found: 2,
            orphans_bytes: 1_500_000_000,
            no_waveform: vec!["n.mp3".into()],
            ..Outcome::default()
        };
        let (status, text) = summarise(&outcome, 4, "STICK", 2);
        assert_eq!(status, "STICK: 1,200 tracks, 4 playlists.");
        assert_eq!(
            text,
            "STICK: 1,200 tracks, 4 playlists.\n\nAdded 3, unchanged 2.\n\n2 files on the key are not in its database (1.50 GB).\n\n1 missing from disk.\n\n2 playlist entries skipped.\n\n1 track has no waveform — its audio could not be read:\nn.mp3\n\n1 problem:\nx: bad"
        );
    }
}
