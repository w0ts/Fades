//! The environment variables the app, its tests and its tools read. Each is
//! named `FADES_<name>`; the same variable under the app's earlier prefix,
//! `BACKSPN_<name>`, is read when the new one is not set, so scripts and
//! shells set up before the rename keep working.

use std::ffi::OsString;

/// The prefix of every variable's name.
pub const PREFIX: &str = "FADES_";

/// The prefix the same variables had before the rename.
const OLD_PREFIX: &str = "BACKSPN_";

/// The variable `name` (`FADES_…`), else its older name.
pub fn var_os(name: &str) -> Option<OsString> {
    lookup(name, &|key| std::env::var_os(key))
}

/// The variable `name` (`FADES_…`) as text, else its older name; `None`
/// when neither is set or the value is not Unicode.
pub fn var(name: &str) -> Option<String> {
    var_os(name)?.into_string().ok()
}

fn lookup(name: &str, get: &dyn Fn(&str) -> Option<OsString>) -> Option<OsString> {
    get(name).or_else(|| {
        let rest = name.strip_prefix(PREFIX)?;
        get(&format!("{OLD_PREFIX}{rest}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn the_new_name_is_read_first() {
        let both = set(&[("FADES_LIBRARY", "new"), ("BACKSPN_LIBRARY", "old")]);
        assert_eq!(lookup("FADES_LIBRARY", &both), Some("new".into()));
    }

    #[test]
    fn the_old_name_still_works_alone() {
        let old = set(&[("BACKSPN_SETTINGS", "old")]);
        assert_eq!(lookup("FADES_SETTINGS", &old), Some("old".into()));
        assert_eq!(lookup("FADES_LIBRARY", &old), None);
    }

    #[test]
    fn other_names_have_no_old_form() {
        let old = set(&[("BACKSPN_X", "old"), ("X", "plain")]);
        assert_eq!(lookup("X", &old), Some("plain".into()));
        assert_eq!(lookup("Y", &old), None);
    }
}
