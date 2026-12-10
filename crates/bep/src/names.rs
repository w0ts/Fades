//! Names that come from the other side are hostile until checked. A name is a
//! relative path inside the folder, UTF-8 in NFC form, with `/` between
//! components. Anything else is refused, never repaired.

use std::path::{Component, Path, PathBuf};

use unicode_normalization::is_nfc;

const MAX_NAME_BYTES: usize = 4096;
const MAX_COMPONENT_BYTES: usize = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    #[error("empty name")]
    Empty,
    #[error("name too long")]
    TooLong,
    #[error("absolute name")]
    Absolute,
    #[error("name with a `.` or `..` part")]
    Dots,
    #[error("name with an empty part")]
    EmptyPart,
    #[error("name with a backslash")]
    Backslash,
    #[error("name with a control character")]
    Control,
    #[error("name with a drive or stream colon")]
    Colon,
    #[error("name not in NFC form")]
    NotNfc,
    #[error("name of a temporary or bookkeeping file")]
    Reserved,
}

/// True for the names the sync program (or this crate) keeps for itself:
/// they are never announced, never written.
pub fn is_reserved_component(part: &str) -> bool {
    part == ".stfolder"
        || part == ".stignore"
        || part == ".stversions"
        || part.starts_with(".syncthing.")
        || part.starts_with("~syncthing~")
        || has_part_suffix(part)
}

fn has_part_suffix(part: &str) -> bool {
    part.len() >= 5 && part.as_bytes()[part.len() - 5..].eq_ignore_ascii_case(b".part")
}

/// Accepts a name for a file or a directory in a folder. Reserved
/// bookkeeping names are refused too.
pub fn check(name: &str) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.len() > MAX_NAME_BYTES {
        return Err(NameError::TooLong);
    }
    if name.starts_with('/') {
        return Err(NameError::Absolute);
    }
    if name.contains('\\') {
        return Err(NameError::Backslash);
    }
    if name
        .chars()
        .any(|c| c.is_control() || c == '\u{2028}' || c == '\u{2029}')
    {
        return Err(NameError::Control);
    }
    if !is_nfc(name) {
        return Err(NameError::NotNfc);
    }
    for (n, part) in name.split('/').enumerate() {
        if part.is_empty() {
            return Err(NameError::EmptyPart);
        }
        if part == "." || part == ".." {
            return Err(NameError::Dots);
        }
        if part.len() > MAX_COMPONENT_BYTES {
            return Err(NameError::TooLong);
        }
        let drive = n == 0
            && part.len() >= 2
            && part.as_bytes()[0].is_ascii_alphabetic()
            && part.as_bytes()[1] == b':';
        if drive || (cfg!(windows) && part.contains(':')) {
            return Err(NameError::Colon);
        }
        if is_reserved_component(part) {
            return Err(NameError::Reserved);
        }
    }
    Ok(())
}

/// The path of a checked name below `root`. Callers check the name first;
/// this refuses anything that is not a plain relative path as well.
pub fn join(root: &Path, name: &str) -> Option<PathBuf> {
    check(name).ok()?;
    let mut path = root.to_path_buf();
    for part in name.split('/') {
        let component = Path::new(part);
        let mut parts = component.components();
        match (parts.next(), parts.next()) {
            (Some(Component::Normal(p)), None) => path.push(p),
            _ => return None,
        }
    }
    Some(path)
}

/// The names of a name's parent directories, outermost first
/// (`a/b/c` gives `a`, `a/b`).
pub fn parents(name: &str) -> Vec<&str> {
    name.match_indices('/').map(|(i, _)| &name[..i]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_pass() {
        for ok in [
            "a",
            "dir/file.txt",
            "Ünï/cödé",
            "a b/c d",
            "x.tmp",
            "a..b",
            ".hidden",
            "日本語/ファイル",
        ] {
            assert_eq!(check(ok), Ok(()), "{ok}");
        }
    }

    #[test]
    fn hostile_names_are_refused() {
        let cases: &[(&str, NameError)] = &[
            ("", NameError::Empty),
            ("/etc/passwd", NameError::Absolute),
            ("../x", NameError::Dots),
            ("a/../x", NameError::Dots),
            ("a/./x", NameError::Dots),
            (".", NameError::Dots),
            ("a//b", NameError::EmptyPart),
            ("a/", NameError::EmptyPart),
            ("a\\b", NameError::Backslash),
            ("..\\x", NameError::Backslash),
            ("a\0b", NameError::Control),
            ("a\nb", NameError::Control),
            ("a\u{7f}", NameError::Control),
            ("C:/x", NameError::Colon),
            ("e\u{301}", NameError::NotNfc),
            (".stfolder/x", NameError::Reserved),
            ("a/.stversions/b", NameError::Reserved),
            ("file.part", NameError::Reserved),
            ("file.PART", NameError::Reserved),
            (".syncthing.x.tmp", NameError::Reserved),
        ];
        for (name, want) in cases {
            assert_eq!(check(name), Err(*want), "{name:?}");
        }
        assert_eq!(check(&"a".repeat(5000)), Err(NameError::TooLong));
        assert_eq!(check(&"a".repeat(256)), Err(NameError::TooLong));
    }

    #[test]
    fn join_stays_inside_the_root() {
        let root = Path::new("/data/root");
        assert_eq!(
            join(root, "a/b.txt"),
            Some(PathBuf::from("/data/root/a/b.txt"))
        );
        for bad in ["../a", "/a", "a/../../b", "a\\..\\b", ""] {
            assert_eq!(join(root, bad), None, "{bad}");
        }
    }

    #[test]
    fn parents_list_outermost_first() {
        assert_eq!(parents("a/b/c"), vec!["a", "a/b"]);
        assert_eq!(parents("a"), Vec::<&str>::new());
    }

    /// Random names never panic, and an accepted name is always a plain
    /// relative path: no `..`, no root, no backslash.
    #[test]
    fn random_names_never_escape() {
        let pieces = [
            "a", "..", ".", "/", "\\", "é", "e\u{301}", ":", "C", "\0", " ", ".part", "b/",
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let root = Path::new("/r");
        for _ in 0..20_000 {
            let mut name = String::new();
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut bits = seed;
            for _ in 0..(bits % 7) {
                bits = bits.rotate_left(9) ^ (seed >> 3);
                name.push_str(pieces[(bits % pieces.len() as u64) as usize]);
            }
            if check(&name).is_ok() {
                let path = join(root, &name).expect("a checked name joins");
                assert!(path.starts_with(root));
                assert!(
                    path.components()
                        .all(|c| !matches!(c, Component::ParentDir))
                );
                assert!(!name.contains('\\') && !name.starts_with('/'));
            }
        }
    }
}
