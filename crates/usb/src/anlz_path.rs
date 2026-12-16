//! Where a player looks for a track's analysis files: a hash of the
//! track's path on the key picks `PIONEER/USBANLZ/Pxxx/xxxxxxxx/`. The player ignores the
//! database's analyze path and works this out itself.
//!
//! Derived from baken, <https://github.com/M-Igashi/baken>,
//! Copyright (c) 2025 Jesse Pinkman (JPHFA), MIT License (the notice is in `NOTICE`).

/// The table size in the player's `USBMNG.DAT`, and the hash's modulus.
pub const TABLE_SIZE: u32 = 200_003;

pub const ANLZ_ROOT: &str = "PIONEER/USBANLZ";

/// `(P, bucket)` for a key path such as `/Contents/a/b/x.mp3`.
pub fn anlz_hash(device_path: &str) -> (u32, u32) {
    let mut h: u32 = 0;
    for unit in device_path.encode_utf16() {
        let unit = u32::from(unit);
        h = h.wrapping_mul(0x5BC9).wrapping_add(unit);
        h = h.wrapping_mul(0x93B5).wrapping_add(unit);
    }
    let r = h % TABLE_SIZE;
    let p = (r & 1)
        | ((r >> 1) & 2)
        | ((r >> 4) & 4)
        | ((r >> 4) & 8)
        | ((r >> 5) & 0x10)
        | ((r >> 8) & 0x20)
        | ((r >> 10) & 0x40);
    (p, r)
}

/// The key-relative folder, no leading slash, for `device_path`'s analysis.
pub fn anlz_dir(device_path: &str) -> String {
    let (p, r) = anlz_hash(device_path);
    format!("{ANLZ_ROOT}/P{p:03X}/{r:08X}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_seven_bits_of_the_bucket() {
        let (p, r) = anlz_hash("/Contents/a.mp3");
        assert!(r < TABLE_SIZE && p < 0x80);
        assert!(anlz_dir("/Contents/a.mp3").starts_with("PIONEER/USBANLZ/P"));
        assert_ne!(anlz_dir("/Contents/a.mp3"), anlz_dir("/Contents/b.mp3"));
        assert_eq!(anlz_hash(""), (0, 0));
        // Known answers for these paths.
        assert_eq!(anlz_dir("/Contents/a.mp3"), "PIONEER/USBANLZ/P068/000124BA");
        assert_eq!(
            anlz_dir("/Contents/Kölsch/x.mp3"),
            "PIONEER/USBANLZ/P01C/0000DFF0"
        );
    }
}
