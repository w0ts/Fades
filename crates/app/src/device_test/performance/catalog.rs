//! The models of the setup on this device: where each file is, how big it
//! is, whether it is installed, and the fetcher that downloads the ones that
//! are hosted. A download is verified by its SHA-256 and goes nowhere until
//! the person taps Download.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use fades_separate::Quality;

use super::fetch::Fetcher;
use super::flow::{Fetch, Model, ModelRow, Size};
use crate::prefs::stem_model_path;

const MB: u64 = 1_000_000;

/// The compiled Core ML model, zipped, in the models release.
pub const COREML_ZIP: &str = "htdemucs_core_171990.mlmodelc.zip";
/// Its size and SHA-256: the zip is hashed before it is unpacked.
pub const COREML_ZIP_BYTES: u64 = 78_569_062;
pub const COREML_ZIP_SHA256: &str =
    "bde15cf805c4b624e74956d2f0a8f7b1545491256a667250e7a95989ad38e1f4";

/// The quality a stem model row stands for.
pub fn quality_of(size: Size) -> Quality {
    match size {
        Size::Fast => Quality::Short,
        Size::Best => Quality::Long,
    }
}

/// The ONNX file of a stem model.
pub fn stem_path(size: Size) -> PathBuf {
    stem_model_path().with_file_name(quality_of(size).model_file())
}

/// The compiled Core ML model, where it is looked for.
pub fn coreml_path() -> PathBuf {
    fades_separate::coreml::compiled_path(&stem_model_path())
}

