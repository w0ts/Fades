//! Wi-Fi sync of kits: a kit travels as its `.fkit` bundle (the kit's text
//! and its sound files in one), named by its folder in the Kits folder. The
//! functions here read and write the folder directly (no `KitLibrary`), so
//! the sync's server thread can use them; `KitLibrary::sync_replace` is the
//! app thread's way in.
//!
//! A bundle is made the same way on every device (the kit's text, then its
//! sound files in the kit's order), so two devices that hold the same kit
//! give the same bytes and the same SHA-256: a kit is "the same" when the
//! hashes agree and "different" when they do not.

use std::path::Path;

use anyhow::{Context, bail, ensure};

use super::{KIT_FILE, Kit, KitLibrary, bundle};

/// The most a kit's bundle may weigh to be synced.
const MAX_BUNDLE: usize = 48 * 1024 * 1024;

/// A folder name a kit may have: one plain name, nothing that leaves the
/// Kits folder.
pub(crate) fn valid_id(id: &str) -> bool {
    bundle::is_plain_name(id) && id.len() <= 120 && !is_leftover(id)
}

/// A folder sync made while writing (`<id>.new`) or while swapping
/// (`<id>.old`): never a kit.
pub(crate) fn is_leftover(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("new") || e.eq_ignore_ascii_case("old"))
}

/// The ids of the kits in the folder (a folder holding a readable
/// `kit.json`), sorted.
pub(crate) fn ids_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().join(KIT_FILE).is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|id| valid_id(id))
        .collect();
    ids.sort();
    ids
}

/// The bundle of the kit `id` in `dir`.
pub(crate) fn bundle_in(dir: &Path, id: &str) -> anyhow::Result<Vec<u8>> {
    ensure!(valid_id(id), "not a kit name");
    let folder = dir.join(id);
    let text = std::fs::read_to_string(folder.join(KIT_FILE)).context("no such kit")?;
    let kit: Kit = serde_json::from_str(&text).context("the kit is not readable")?;
    let mut files = bundle::Files::new();
    for sound in &kit.sounds {
        ensure!(bundle::is_plain_name(&sound.file), "a sound has a bad name");
        if files.iter().all(|(n, _)| *n != sound.file) {
            files.push((
                sound.file.clone(),
                std::fs::read(folder.join(&sound.file))
                    .with_context(|| format!("cannot read {}", sound.file))?,
            ));
        }
    }
    let packed = bundle::pack(&serde_json::to_string(&kit)?, &files);
    ensure!(packed.len() <= MAX_BUNDLE, "the kit is too big to sync");
    Ok(packed)
}

/// Checks a bundle that arrived: a kit file, every sound present, plain
/// names. Gives the kit and its files.
pub(crate) fn check(bytes: &[u8]) -> anyhow::Result<(Kit, bundle::Files)> {
    ensure!(bytes.len() <= MAX_BUNDLE, "the kit is too big to sync");
    let (json, files) = bundle::unpack(bytes)?;
    let kit: Kit = serde_json::from_str(&json).context("the kit is not readable")?;
    for sound in &kit.sounds {
        if !bundle::is_plain_name(&sound.file) {
            bail!("a sound has a bad name");
        }
        ensure!(
            files.iter().any(|(n, _)| *n == sound.file),
            "the kit lacks {}",
            sound.file
        );
    }
    Ok((kit, files))
}

/// Puts the kit of `bytes` in the folder `id` of `dir`, in place of what was
/// there. The new kit is written whole beside the old one first, and the
/// old one is only moved away once the new one is complete, so a failure
/// leaves the old kit as it was.
pub(crate) fn install_in(dir: &Path, id: &str, bytes: &[u8]) -> anyhow::Result<()> {
    ensure!(valid_id(id), "not a kit name");
    let (kit, files) = check(bytes)?;
    std::fs::create_dir_all(dir)?;
    let incoming = dir.join(format!("{id}.new"));
    let old = dir.join(format!("{id}.old"));
    let target = dir.join(id);
    for leftover in [&incoming, &old] {
        if leftover.exists() {
            std::fs::remove_dir_all(leftover)?;
        }
    }
    std::fs::create_dir_all(&incoming)?;
    let written = (|| -> anyhow::Result<()> {
        for (name, data) in &files {
            std::fs::write(incoming.join(name), data)?;
        }
        std::fs::write(incoming.join(KIT_FILE), serde_json::to_string_pretty(&kit)?)?;
        Ok(())
    })();
    if let Err(e) = written {
        std::fs::remove_dir_all(&incoming).ok();
        return Err(e);
    }
    let had = target.exists();
    if had {
        std::fs::rename(&target, &old)?;
    }
    if let Err(e) = std::fs::rename(&incoming, &target) {
        if had {
            std::fs::rename(&old, &target).ok();
        }
        std::fs::remove_dir_all(&incoming).ok();
        return Err(e.into());
    }
    if had {
        std::fs::remove_dir_all(&old).ok();
    }
    Ok(())
}

impl KitLibrary {
    /// The folder the kits are in.
    pub(crate) fn folder_path(&self) -> &Path {
        &self.dir
    }

    /// Puts a kit that arrived in place of the kit of the same folder name
    /// (or as a new one), then reads the folder again. The caller keeps the
    /// old bundle first.
    pub(crate) fn sync_replace(&mut self, id: &str, bytes: &[u8]) -> anyhow::Result<()> {
        install_in(&self.dir, id, bytes)?;
        self.decoded.clear();
        self.reload();
        Ok(())
    }

    /// Takes away a kit another device deleted, or that sync added (undo).
    /// Not through the trash: sync keeps the kit's bundle itself.
    pub(crate) fn sync_remove(&mut self, id: &str) -> anyhow::Result<()> {
        ensure!(valid_id(id), "not a kit name");
        ensure!(self.find(id).is_some(), "no such kit");
        std::fs::remove_dir_all(self.folder(id))?;
        self.kits.retain(|k| k.id != id);
        self.decoded.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
