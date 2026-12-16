//! Where each track goes on the key, and the copy itself. Tracks are filed under `Contents/<artist>/<album>/`; a
//! track the key already holds stays where it is; two tracks never share a name in a folder
//! nor an analysis folder.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

use crate::anlz_path::anlz_dir;
use crate::manifest::{SOURCE_FIELD, audio_fingerprint, read_manifest};
use crate::names::{
    AUDIO_DIRNAME, UNKNOWN_ALBUM, UNKNOWN_ARTIST, conforms, fit_name, folder_name, sanitise,
    sanitise_unfolded,
};

/// A file to export and what it is filed under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub path: String,
    pub artist: String,
    pub album: String,
}

/// One file to place on the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    pub source: PathBuf,
    pub target: PathBuf,
    pub size: u64,
    pub missing: bool,
}

impl Copy {
    pub fn already_there(&self) -> bool {
        !self.missing && std::fs::metadata(&self.target).is_ok_and(|m| m.len() == self.size)
    }
}

/// Everything the copy would do, before it does any of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbPlan {
    pub root: PathBuf,
    pub copies: Vec<Copy>,
}

impl UsbPlan {
    pub fn to_copy(&self) -> Vec<&Copy> {
        self.copies
            .iter()
            .filter(|c| !c.missing && !c.already_there())
            .collect()
    }

    pub fn missing(&self) -> Vec<&Copy> {
        self.copies.iter().filter(|c| c.missing).collect()
    }

    pub fn bytes_needed(&self) -> u64 {
        self.to_copy().iter().map(|c| c.size).sum()
    }

    /// Source path -> path on the key.
    pub fn mapping(&self) -> HashMap<String, PathBuf> {
        self.copies
            .iter()
            .filter(|c| !c.missing)
            .map(|c| (c.source.to_string_lossy().into_owned(), c.target.clone()))
            .collect()
    }
}

/// `target` as the player sees it: `/Contents/...`.
pub fn device_path(root: &Path, target: &Path) -> String {
    let rel = target.strip_prefix(root).unwrap_or(target);
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    format!("/{}", parts.join("/"))
}

fn existing_spelling(parent: &Path, name: &str) -> String {
    let wanted = name.to_lowercase();
    if let Ok(entries) = std::fs::read_dir(parent) {
        for e in entries.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.to_lowercase() == wanted {
                return n;
            }
        }
    }
    name.to_owned()
}

/// Works out where each track goes; touches nothing. `pinned` maps a source to the path on
/// the key that already holds it.
pub fn plan_export<S: std::hash::BuildHasher>(
    items: &[Source],
    dest_root: &Path,
    pinned: &HashMap<String, PathBuf, S>,
) -> UsbPlan {
    let root = dest_root.to_path_buf();
    let audio_dir = root.join(AUDIO_DIRNAME);
    let key = |t: &Path| {
        t.strip_prefix(&audio_dir)
            .unwrap_or(t)
            .to_string_lossy()
            .to_lowercase()
    };
    let folder_of = |t: &Path| anlz_dir(&device_path(&root, t));
    let mut used: HashSet<String> = HashSet::new();
    let mut folders: HashSet<String> = HashSet::new();
    let mut listed: Option<HashMap<String, String>> = None;
    let mut copies = Vec::new();
    for src in items {
        let source = PathBuf::from(&src.path);
        let Some(meta) = std::fs::metadata(&source)
            .ok()
            .filter(std::fs::Metadata::is_file)
        else {
            let name = source.file_name().unwrap_or_default();
            copies.push(Copy {
                target: audio_dir.join(name),
                source,
                size: 0,
                missing: true,
            });
            continue;
        };
        let size = meta.len();
        let file_name = source
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let name = sanitise(&file_name);
        let held = pinned
            .get(&src.path)
            .filter(|h| conforms(&device_path(&root, h)))
            .cloned();
        let mut flat = |n: &str| -> PathBuf {
            let direct = audio_dir.join(n);
            if n.is_ascii() || direct.is_file() {
                return direct;
            }
            let names = listed.get_or_insert_with(|| names_by_normal_form(&audio_dir));
            let composed: String = n.nfc().collect();
            audio_dir.join(names.get(&composed).map_or(n, String::as_str))
        };
        let candidates = match &held {
            Some(h) => vec![h.clone()],
            None => vec![flat(&name), flat(&sanitise_unfolded(&file_name))],
        };
        let placed = candidates.into_iter().find(|c| {
            c.is_file()
                && !used.contains(&key(c))
                && (held.is_some() || std::fs::metadata(c).is_ok_and(|m| m.len() == size))
        });
        if let Some(placed) = placed {
            used.insert(key(&placed));
            folders.insert(folder_of(&placed));
            copies.push(Copy {
                source,
                target: placed,
                size,
                missing: false,
            });
            continue;
        }
        let artist = existing_spelling(&audio_dir, &folder_name(&src.artist, UNKNOWN_ARTIST));
        let album = existing_spelling(
            &audio_dir.join(&artist),
            &folder_name(&src.album, UNKNOWN_ALBUM),
        );
        let folder = audio_dir.join(&artist).join(&album);
        let target = unique_target(&folder, &name, &|t| {
            used.contains(&key(t)) || folders.contains(&folder_of(t))
        });
        used.insert(key(&target));
        folders.insert(folder_of(&target));
        copies.push(Copy {
            source,
            target,
            size,
            missing: false,
        });
    }
    UsbPlan { root, copies }
}

