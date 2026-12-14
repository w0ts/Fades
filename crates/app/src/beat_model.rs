//! The beat model: where it is published and kept. It is downloaded on its
//! first use, once the user agrees, checked by its SHA-256 as the other
//! models are ([`crate::model_bundle`]), and runs in the beat grid analysis
//! ([`crate::beat_grid_queue`]). `FADES_BEAT_MODEL` may name a model file to
//! use instead, to try the analysis before the model is published: it is
//! used only when its SHA-256 is the model's.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use fades_separate::beats::{MODEL_FILE, verify};

/// The variable naming a model file to use instead of the downloaded one.
pub const ENV: &str = "FADES_BEAT_MODEL";

/// Where the model is published.
pub fn url() -> String {
    crate::support::model_download(MODEL_FILE)
}

/// The model as a download: where it comes from, its hash and size, where
/// it is kept.
pub fn item() -> crate::model_bundle::Item {
    crate::model_bundle::Item::of(&fades_separate::beats::download(&url()), path())
}

/// Where the downloaded model is kept.
pub fn path() -> PathBuf {
    crate::prefs::settings_path()
        .with_file_name("models")
        .join(MODEL_FILE)
}

/// The model the analysis runs: the file `FADES_BEAT_MODEL` names when it
/// is the model, else the downloaded one when it is there.
pub fn usable() -> Option<PathBuf> {
    static FROM_ENV: OnceLock<Option<PathBuf>> = OnceLock::new();
    let from_env = FROM_ENV.get_or_init(|| {
        let named = std::env::var_os(ENV).map(PathBuf::from)?;
        let good = verify(&named);
        if !good {
            log::warn!("{ENV}: {} is not the beat model; not used", named.display());
        }
        good.then_some(named)
    });
    chosen(from_env.as_deref(), &path(), Path::is_file)
}

/// The model to run: `from_env` (already checked) first, else `downloaded`
/// when `exists`.
fn chosen(
    from_env: Option<&Path>,
    downloaded: &Path,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    from_env
        .map(Path::to_path_buf)
        .or_else(|| exists(downloaded).then(|| downloaded.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_comes_from_the_models_release_checked_by_its_hash() {
        let item = item();
        assert_eq!(
            item.url,
            format!(
                "https://github.com/w0ts/Fades/releases/download/{}/{MODEL_FILE}",
                crate::support::MODELS_RELEASE
            )
        );
        assert_eq!(item.sha256, fades_separate::beats::MODEL_SHA256);
        assert_eq!(item.size, fades_separate::beats::MODEL_SIZE);
        assert!(item.path.ends_with(MODEL_FILE));
    }

    #[test]
    fn a_model_named_by_the_variable_comes_before_the_downloaded_one() {
        let downloaded = Path::new("/models/beats.onnx");
        let named = Path::new("/tmp/beats.onnx");
        assert_eq!(
            chosen(Some(named), downloaded, |_| true).as_deref(),
            Some(named)
        );
        assert_eq!(
            chosen(None, downloaded, |_| true).as_deref(),
            Some(downloaded)
        );
        assert_eq!(chosen(None, downloaded, |_| false), None);
    }
}
