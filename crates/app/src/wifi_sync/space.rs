//! How much room the device has where the audio will be copied. Asked before
//! a transfer starts (`audio::check_space` decides what the answer means);
//! `None` when the platform cannot say, which does not stop a copy: a full
//! disk stops it cleanly anyway.

use std::path::Path;

/// Bytes free on the volume that holds `path` (which must exist).
pub(crate) fn free_bytes(path: &Path) -> Option<u64> {
    system(path)
}

/// The second line of `df -Pk`: "device blocks used available capacity
/// mount", blocks of 1024 bytes. The mount point may hold spaces, the
/// fields before it do not.
#[cfg(all(unix, not(target_os = "ios")))]
fn available_from_df(output: &str) -> Option<u64> {
    let line = output.lines().nth(1)?;
    let kib: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
    kib.checked_mul(1024)
}

#[cfg(all(unix, not(target_os = "ios")))]
fn system(path: &Path) -> Option<u64> {
    let output = std::process::Command::new("df")
        .args(["-Pk"])
        .arg(path)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    available_from_df(&String::from_utf8_lossy(&output.stdout))
}

/// The file manager's own answer for the volume (the app cannot start
/// processes on iOS).
#[cfg(target_os = "ios")]
fn system(path: &Path) -> Option<u64> {
    use objc2_foundation::{NSFileManager, NSNumber, NSString};

    let manager = NSFileManager::defaultManager();
    let attributes = manager
        .attributesOfFileSystemForPath_error(&NSString::from_str(&path.to_string_lossy()))
        .ok()?;
    let key = NSString::from_str("NSFileSystemFreeSize");
    let value = attributes.objectForKey(&key)?;
    value.downcast_ref::<NSNumber>().map(NSNumber::as_u64)
}

#[cfg(not(any(unix, target_os = "ios")))]
fn system(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(unix, not(target_os = "ios")))]
    #[test]
    fn the_df_line_gives_the_available_bytes() {
        let text = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                    /dev/disk3s5 971350180 700000000 250000000 74% /System/Volumes/Data\n";
        assert_eq!(available_from_df(text), Some(250_000_000 * 1024));
        assert_eq!(available_from_df("Filesystem only\n"), None);
        assert_eq!(available_from_df("h\nx 1 2 notanumber 4 /\n"), None);
        assert_eq!(available_from_df(""), None);
    }

    #[cfg(all(unix, not(target_os = "ios")))]
    #[test]
    fn the_system_says_something_for_a_folder_that_exists() {
        let free = free_bytes(&std::env::temp_dir()).expect("df should answer");
        assert!(free > 0);
    }
}