/// `folder/name`, or `name (2)`, `name (3)`… shortened to fit, until `taken` says no.
fn unique_target(folder: &Path, name: &str, taken: &dyn Fn(&Path) -> bool) -> PathBuf {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let mut candidate = folder.join(name);
    let mut n = 2;
    while taken(&candidate) {
        let tail = if ext.is_empty() {
            format!(" ({n})")
        } else {
            format!(" ({n}).{ext}")
        };
        candidate = folder.join(fit_name(stem, &tail));
        n += 1;
    }
    candidate
}

fn names_by_normal_form(folder: &Path) -> HashMap<String, String> {
    std::fs::read_dir(folder).map_or_else(
        |_| HashMap::new(),
        |entries| {
            entries
                .flatten()
                .map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    (n.nfc().collect(), n)
                })
                .collect()
        },
    )
}

/// The copy plan for `items` on the key at `dest`, with every track the manifest says is on
/// the key pinned where it is; older keys are matched on the audio fingerprint.
pub fn plan_for(items: &[Source], dest: &Path) -> UsbPlan {
    let mut pinned: HashMap<String, PathBuf> = HashMap::new();
    let mut by_audio: BTreeMap<String, (PathBuf, String)> = BTreeMap::new();
    for (device, entry) in read_manifest(dest) {
        let on_key = dest.join(device.trim_start_matches('/'));
        if !on_key.is_file() {
            continue;
        }
        let source = entry.get(SOURCE_FIELD).cloned().unwrap_or_default();
        if !source.is_empty() {
            pinned.insert(source.clone(), on_key.clone());
        }
        if let Some(audio) = entry.get("audio").filter(|a| !a.is_empty()) {
            by_audio
                .entry(audio.clone())
                .or_insert((on_key.clone(), source));
        }
    }
    if !by_audio.is_empty() {
        for item in items {
            if pinned.contains_key(&item.path) {
                continue;
            }
            if let Some((on_key, source)) = by_audio.get(&audio_fingerprint(Path::new(&item.path)))
                && (source.is_empty() || !Path::new(source).is_file())
            {
                pinned.insert(item.path.clone(), on_key.clone());
            }
        }
    }
    plan_export(items, dest, &pinned)
}

/// What the copy did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Copied {
    /// Files copied.
    pub count: usize,
    pub errors: Vec<String>,
    /// The content hash of each file copied, as [`fades_library::storage::track_hash`]
    /// gives it, taken from the bytes as they were copied: by source path and the audio
    /// fingerprint it had then.
    pub hashes: HashMap<(String, String), String>,
}

/// How many copies wait for one flush of the drive before taking their names.
#[cfg(target_vendor = "apple")]
const FLUSH_EVERY: usize = 32;
#[cfg(not(target_vendor = "apple"))]
const FLUSH_EVERY: usize = 1;

/// How many bytes wait at most, so a stop never waits long for the drive.
const FLUSH_BYTES: u64 = 128 << 20;

/// Hands a file's bytes to the drive. On macOS a plain `fsync`; the drive's own cache is
/// flushed once for a batch of files ([`flush_drive`]), not once a file.
#[cfg(target_vendor = "apple")]
fn hand_to_drive(file: &std::fs::File) -> std::io::Result<()> {
    rustix::fs::fsync(file).map_err(std::io::Error::from)
}
#[cfg(not(target_vendor = "apple"))]
fn hand_to_drive(file: &std::fs::File) -> std::io::Result<()> {
    file.sync_all()
}

/// Makes everything handed to the drive permanent (`F_FULLFSYNC` on macOS; elsewhere each
/// file's `sync_all` already did).
fn flush_drive(file: &std::fs::File) -> std::io::Result<()> {
    if cfg!(target_vendor = "apple") {
        file.sync_all()
    } else {
        Ok(())
    }
}

/// A copy written under its `.part` name.
#[derive(Debug)]
struct Part {
    file: std::fs::File,
    tmp: PathBuf,
    target: PathBuf,
    name: String,
}

/// Copies waiting for the flush that lets them take their own names. The drive is waited for
/// once a batch: waiting after each file leaves a key idle most of the time.
#[derive(Debug, Default)]
struct Batch {
    parts: Vec<Part>,
    bytes: u64,
}

impl Batch {
    fn add(&mut self, part: Part) {
        self.bytes += part.file.metadata().map_or(0, |m| m.len());
        self.parts.push(part);
    }

    fn full(&self) -> bool {
        self.parts.len() >= FLUSH_EVERY || self.bytes >= FLUSH_BYTES
    }

