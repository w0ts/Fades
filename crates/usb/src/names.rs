//! Names on the key: plain ASCII (letters, digits, space and
//! `- _ . ( ) &`), at most [`MAX_NAME`] characters a name and [`MAX_PATH`] a path. A player
//! shows them only in its folder view; the database carries the real titles.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

/// Where audio lands on the key.
pub const AUDIO_DIRNAME: &str = "Contents";
pub const MAX_NAME: usize = 20;
pub const MAX_PATH: usize = 100;
pub const UNKNOWN_ARTIST: &str = "Unknown Artist";
pub const UNKNOWN_ALBUM: &str = "Unknown Album";

/// Letters that decompose to nothing useful but have an ASCII form.
fn fold_char(c: char) -> Option<&'static str> {
    Some(match c {
        'ß' => "ss",
        'æ' => "ae",
        'Æ' => "AE",
        'ø' => "o",
        'Ø' => "O",
        'œ' => "oe",
        'Œ' => "OE",
        'þ' => "th",
        'Þ' => "Th",
        'ł' => "l",
        'Ł' => "L",
        'ð' | 'đ' => "d",
        'Ð' | 'Đ' => "D",
        'ı' => "i",
        'ħ' => "h",
        'Ħ' => "H",
        _ => return None,
    })
}

/// `text` with Latin accents folded away: `Kölsch` → `Kolsch`.
pub fn fold_ascii(text: &str) -> String {
    let mut translated = String::with_capacity(text.len());
    for c in text.chars() {
        match fold_char(c) {
            Some(s) => translated.push_str(s),
            None => translated.push(c),
        }
    }
    let stripped: String = translated
        .nfkd()
        .filter(|&c| canonical_combining_class(c) == 0)
        .collect();
    stripped.nfc().collect()
}

fn allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '(' | ')' | '&' | '-')
}

fn has_alnum(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_alphanumeric())
}

/// Python's `str.strip()`: whitespace off both ends.
fn strip_ws(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// `text` reduced to the characters allowed on the key.
fn plain(text: &str) -> String {
    let mut cleaned = String::new();
    let mut last: Option<char> = None;
    for c in fold_ascii(text).chars() {
        let c = if allowed(c) { c } else { '_' };
        if (c == '_' || c == ' ') && last == Some(c) {
            continue;
        }
        cleaned.push(c);
        last = Some(c);
    }
    strip_ws(&cleaned)
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
        .to_owned()
}

fn is_illegal(c: char) -> bool {
    matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || (c as u32) < 0x20
}

/// A file name for the key: plain ASCII, at most [`MAX_NAME`] long.
pub fn sanitise(name: &str) -> String {
    let (mut stem, mut ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s, e),
        None => (name, ""),
    };
    let ext_len = ext.chars().count();
    if !name.contains('.') || ext_len == 0 || ext_len > 5 || !ext.chars().all(char::is_alphanumeric)
    {
        stem = name;
        ext = "";
    }
    let mut stem = plain(stem);
    let ext = plain(ext).to_lowercase();
    if !has_alnum(&stem) {
        stem = "track".into();
    }
    let tail = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    if stem.chars().count() + tail.chars().count() > MAX_NAME {
        fit_name(&stem, &tail)
    } else {
        stem + &tail
    }
}

/// The name an older build gave a file: accents kept, only FAT-illegal characters replaced.
pub fn sanitise_unfolded(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| if is_illegal(c) { '_' } else { c })
        .collect();
    let out = strip_ws(&replaced).trim_end_matches(['.', ' ']);
    if out.is_empty() {
        "track".into()
    } else {
        out.to_owned()
    }
}

/// `stem` cut so that `stem` + `tail` fits [`MAX_NAME`].
pub fn fit_name(stem: &str, tail: &str) -> String {
    let room = MAX_NAME.saturating_sub(tail.chars().count()).max(1);
    let cut: String = stem.chars().take(room).collect();
    format!("{}{tail}", cut.trim_end_matches(['.', ' ']))
}

/// A folder name for the key, or `fallback` when nothing usable is left.
pub fn folder_name(raw: &str, fallback: &str) -> String {
    let cut: String = plain(raw).chars().take(MAX_NAME).collect();
    let cleaned = cut.trim_end_matches(['.', ' ', '_']);
    if has_alnum(cleaned) {
        cleaned.to_owned()
    } else {
        fallback.to_owned()
    }
}

/// Whether `device_path` already obeys the key's naming rules.
pub fn conforms(device_path: &str) -> bool {
    let parts: Vec<&str> = device_path.split('/').filter(|p| !p.is_empty()).collect();
    if device_path.chars().count() > MAX_PATH || parts.first() != Some(&AUDIO_DIRNAME) {
        return false;
    }
    let rest = if parts.len() > 1 {
        &parts[1..]
    } else {
        &[""][..]
    };
    let (name, folders) = rest.split_last().unwrap_or((&"", &[]));
    !name.is_empty() && sanitise(name) == *name && folders.iter().all(|f| folder_name(f, "") == *f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain_short_ascii() {
        assert_eq!(fold_ascii("Kölsch Ærø ß"), "Kolsch AEro ss");
        assert_eq!(sanitise("Kölsch - Grüv #4.mp3"), "Kolsch - Gruv _4.mp3");
        assert_eq!(
            sanitise("A very long name indeed here.flac"),
            "A very long nam.flac"
        );
        assert_eq!(sanitise("東京.mp3"), "track.mp3");
        assert_eq!(sanitise("..hidden  name.MP3"), "hidden name.mp3");
        assert_eq!(
            sanitise("no extension at all at all"),
            "no extension at all"
        );
        assert_eq!(sanitise("v1.0 final"), "v1.0 final");
        assert_eq!(sanitise_unfolded("a:b?.mp3"), "a_b_.mp3");
        assert_eq!(
            fit_name("Some stem here and more", " (2).mp3"),
            "Some stem he (2).mp3"
        );
    }

    #[test]
    fn folders_and_paths() {
        assert_eq!(
            folder_name("Vol. 2 of the Greatest Hits", "x"),
            "Vol. 2 of the Greate"
        );
        assert_eq!(folder_name("???", UNKNOWN_ALBUM), UNKNOWN_ALBUM);
        assert!(conforms("/Contents/Artist/Album/a.mp3"));
        assert!(!conforms("/Contents/Artist/Album/Kölsch.mp3"));
        assert!(!conforms("/Other/a.mp3"));
        assert!(!conforms("/Contents"));
        assert!(!conforms(&format!("/Contents/{}/a.mp3", "a/".repeat(50))));
    }
}
