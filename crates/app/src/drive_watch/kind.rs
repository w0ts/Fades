//! What kind of drive a mount is: only external drives and removable media
//! (USB keys, external SSDs and disks, SD cards) may open as guests; a
//! partition of the computer's own disk, a disk image or a network share
//! never does. The rules are pure functions of what the system reports
//! (`diskutil info -plist` on macOS, sysfs on Linux); the system is asked
//! once per new mount, from the drives' own thread, never the UI's.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What a mount is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    /// An external drive or removable media.
    External,
    /// A partition or volume of the computer's own disk.
    Internal,
    /// A mounted disk image (`.dmg`, a loop device).
    DiskImage,
    /// Not a disk at all: a network share, a virtual file system.
    NotADisk,
    /// The system could not tell (another OS, a tool missing, a test's
    /// folder).
    Unknown,
}

impl DriveKind {
    /// Whether a drive of this kind may open as a guest. What the system
    /// cannot tell counts as external: a drive is left out only when it is
    /// known not to be one.
    pub fn may_be_guest(self) -> bool {
        matches!(self, Self::External | Self::Unknown)
    }
}

/// The kind of a volume from `diskutil info -plist <mount>` (macOS).
///
/// - an error (diskutil knows no disk there): not a disk (network share);
/// - bus "Disk Image": a disk image (it reports itself removable and
///   external, so this comes first);
/// - removable media, ejectable, external device or not internal:
///   external (an SD card in the computer's own reader is internal but
///   removable media, and some Thunderbolt enclosures say internal but
///   ejectable);
/// - internal: the computer's own disk (for an APFS volume diskutil already
///   answers for the physical store under its container);
/// - none of these keys: unknown.
#[cfg(any(target_os = "macos", test))]
pub fn from_diskutil(plist: &str) -> DriveKind {
    let flag = |key| plist_bool(plist, key);
    if flag("Error") == Some(true) {
        return DriveKind::NotADisk;
    }
    if plist_string(plist, "BusProtocol").as_deref() == Some("Disk Image") {
        return DriveKind::DiskImage;
    }
    let external = [
        "RemovableMediaOrExternalDevice",
        "RemovableMedia",
        "Ejectable",
    ]
    .into_iter()
    .any(|key| flag(key) == Some(true));
    match flag("Internal") {
        _ if external => DriveKind::External,
        Some(false) => DriveKind::External,
        Some(true) => DriveKind::Internal,
        None => DriveKind::Unknown,
    }
}

/// The text right after `<key>key</key>` in a plist, spaces trimmed.
#[cfg(any(target_os = "macos", test))]
fn plist_value<'a>(plist: &'a str, key: &str) -> Option<&'a str> {
    let tag = format!("<key>{key}</key>");
    let at = plist.find(&tag)? + tag.len();
    Some(plist[at..].trim_start())
}

#[cfg(any(target_os = "macos", test))]
fn plist_bool(plist: &str, key: &str) -> Option<bool> {
    let value = plist_value(plist, key)?;
    if value.starts_with("<true/>") {
        Some(true)
    } else if value.starts_with("<false/>") {
        Some(false)
    } else {
        None
    }
}

#[cfg(any(target_os = "macos", test))]
fn plist_string(plist: &str, key: &str) -> Option<String> {
    let value = plist_value(plist, key)?.strip_prefix("<string>")?;
    let end = value.find("</string>")?;
    Some(value[..end].to_owned())
}

/// The device mounted at `mount` in `/proc/mounts` (`proc_mounts`);
/// spaces and other bytes escaped as `\040` are read back.
#[cfg(any(target_os = "linux", test))]
pub fn mount_source(proc_mounts: &str, mount: &Path) -> Option<String> {
    let mount = mount.to_string_lossy();
    proc_mounts.lines().rev().find_map(|line| {
        let mut fields = line.split_whitespace().map(unescape_octal);
        let (source, point) = (fields.next()?, fields.next()?);
        (point == mount).then_some(source)
    })
}

