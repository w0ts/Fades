use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::carry_over::{CarryOver, carry_over};

const APP: &str = "Fades";

/// The app's earlier name: its data folder is carried over on the first
/// start under the current name.
const EARLIER_APP: &str = "Backspn";

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// The folder this run uses when it is not the usual one: set once by
/// [`carry_over_earlier`].
static IN_USE: OnceLock<PathBuf> = OnceLock::new();

/// The folder of the app's data (settings, library, mappings, kits, models,
/// logs, stem cache).
pub fn data() -> PathBuf {
    IN_USE
        .get()
        .cloned()
        .unwrap_or_else(|| data_base_here().join(APP))
}

/// Copies the data folder of the app's earlier name to the current one when
/// that is missing (the first start after the rename). Called once, by the
/// app's start, before anything reads the folder; tests and tools never
/// trigger it. When the copy fails, this run keeps the earlier folder.
///
/// A run with its own settings file (`FADES_SETTINGS`: snapshots, trials on
/// copies) carries nothing over, so it never takes the copy in the User's
/// stead.
pub fn carry_over_earlier() -> CarryOver {
    if fades_formats::env::var_os("FADES_SETTINGS").is_some() {
        return CarryOver::Nothing;
    }
    let base = data_base_here();
    let (used, done) = carry_over(&base.join(EARLIER_APP), &base.join(APP));
    // Only the app's start calls it, once per run.
    let _ = IN_USE.set(used);
    done
}

fn data_base_here() -> PathBuf {
    data_base(System::current(), &home(), &|name| std::env::var_os(name))
}

pub fn user_music() -> PathBuf {
    home().join("Music")
}

/// The default folder for recordings, samples and stems. Folders chosen
/// before (saved in the settings) stay where they are.
pub fn music() -> PathBuf {
    user_music().join(APP)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum System {
    Mac,
    Windows,
    Other,
}

impl System {
    fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Other
        }
    }
}

/// Where each system keeps applications' data folders.
fn data_base(system: System, home: &Path, var: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    let absolute = |name: &str| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
    match system {
        System::Mac => home.join("Library/Application Support"),
        System::Windows => absolute("APPDATA").unwrap_or_else(|| home.join("AppData/Roaming")),
        System::Other => absolute("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn data_goes_where_each_system_keeps_it() {
        let home = std::env::temp_dir().join("u");
        let appdata = std::env::temp_dir().join("Roaming");
        let xdg = std::env::temp_dir().join("xdg");
        let set = vars(&[
            ("APPDATA", appdata.to_str().unwrap()),
            ("XDG_DATA_HOME", xdg.to_str().unwrap()),
        ]);
        assert_eq!(
            data_base(System::Mac, &home, &set).join(APP),
            home.join("Library/Application Support/Fades")
        );
        assert_eq!(
            data_base(System::Windows, &home, &set).join(APP),
            appdata.join("Fades")
        );
        assert_eq!(
            data_base(System::Other, &home, &set).join(APP),
            xdg.join("Fades")
        );
    }

    #[test]
    fn without_the_variables_data_is_under_home() {
        let home = std::env::temp_dir().join("u");
        let none = vars(&[("XDG_DATA_HOME", ""), ("APPDATA", "relative")]);
        assert_eq!(
            data_base(System::Windows, &home, &none).join(APP),
            home.join("AppData/Roaming/Fades")
        );
        assert_eq!(
            data_base(System::Other, &home, &none).join(APP),
            home.join(".local/share/Fades")
        );
    }

    #[test]
    fn the_earlier_folder_sits_beside_the_current_one() {
        let home = std::env::temp_dir().join("u");
        let base = data_base(System::Mac, &home, &vars(&[]));
        assert_eq!(
            base.join(EARLIER_APP),
            home.join("Library/Application Support/Backspn")
        );
    }
}