    /// Flushes the drive, then renames each copy; returns how many took their name.
    fn land(&mut self, errors: &mut Vec<String>) -> usize {
        let parts = std::mem::take(self).parts;
        let handed: Vec<_> = parts.iter().map(|p| hand_to_drive(&p.file)).collect();
        let flushed = parts.last().map_or(Ok(()), |p| flush_drive(&p.file));
        let mut landed = 0;
        for (part, handed) in parts.into_iter().zip(handed) {
            let Part {
                file,
                tmp,
                target,
                name,
            } = part;
            drop(file);
            let safe = handed.and_then(|()| match &flushed {
                Ok(()) => Ok(()),
                Err(e) => Err(std::io::Error::new(e.kind(), e.to_string())),
            });
            match safe.and_then(|()| std::fs::rename(&tmp, &target)) {
                Ok(()) => landed += 1,
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    errors.push(format!("{name}: {e}"));
                }
            }
        }
        landed
    }
}

/// Copies the files, one after the other: each to a `.part` name, renamed once its bytes
/// are on the drive for good. Each file's content hash is taken on the way, so it is read
/// once.
pub fn run_export(
    plan: &UsbPlan,
    progress: &mut dyn FnMut(usize, usize, &str),
    should_stop: &dyn Fn() -> bool,
) -> Copied {
    let todo = plan.to_copy();
    let audio_dir = plan.root.join(AUDIO_DIRNAME);
    let mut out = Copied::default();
    if let Err(e) = std::fs::create_dir_all(&audio_dir) {
        out.errors.push(format!("{}: {e}", audio_dir.display()));
        return out;
    }
    let mut buffer = vec![0u8; COPY_BUFFER];
    let mut batch = Batch::default();
    for (i, c) in todo.iter().enumerate() {
        if should_stop() {
            break;
        }
        let name = c
            .source
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        progress(i + 1, todo.len(), &name);
        let mut part_name = c.target.file_name().unwrap_or_default().to_os_string();
        part_name.push(".part");
        let tmp = c.target.with_file_name(part_name);
        let audio = audio_fingerprint(&c.source);
        let result = (|| -> std::io::Result<(std::fs::File, String)> {
            if let Some(parent) = c.target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            copy_file(&c.source, &tmp, &mut buffer)
        })();
        match result {
            Ok((file, hash)) => {
                let source = c.source.to_string_lossy().into_owned();
                out.hashes.insert((source, audio), hash);
                batch.add(Part {
                    file,
                    tmp,
                    target: c.target.clone(),
                    name,
                });
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                out.errors.push(format!("{name}: {e}"));
            }
        }
        if batch.full() {
            out.count += batch.land(&mut out.errors);
        }
    }
    out.count += batch.land(&mut out.errors);
    out
}

/// The copy's read size.
const COPY_BUFFER: usize = 1 << 20;

/// The bytes only, no extended attributes: those become `._` sidecars on FAT/exFAT. Returns
/// the copy, not yet handed to the drive, and the content hash of what was read.
fn copy_file(
    from: &Path,
    to: &Path,
    buffer: &mut [u8],
) -> std::io::Result<(std::fs::File, String)> {
    use std::io::{Read as _, Write as _};
    let mut src = std::fs::File::open(from)?;
    let mut dst = std::fs::File::create(to)?;
    let mut hasher = fades_library::storage::Hasher::new();
    loop {
        let n = match src.read(buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&buffer[..n]);
        dst.write_all(&buffer[..n])?;
    }
    Ok((dst, fades_library::storage::hash_text(hasher.finish())))
}

/// Folders the OS owns on a removable volume: left alone.
const OS_MANAGED: [&str; 5] = [
    ".Spotlight-V100",
    ".Trashes",
    ".fseventsd",
    ".TemporaryItems",
    "System Volume Information",
];

/// Deletes the `._name` and `.DS_Store` files macOS leaves on a stick. Returns how many.
pub fn strip_macos_metadata(root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let mut removed = 0;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if !OS_MANAGED.contains(&name.as_str()) {
                removed += strip_macos_metadata(&e.path());
            }
        } else if kind.is_file() && (name.starts_with("._") || name == ".DS_Store") {
            match std::fs::remove_file(e.path()) {
                Ok(()) => removed += 1,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => removed += 1,
                Err(err) => log::warn!("could not remove {}: {err}", e.path().display()),
            }
        }
    }
    removed
}

/// Writes `data` unless the file already holds it. True when written.
pub fn write_if_changed(path: &Path, data: &[u8]) -> std::io::Result<bool> {
    if std::fs::read(path).is_ok_and(|old| old == data) {
        return Ok(false);
    }
    std::fs::write(path, data)?;
    Ok(true)
}

/// Bytes free on the volume holding `path`; 0 when it cannot be told.
pub fn free_space(path: &Path) -> u64 {
    let mut target = path;
    while !target.exists() {
        match target.parent() {
            Some(p) => target = p,
            None => return 0,
        }
    }
    fs4::available_space(target).unwrap_or(0)
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
