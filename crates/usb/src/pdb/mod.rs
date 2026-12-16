//! `export.pdb`: the `DeviceSQL` database older players read. Read ([`read`]), extended
//! ([`edit`]) from a generated blank ([`seed`]), and its page headers set the way the
//! players expect ([`pages`]).

pub mod edit;
pub mod pages;
pub mod read;
pub mod seed;
pub mod strings;

/// Bytes of a page header: rows start after it.
pub const PAGE_HEADER_SIZE: usize = 0x28;

/// The table types of `export.pdb`, by their number.
pub mod table {
    pub const TRACKS: u32 = 0;
    pub const GENRES: u32 = 1;
    pub const ARTISTS: u32 = 2;
    pub const ALBUMS: u32 = 3;
    pub const LABELS: u32 = 4;
    pub const KEYS: u32 = 5;
    pub const PLAYLIST_TREE: u32 = 7;
    pub const PLAYLIST_ENTRIES: u32 = 8;
    pub const ARTWORK: u32 = 13;
}

pub(crate) fn u16_at(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

pub(crate) fn u32_at(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

pub(crate) fn put_u16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

pub(crate) fn put_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

pub(crate) fn align4(n: usize) -> usize {
    (n + 3) & !3
}