/// `\NNN` (octal) back to its byte, as `/proc/mounts` writes spaces, tabs
/// and backslashes.
#[cfg(any(target_os = "linux", test))]
fn unescape_octal(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = bytes
            .get(i + 1..i + 4)
            .filter(|_| bytes[i] == b'\\')
            .and_then(|d| std::str::from_utf8(d).ok())
            .and_then(|d| u8::from_str_radix(d, 8).ok());
        if let Some(byte) = code {
            out.push(byte);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The kind of the block device `device` (`sdb1`, `mmcblk0p1`, `loop3`)
/// from the sysfs tree at `sys` (Linux):
///
/// - a loop device: a disk image;
/// - not in the tree: unknown;
/// - on a USB bus (a `usb…` folder on its way), or the whole disk says
///   `removable` 1, or a device on its way says `removable` "removable"
///   (a Thunderbolt enclosure), or an SD card (`device/type` SD): external;
/// - a virtual device but a loop (device mapper, RAM disk): unknown, as an
///   encrypted USB key is one;
/// - anything else: the computer's own disk.
#[cfg(any(target_os = "linux", test))]
pub fn from_sysfs(sys: &Path, device: &str) -> DriveKind {
    if device.starts_with("loop") {
        return DriveKind::DiskImage;
    }
    let Ok(node) = sys.join("class/block").join(device).canonicalize() else {
        return DriveKind::Unknown;
    };
    let sys = sys.canonicalize().unwrap_or_else(|_| sys.to_path_buf());
    let disk = if node.join("partition").is_file() {
        node.parent()
            .map_or_else(|| node.clone(), Path::to_path_buf)
    } else {
        node.clone()
    };
    let read = |path: PathBuf| std::fs::read_to_string(path).unwrap_or_default();
    let on_usb = disk
        .components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with("usb"));
    let removable_port = disk
        .ancestors()
        .skip(1)
        .take_while(|a| a.starts_with(&sys))
        .any(|a| read(a.join("removable")).trim() == "removable");
    if on_usb
        || removable_port
        || read(disk.join("removable")).trim() == "1"
        || read(disk.join("device/type")).trim() == "SD"
    {
        DriveKind::External
    } else if disk.components().any(|c| c.as_os_str() == "virtual") {
        DriveKind::Unknown
    } else {
        DriveKind::Internal
    }
}

/// The kind of the drive mounted at `mount` on Linux: the device behind it
/// in `/proc/mounts`, then sysfs. Not a `/dev` device (a network share, a
/// virtual file system): not a disk.
#[cfg(any(target_os = "linux", test))]
pub fn from_linux(sys: &Path, proc_mounts: &str, mount: &Path) -> DriveKind {
    let Some(source) = mount_source(proc_mounts, mount) else {
        return DriveKind::Unknown;
    };
    if !source.starts_with("/dev/") {
        return DriveKind::NotADisk;
    }
    // `/dev/disk/by-uuid/…` and `/dev/mapper/…` are links to the device.
    let device = Path::new(&source)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(&source));
    device.file_name().map_or(DriveKind::Unknown, |name| {
        from_sysfs(sys, &name.to_string_lossy())
    })
}

/// Asks the system what the drive mounted at `mount` is. Spawns `diskutil`
/// on macOS: call it once per mount, never from the UI thread.
#[cfg(target_os = "macos")]
pub fn probe(mount: &Path) -> DriveKind {
    let output = std::process::Command::new("/usr/sbin/diskutil")
        .args(["info", "-plist"])
        .arg(mount)
        .output();
    match output {
        // diskutil exits 1 with an error plist when it knows no disk there.
        Ok(out) => from_diskutil(&String::from_utf8_lossy(&out.stdout)),
        Err(e) => {
            log::warn!("drives: cannot ask diskutil about {}: {e}", mount.display());
            DriveKind::Unknown
        }
    }
}

/// Asks the system what the drive mounted at `mount` is.
#[cfg(target_os = "linux")]
pub fn probe(mount: &Path) -> DriveKind {
    match std::fs::read_to_string("/proc/self/mounts") {
        Ok(mounts) => from_linux(Path::new("/sys"), &mounts, mount),
        Err(e) => {
            log::warn!("drives: cannot read the mounts: {e}");
            DriveKind::Unknown
        }
    }
}

/// Asks the system what the drive mounted at `mount` is: nothing to ask
/// without unsafe code on the other systems, so every drive may be a guest.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn probe(_mount: &Path) -> DriveKind {
    DriveKind::Unknown
}

/// The device a mount is on now, to tell a remount at the same place.
#[cfg(unix)]
pub fn device_of(mount: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(mount).ok().map(|m| m.dev())
}

#[cfg(not(unix))]
pub fn device_of(_mount: &Path) -> Option<u64> {
    None
}

/// The kinds found, per mount: the system is asked once per mount; a mount
/// gone is forgotten, and one remounted (another device at the same place)
/// is asked again.
#[derive(Debug, Default)]
pub struct KindCache {
    known: HashMap<PathBuf, (Option<u64>, DriveKind)>,
}

impl KindCache {
    /// The kind of each of `mounts`, asking `ask` only for those not known.
    pub fn kinds(
        &mut self,
        mounts: &[PathBuf],
        ask: impl Fn(&Path) -> DriveKind,
    ) -> Vec<DriveKind> {
        self.known.retain(|path, _| mounts.contains(path));
        mounts.iter().map(|m| self.kind(m, &ask)).collect()
    }

    /// The kind of `mount`, asking `ask` when it is not known. The other
    /// mounts stay known.
    pub fn kind(&mut self, mount: &Path, ask: impl Fn(&Path) -> DriveKind) -> DriveKind {
        let device = device_of(mount);
        match self.known.get(mount) {
            Some(&(seen, kind)) if seen == device => kind,
            _ => {
                let kind = ask(mount);
                self.known.insert(mount.to_path_buf(), (device, kind));
                kind
            }
        }
    }
}

#[cfg(test)]
mod tests;