/// The bytes in a folder, files only, down to any depth.
fn folder_bytes(path: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => folder_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

fn megabytes(bytes: u64) -> u32 {
    u32::try_from(bytes.div_ceil(MB)).unwrap_or(u32::MAX)
}

/// Whether a model is on the device. Hosted files are verified when they
/// arrive; a file that is there is taken as it is, as everywhere else.
pub fn installed(model: Model) -> bool {
    match model {
        Model::StemFast => stem_path(Size::Fast).is_file(),
        Model::StemBest => stem_path(Size::Best).is_file(),
        Model::CoreMl => coreml_path().is_dir(),
        Model::Beat => crate::beat_model::usable().is_some(),
        Model::Sound => crate::sound_model::installed(),
    }
}

/// Whether Core ML exists on this system at all.
pub const fn coreml_system() -> bool {
    cfg!(any(target_os = "macos", target_os = "ios"))
}

/// The line of one model.
pub fn row(model: Model) -> ModelRow {
    let (size, hosted) = match model {
        Model::StemFast => (Some(megabytes(Quality::Short.model_size())), true),
        Model::StemBest => (Some(megabytes(Quality::Long.model_size())), true),
        // Hosted as a zip; what is on disk afterwards is the folder.
        Model::CoreMl => (
            Some(megabytes(if installed(model) {
                folder_bytes(&coreml_path())
            } else {
                COREML_ZIP_BYTES
            })),
            true,
        ),
        Model::Beat => (Some(megabytes(crate::beat_model::item().size)), true),
        Model::Sound => (
            Some(megabytes(crate::model_bundle::sound_item().size)),
            true,
        ),
    };
    let fetch = if installed(model) {
        Fetch::Installed
    } else if hosted {
        Fetch::Missing
    } else {
        Fetch::Unavailable
    };
    ModelRow {
        model,
        size_mb: size,
        fetch,
    }
}

/// The models this system lists: Core ML only where it exists.
pub fn rows() -> Vec<ModelRow> {
    Model::ALL
        .into_iter()
        .filter(|m| *m != Model::CoreMl || coreml_system())
        .map(row)
        .collect()
}

/// The models the setup offers: those of the test, the beat model and the
/// similarity model.
pub fn setup_rows() -> Vec<ModelRow> {
    let own = [Model::Beat, Model::Sound].map(row);
    rows().into_iter().chain(own).collect()
}

/// The real downloads: the stem models and the beat model, each from the
/// models release, verified by hash.
#[derive(Debug, Default)]
pub struct Net;

impl Fetcher for Net {
    fn fetch(
        &self,
        model: Model,
        progress: &mut dyn FnMut(f32),
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let mut report = |got: u64, total: u64| progress(got as f32 / total.max(1) as f32);
        let result = match model {
            Model::StemFast | Model::StemBest => {
                let size = if model == Model::StemFast {
                    Size::Fast
                } else {
                    Size::Best
                };
                let quality = quality_of(size);
                fades_separate::download(
                    quality,
                    &crate::stem_jobs::model_url(quality),
                    &stem_path(size),
                    &mut report,
                    cancel,
                )
            }
            Model::CoreMl => return install_coreml(&mut report, cancel),
            Model::Beat => {
                crate::model_bundle::fetch_all(&[crate::beat_model::item()], &mut report, cancel)
            }
            Model::Sound => crate::model_bundle::fetch_all(
                &[crate::model_bundle::sound_item()],
                &mut report,
                cancel,
            ),
        };
        result.map_err(|e| e.to_string())
    }
}

/// The Core ML package: the zip is downloaded and hashed, then unpacked
/// beside the ONNX models, and the app asks for Core ML from then on.
fn install_coreml(report: &mut dyn FnMut(u64, u64), cancel: &AtomicBool) -> Result<(), String> {
    let models = stem_model_path()
        .parent()
        .map(std::path::Path::to_path_buf)
        .ok_or("no models folder")?;
    let zip = models.join(COREML_ZIP);
    let url = crate::support::model_download(COREML_ZIP);
    let spec = fades_separate::Download {
        url: &url,
        sha256: COREML_ZIP_SHA256,
        size: COREML_ZIP_BYTES,
    };
    fades_separate::fetch(&spec, &zip, report, cancel).map_err(|e| e.to_string())?;
    install_package(&spec, &zip, &models)
}

/// Checks the zip's hash, and only then unpacks it into `models`.
pub fn install_package(
    spec: &fades_separate::Download,
    zip: &std::path::Path,
    models: &std::path::Path,
) -> Result<(), String> {
    if !fades_separate::matches(spec, zip) {
        let _ = std::fs::remove_file(zip);
        return Err("checksum".to_owned());
    }
    super::unpack::unpack(zip, models, fades_separate::coreml::MODEL_DIR)?;
    // On from now on: the memory guard still decides at each load.
    fades_separate::coreml::request(true);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(path: &std::path::Path) -> String {
        use sha2::{Digest, Sha256};
        use std::fmt::Write;
        Sha256::digest(std::fs::read(path).unwrap())
            .iter()
            .fold(String::new(), |mut hex, b| {
                let _ = write!(hex, "{b:02x}");
                hex
            })
    }

    #[test]
    fn the_core_ml_package_is_hashed_before_it_is_unpacked() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("fades-coreml-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join(COREML_ZIP);
        let folder = fades_separate::coreml::MODEL_DIR;
        let mut w = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
        w.start_file(
            format!("{folder}/model.mil"),
            zip::write::FileOptions::default(),
        )
        .unwrap();
        w.write_all(b"mil").unwrap();
        w.finish().unwrap();
        let hash = hex(&zip);
        let spec = |sha256| fades_separate::Download {
            url: "",
            sha256,
            size: 1,
        };
        // A wrong hash: nothing is unpacked, the file is deleted.
        let wrong = install_package(&spec(COREML_ZIP_SHA256), &zip, &dir);
        assert_eq!(wrong, Err("checksum".to_owned()));
        assert!(!dir.join(folder).exists() && !zip.exists());
        // The right one: unpacked, the zip gone.
        let mut w = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
        w.start_file(
            format!("{folder}/model.mil"),
            zip::write::FileOptions::default(),
        )
        .unwrap();
        w.write_all(b"mil").unwrap();
        w.finish().unwrap();
        let hash2 = hex(&zip);
        assert_eq!(hash, hash2, "the same zip hashes the same");
        let before = fades_separate::coreml::requested();
        assert_eq!(install_package(&spec(&hash2), &zip, &dir), Ok(()));
        assert!(dir.join(folder).join("model.mil").is_file() && !zip.exists());
        fades_separate::coreml::request(before);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_core_ml_package_is_a_downloadable_row_of_79_mb() {
        let row = row(Model::CoreMl);
        if installed(Model::CoreMl) {
            assert_eq!(row.fetch, Fetch::Installed);
        } else {
            assert_eq!(row.fetch, Fetch::Missing);
            assert_eq!(row.size_mb, Some(79));
        }
    }

    #[test]
    fn the_models_have_sizes() {
        let rows = rows();
        let stem = rows.iter().find(|r| r.model == Model::StemBest);
        assert_eq!(stem.and_then(|r| r.size_mb), Some(86), "85.3 MB rounds up");
        let fast = rows.iter().find(|r| r.model == Model::StemFast);
        assert_eq!(fast.and_then(|r| r.size_mb), Some(172));
    }

    #[test]
    fn a_folder_is_counted_file_by_file() {
        let dir = std::env::temp_dir().join(format!("fades-onboarding-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/one"), vec![0u8; 1500]).unwrap();
        std::fs::write(dir.join("two"), vec![0u8; 500]).unwrap();
        assert_eq!(folder_bytes(&dir), 2000);
        assert_eq!(folder_bytes(&dir.join("missing")), 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
