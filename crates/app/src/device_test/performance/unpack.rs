//! Unpacking the downloaded Core ML package into the models folder. The zip
//! was hashed before this runs; it is still read as untrusted: only entries
//! under the package's own folder are written (no `..`, no absolute paths,
//! no links), the size is bounded, it is unpacked into a folder of its own
//! and moved into place in one rename, and the zip is deleted after.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// The most the unpacked package may hold, in bytes (a zip bomb stops here;
/// the real one is about 92 MB).
const MAX_BYTES: u64 = 1 << 30;

/// Whether an entry's path is the package folder or inside it, and nothing
/// else: relative, with no `..`.
fn inside(name: &Path, folder: &str) -> bool {
    let mut parts = name.components();
    matches!(parts.next(), Some(Component::Normal(first)) if first == folder)
        && parts.all(|c| matches!(c, Component::Normal(_)))
}

fn is_link(mode: Option<u32>) -> bool {
    mode.is_some_and(|m| m & 0o170_000 == 0o120_000)
}

/// Unpacks `zip` (which holds the folder `folder`) into `models` as
/// `models/folder`, replacing what was there, and deletes the zip. On any
/// error nothing is left half done: the temporary folder is removed and the
/// zip stays for the next try only when it was not the cause.
pub fn unpack(zip: &Path, models: &Path, folder: &str) -> Result<(), String> {
    let temp = models.join(format!(".{folder}.unpacking"));
    let _ = std::fs::remove_dir_all(&temp);
    let result = extract(zip, &temp, folder).and_then(|()| place(&temp, models, folder));
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&temp);
    }
    result?;
    std::fs::remove_file(zip).map_err(|e| e.to_string())
}

fn extract(zip: &Path, temp: &Path, folder: &str) -> Result<(), String> {
    let file = std::fs::File::open(zip).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut total = 0u64;
    let mut files = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry
            .enclosed_name()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("unsafe path in the package: {}", entry.name()))?;
        // `__MACOSX` and the like are left out; anything else outside the
        // package folder is refused.
        if !inside(&name, folder) {
            if name.starts_with("__MACOSX") {
                continue;
            }
            return Err(format!("entry outside {folder}: {}", entry.name()));
        }
        if is_link(entry.unix_mode()) {
            return Err(format!("link in the package: {}", entry.name()));
        }
        let target: PathBuf = temp.join(&name);
        if entry.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            continue;
        }
        if total.saturating_add(entry.size()) > MAX_BYTES {
            return Err("the package is larger than expected".to_owned());
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = std::fs::File::create(&target).map_err(|e| e.to_string())?;
        // Counted as it is written, whatever the header says.
        let mut limited = (&mut entry).take(MAX_BYTES - total + 1);
        total += std::io::copy(&mut limited, &mut out).map_err(|e| e.to_string())?;
        if total > MAX_BYTES {
            return Err("the package is larger than expected".to_owned());
        }
        files += 1;
    }
    if files == 0 {
        return Err("the package is empty".to_owned());
    }
    if !temp.join(folder).is_dir() {
        return Err(format!("{folder} is not in the package"));
    }
    Ok(())
}

/// Moves the unpacked folder into place in one rename.
fn place(temp: &Path, models: &Path, folder: &str) -> Result<(), String> {
    let target = models.join(folder);
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
    }
    std::fs::rename(temp.join(folder), &target).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(temp);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const FOLDER: &str = "pkg.mlmodelc";

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fades-unpack-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A zip of `(name, bytes)` entries (a name ending in `/` is a folder).
    fn make(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let options = zip::write::FileOptions::default();
        for (name, bytes) in entries {
            if name.ends_with('/') {
                w.add_directory(*name, options).unwrap();
            } else {
                w.start_file(*name, options).unwrap();
                w.write_all(bytes).unwrap();
            }
        }
        w.finish().unwrap();
    }

    #[test]
    fn the_package_lands_in_the_models_folder_and_the_zip_is_deleted() {
        let dir = scratch("ok");
        let zip = dir.join("pkg.zip");
        make(
            &zip,
            &[
                ("pkg.mlmodelc/", b""),
                ("pkg.mlmodelc/model.mil", b"mil"),
                ("pkg.mlmodelc/weights/weight.bin", b"weights"),
                ("__MACOSX/pkg.mlmodelc/._model.mil", b"junk"),
            ],
        );
        std::fs::create_dir_all(dir.join(FOLDER)).unwrap();
        std::fs::write(dir.join(FOLDER).join("old"), b"old").unwrap();
        unpack(&zip, &dir, FOLDER).unwrap();
        assert_eq!(
            std::fs::read(dir.join(FOLDER).join("model.mil")).unwrap(),
            b"mil"
        );
        assert!(dir.join(FOLDER).join("weights/weight.bin").is_file());
        assert!(
            !dir.join(FOLDER).join("old").exists(),
            "replaced, not merged"
        );
        assert!(!zip.exists(), "the zip is deleted");
        assert!(!dir.join("__MACOSX").exists());
        assert!(!dir.join(format!(".{FOLDER}.unpacking")).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_path_that_leaves_the_package_is_refused_and_nothing_is_written() {
        for bad in [
            "pkg.mlmodelc/../../evil",
            "../evil",
            "/abs/evil",
            "other/evil",
            "pkg.mlmodelc.evil/x",
        ] {
            let dir = scratch("slip");
            let models = dir.join("models");
            std::fs::create_dir_all(&models).unwrap();
            let zip = dir.join("pkg.zip");
            make(&zip, &[("pkg.mlmodelc/ok", b"ok"), (bad, b"evil")]);
            let err = unpack(&zip, &models, FOLDER);
            assert!(err.is_err(), "{bad} was accepted");
            assert!(!dir.join("evil").exists(), "{bad} escaped");
            assert!(!models.join(FOLDER).exists(), "{bad}: half done");
            assert!(!models.join(format!(".{FOLDER}.unpacking")).exists());
            assert!(zip.exists(), "{bad}: the zip stays");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn an_empty_or_wrong_package_is_refused() {
        let dir = scratch("empty");
        let zip = dir.join("pkg.zip");
        make(&zip, &[]);
        assert!(unpack(&zip, &dir, FOLDER).is_err());
        make(&zip, &[("__MACOSX/x", b"x")]);
        assert!(unpack(&zip, &dir, FOLDER).is_err());
        assert!(unpack(&dir.join("missing.zip"), &dir, FOLDER).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_the_package_folder_and_what_is_in_it_is_inside() {
        assert!(inside(Path::new("pkg.mlmodelc/a/b"), FOLDER));
        assert!(inside(Path::new("pkg.mlmodelc"), FOLDER));
        assert!(!inside(Path::new("pkg.mlmodelc/../x"), FOLDER));
        assert!(!inside(Path::new("/pkg.mlmodelc/x"), FOLDER));
        assert!(!inside(Path::new("x/pkg.mlmodelc"), FOLDER));
    }
}
