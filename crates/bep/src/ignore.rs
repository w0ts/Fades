//! Minimal ignore patterns, one per line: `#` and `//` comments, `*` and `?`
//! wildcards (not across `/`), a leading `/` anchors at the folder root, a
//! trailing `/` matches directories only, a pattern without `/` matches a
//! name at any depth, `!` before a pattern re-includes. The first matching
//! line decides. Ignored paths are neither scanned, announced nor fetched.

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    parts: Vec<String>,
    anchored: bool,
    dir_only: bool,
    negate: bool,
}

impl Rule {
    /// An anchored rule without wildcards that matches files and folders:
    /// it matches exactly its own path, so it is looked up, not scanned.
    fn literal(&self) -> Option<String> {
        (self.anchored && !self.dir_only && self.parts.iter().all(|p| !p.contains(['*', '?'])))
            .then(|| self.parts.join("/"))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ignore {
    rules: Vec<Rule>,
    /// The literal rules by path, with the first one's place in `rules`.
    literal: std::collections::HashMap<String, usize>,
    /// The places of the other rules, in order.
    scanned: Vec<usize>,
}

fn glob(pattern: &[char], text: &[char]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some(('*', rest)) => (0..=text.len())
            .take_while(|&n| n == 0 || text[n - 1] != '/')
            .any(|n| glob(rest, &text[n..])),
        Some(('?', rest)) => text.first().is_some_and(|c| *c != '/') && glob(rest, &text[1..]),
        Some((c, rest)) => text.first() == Some(c) && glob(rest, &text[1..]),
    }
}

impl Ignore {
    pub fn parse(lines: &[String]) -> Self {
        let mut rules = Vec::new();
        for raw in lines {
            let mut line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            let negate = line.starts_with('!');
            if negate {
                line = &line[1..];
            }
            let dir_only = line.ends_with('/');
            let line = line.trim_end_matches('/');
            let anchored = line.starts_with('/') || line.contains('/');
            let line = line.trim_start_matches('/');
            if line.is_empty() {
                continue;
            }
            rules.push(Rule {
                parts: line.split('/').map(str::to_string).collect(),
                anchored,
                dir_only,
                negate,
            });
        }
        let mut literal = std::collections::HashMap::new();
        let mut scanned = Vec::new();
        for (i, rule) in rules.iter().enumerate() {
            match rule.literal() {
                Some(path) => {
                    literal.entry(path).or_insert(i);
                }
                None => scanned.push(i),
            }
        }
        Self {
            rules,
            literal,
            scanned,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    fn rule_matches(rule: &Rule, path: &[&str], is_dir: bool) -> bool {
        // A rule that names a directory also covers everything below it.
        let last = path.len();
        for end in 1..=last {
            let whole = end == last;
            if rule.dir_only && whole && !is_dir {
                continue;
            }
            let prefix = &path[..end];
            let hit = if rule.anchored {
                prefix.len() == rule.parts.len()
                    && prefix.iter().zip(&rule.parts).all(|(p, r)| {
                        glob(
                            &r.chars().collect::<Vec<_>>(),
                            &p.chars().collect::<Vec<_>>(),
                        )
                    })
            } else {
                let name: Vec<char> = prefix[end - 1].chars().collect();
                glob(&rule.parts[0].chars().collect::<Vec<_>>(), &name)
            };
            if hit {
                return true;
            }
        }
        false
    }

    /// Whether `name` (NFC, `/` separated) is ignored.
    pub fn is_ignored(&self, name: &str, is_dir: bool) -> bool {
        let path: Vec<&str> = name.split('/').collect();
        // The first literal rule that matches a prefix of the path...
        let looked_up = (1..=path.len())
            .filter_map(|end| self.literal.get(&path[..end].join("/")).copied())
            .min();
        // ...against the first other rule that matches; the earlier decides.
        let before = looked_up.unwrap_or(self.rules.len());
        let scanned = self
            .scanned
            .iter()
            .copied()
            .take_while(|i| *i < before)
            .find(|i| Self::rule_matches(&self.rules[*i], &path, is_dir));
        scanned.or(looked_up).is_some_and(|i| !self.rules[i].negate)
    }
}

/// Patterns that let through only `names` (files, `/` separated, NFC) and
/// the folders that hold them; everything else is ignored. Each name is
/// matched exactly (a `*` or `?` in a name still acts as a wildcard, so
/// such a name may let a similar one through).
pub fn allow_only<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    use unicode_normalization::UnicodeNormalization as _;
    let nfc: Vec<String> = names
        .into_iter()
        .map(|n| n.trim_matches('/').nfc().collect())
        .collect();
    let mut files: Vec<&str> = nfc
        .iter()
        .map(String::as_str)
        .filter(|n| !n.is_empty())
        .collect();
    files.sort_unstable();
    files.dedup();
    let mut dirs: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for f in &files {
        let mut at = *f;
        while let Some((dir, _)) = at.rsplit_once('/') {
            dirs.insert(dir);
            at = dir;
        }
    }
    let mut out: Vec<String> = files.iter().map(|f| format!("!/{f}")).collect();
    // Deepest first: each folder lets through only what was named in it.
    let mut by_depth: Vec<&str> = dirs.into_iter().collect();
    by_depth.sort_by_key(|d| std::cmp::Reverse(d.matches('/').count()));
    for dir in by_depth {
        out.push(format!("/{dir}/*"));
        out.push(format!("!/{dir}"));
    }
    out.push("*".to_owned());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ign(lines: &[&str]) -> Ignore {
        Ignore::parse(&lines.iter().map(ToString::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn names_wildcards_and_anchors() {
        let i = ign(&["# comment", "*.tmp", "/root-only.txt", "cache/", "a?c.txt"]);
        assert!(i.is_ignored("x.tmp", false));
        assert!(i.is_ignored("deep/dir/x.tmp", false));
        assert!(i.is_ignored("root-only.txt", false));
        assert!(!i.is_ignored("sub/root-only.txt", false));
        assert!(i.is_ignored("cache", true));
        assert!(!i.is_ignored("cache", false), "a file named cache");
        assert!(
            i.is_ignored("cache/inner/file", false),
            "below an ignored dir"
        );
        assert!(i.is_ignored("abc.txt", false));
        assert!(!i.is_ignored("ac.txt", false));
        assert!(!i.is_ignored("keep.txt", false));
    }

    #[test]
    fn the_first_match_decides_and_bang_reincludes() {
        let i = ign(&["!keep.tmp", "*.tmp"]);
        assert!(!i.is_ignored("keep.tmp", false));
        assert!(i.is_ignored("other.tmp", false));
        assert!(ign(&[]).is_empty());
    }

    #[test]
    fn allow_only_lets_through_the_named_files_and_their_folders_alone() {
        let lines = allow_only(["a.mp3", "x/y/b.mp3", "x/c.mp3", "a.mp3"]);
        let i = Ignore::parse(&lines);
        for (path, dir) in [
            ("a.mp3", false),
            ("x", true),
            ("x/y", true),
            ("x/y/b.mp3", false),
            ("x/c.mp3", false),
        ] {
            assert!(!i.is_ignored(path, dir), "{path}");
        }
        for (path, dir) in [
            ("b.mp3", false),
            ("x/d.mp3", false),
            ("x/y/e.mp3", false),
            ("x/z", true),
            ("other", true),
        ] {
            assert!(i.is_ignored(path, dir), "{path}");
        }
    }

    #[test]
    fn a_literal_rule_and_a_wildcard_keep_their_order() {
        let i = ign(&["/a/b.txt", "!*.txt", "!/c.txt", "*"]);
        assert!(i.is_ignored("a/b.txt", false), "the literal comes first");
        assert!(!i.is_ignored("c.txt", false));
        assert!(!i.is_ignored("d/e.txt", false), "the wildcard comes first");
        assert!(i.is_ignored("d/e.mp3", false));
        let j = ign(&["!/a", "*"]);
        assert!(!j.is_ignored("a/anything", false), "a folder covers below");
    }

    #[test]
    fn a_star_does_not_cross_a_slash() {
        let i = ign(&["a/*.txt"]);
        assert!(i.is_ignored("a/b.txt", false));
        assert!(!i.is_ignored("a/b/c.txt", false));
    }
}
