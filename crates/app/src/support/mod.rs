pub mod crash;
pub mod github;
pub mod log;
pub mod reset;
#[cfg(target_os = "macos")]
pub mod tool_stderr;
pub mod update;

use std::path::PathBuf;

/// The repository: releases (the update check and the models), issues.
pub const REPO: &str = "w0ts/Fades";

/// The release that holds the downloadable models, apart from the app's
/// own releases, so a new app release never has to carry them.
pub const MODELS_RELEASE: &str = "mod-0.0.1";

/// Where `file`, one of the models, is downloaded from.
pub fn model_download(file: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/{MODELS_RELEASE}/{file}")
}

/// The version the release build was given (`FADES_VERSION`, or the older
/// `BACKSPN_VERSION`), else the crate's.
pub fn version() -> &'static str {
    option_env!("FADES_VERSION")
        .or(option_env!("BACKSPN_VERSION"))
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// The app's website.
pub const WEBSITE: &str = "https://w0ts.github.io/Fades/";

/// The day the build was made (`YYYY-MM-DD`; see `build.rs`).
pub fn build_date() -> &'static str {
    env!("FADES_BUILD_DATE")
}

pub fn system() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

fn folder(name: &str) -> PathBuf {
    crate::prefs::settings_path().with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_come_from_their_own_release_which_the_update_check_skips() {
        assert_eq!(
            model_download("m.onnx"),
            "https://github.com/w0ts/Fades/releases/download/mod-0.0.1/m.onnx"
        );
        assert_eq!(update::Version::parse(MODELS_RELEASE), None);
    }
}
