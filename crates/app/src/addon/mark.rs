//! The mark an add-on's file carries: its name, its version, the build of the app it was
//! made for and where its files for other builds are. It is read from the file's bytes, so a
//! file made for another build is never opened: opening a library already runs code of it.

use std::fmt;

/// How every mark starts.
const MAGIC: &[u8] = b"\x01fades add-on\x02";
/// The size of a mark, filled up with zeros.
pub const LEN: usize = 512;
const FIELDS: usize = 6;

/// What a mark says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub name: String,
    pub version: String,
    /// The build of the app it was made for.
    pub build: String,
    /// Where its files for other builds are, when it says so.
    pub origin: Option<Origin>,
}

/// The releases an add-on's files come from.
#[derive(Clone, PartialEq, Eq)]
pub struct Origin {
    /// `owner/name` on GitHub.
    pub repo: String,
    /// The start of its files' names.
    pub prefix: String,
    /// What reads a private repository; may be empty.
    pub token: String,
}

impl fmt::Debug for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Origin")
            .field("repo", &self.repo)
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

impl Origin {
    /// The one in a mark; `None` for one that could lead anywhere but to a repository's files.
    fn new(repo: String, prefix: String, token: String) -> Option<Self> {
        let plain = |text: &str| {
            !text.is_empty()
                && !text.starts_with('.')
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        };
        let (owner, name) = repo.split_once('/')?;
        (plain(owner) && plain(name) && plain(&prefix)).then_some(Self {
            repo,
            prefix,
            token,
        })
    }
}

/// The mark of an add-on, for a `static` of its library. Too long a text, or one with a line
/// break, does not compile there.
///
/// `origin`: the repository, the start of the files' names and the token of an [`Origin`];
/// all empty for none.
pub const fn mark(name: &str, version: &str, build: &str, origin: [&str; 3]) -> [u8; LEN] {
    let mut out = [0; LEN];
    let mut at = 0;
    while at < MAGIC.len() {
        out[at] = MAGIC[at];
        at += 1;
    }
    let fields = [
        name.as_bytes(),
        version.as_bytes(),
        build.as_bytes(),
        origin[0].as_bytes(),
        origin[1].as_bytes(),
        origin[2].as_bytes(),
    ];
    let mut field = 0;
    while field < FIELDS {
        let text = fields[field];
        let mut i = 0;
        while i < text.len() {
            assert!(text[i] >= b' ', "no control characters in a mark");
            out[at] = text[i];
            at += 1;
            i += 1;
        }
        out[at] = b'\n';
        at += 1;
        field += 1;
    }
    assert!(at < LEN, "a mark ends with a zero");
    out
}

/// The mark in a file's `bytes`; `None` for a file that is no add-on.
pub fn read(bytes: &[u8]) -> Option<Mark> {
    bytes
        .windows(MAGIC.len())
        .enumerate()
        .filter(|(_, window)| *window == MAGIC)
        .find_map(|(at, _)| fields(&bytes[at + MAGIC.len()..]))
}

/// The fields after a mark's start.
fn fields(rest: &[u8]) -> Option<Mark> {
    let rest = &rest[..rest.len().min(LEN - MAGIC.len())];
    let end = rest.iter().position(|&b| b == 0)?;
    let text = std::str::from_utf8(&rest[..end]).ok()?;
    let mut lines = text.strip_suffix('\n')?.split('\n').map(str::to_owned);
    let mark = Mark {
        name: lines.next()?,
        version: lines.next()?,
        build: lines.next()?,
        origin: Origin::new(lines.next()?, lines.next()?, lines.next()?),
    };
    let whole = lines.next().is_none()
        && ![&mark.name, &mark.version, &mark.build]
            .iter()
            .any(|t| t.is_empty() || t.chars().any(char::is_control));
    whole.then_some(mark)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRIAL: [u8; LEN] = mark(
        "Trial",
        "1.2.3",
        "0.4.0 abc 1.100.1",
        ["o/trial", "Trial", "secret"],
    );

    #[test]
    fn a_mark_is_found_anywhere_in_a_file() {
        let expected = Mark {
            name: "Trial".into(),
            version: "1.2.3".into(),
            build: "0.4.0 abc 1.100.1".into(),
            origin: Origin::new("o/trial".into(), "Trial".into(), "secret".into()),
        };
        assert!(expected.origin.is_some());
        let file = [&[7; 1000][..], &TRIAL, &[9; 1000]].concat();
        assert_eq!(read(&file), Some(expected.clone()));
        // The start of a mark on its own, as code that writes marks holds it, is none.
        let after_code = [MAGIC, &[200; 40], &TRIAL].concat();
        assert_eq!(read(&after_code), Some(expected));
    }

    #[test]
    fn an_origin_is_one_repositorys_files_and_its_token_is_never_shown() {
        let origin = |repo: &str, prefix: &str| {
            read(&mark("Trial", "1.2.3", "build", [repo, prefix, "secret"]))
                .unwrap()
                .origin
        };
        let good = origin("o/trial-files", "Trial").unwrap();
        assert_eq!(good.token, "secret");
        assert!(!format!("{good:?}").contains("secret"));
        for (repo, prefix) in [
            ("", ""),
            ("trial", "Trial"),
            ("o/trial/../../user", "Trial"),
            ("../user", "Trial"),
            ("o/trial?x", "Trial"),
            ("o/trial", "../Trial"),
            ("o/trial", "a/b"),
            ("o/trial", ""),
        ] {
            assert_eq!(origin(repo, prefix), None, "{repo} {prefix}");
        }
    }

    #[test]
    fn a_file_without_a_whole_mark_is_no_addon() {
        assert_eq!(read(b""), None);
        assert_eq!(read(&[0; 5000]), None);
        assert_eq!(read(MAGIC), None);
        assert_eq!(read(&TRIAL[..20]), None, "cut short");
        let two_fields = [MAGIC, b"Trial\n1.2.3\n\0"].concat();
        assert_eq!(read(&two_fields), None);
        let empty_name = [MAGIC, b"\n1.2.3\nbuild\n\n\n\n\0"].concat();
        assert_eq!(read(&empty_name), None);
        let seven_fields = [MAGIC, b"a\nb\nc\n\n\n\nd\n\0"].concat();
        assert_eq!(read(&seven_fields), None);
    }
}
