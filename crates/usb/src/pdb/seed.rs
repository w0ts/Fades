//! A blank `export.pdb`, generated from the format: twenty tables, each
//! with an index page that names no data page yet and an empty candidate page.

use super::{PAGE_HEADER_SIZE, put_u16, put_u32};

pub const PAGE_SIZE: usize = 4096;
/// The twenty tables a rekordbox export declares, in type order.
pub const NUM_TABLES: u32 = 20;
/// "There is no such page" in an index page's heap.
pub const NO_PAGE: u32 = 0x03FF_FFFF;
const INDEX_PAGE_FLAGS: u8 = 0x64;
const INDEX_ENTRIES: usize = 1004;
const INDEX_ENTRY: [u8; 4] = [0xF8, 0xFF, 0xFF, 0x1F];

fn index_page(page_index: u32, table_type: u32, next_page: u32) -> Vec<u8> {
    let mut page = vec![0u8; PAGE_SIZE];
    put_u32(&mut page, 0x04, page_index);
    put_u32(&mut page, 0x08, table_type);
    put_u32(&mut page, 0x0C, next_page);
    put_u32(&mut page, 0x10, 1);
    page[0x1B] = INDEX_PAGE_FLAGS;
    put_u16(&mut page, 0x20, 8191);
    put_u16(&mut page, 0x22, 8191);
    put_u16(&mut page, 0x24, INDEX_ENTRIES as u16);
    let mut heap = Vec::with_capacity(PAGE_SIZE - PAGE_HEADER_SIZE);
    heap.extend_from_slice(&page_index.to_le_bytes());
    heap.extend_from_slice(&NO_PAGE.to_le_bytes());
    heap.extend_from_slice(&NO_PAGE.to_le_bytes());
    heap.extend_from_slice(&[0; 6]);
    heap.extend_from_slice(&[0xFF, 0x1F]);
    for _ in 0..INDEX_ENTRIES {
        heap.extend_from_slice(&INDEX_ENTRY);
    }
    heap.extend_from_slice(&[0; 20]);
    debug_assert_eq!(heap.len(), PAGE_SIZE - PAGE_HEADER_SIZE);
    page[PAGE_HEADER_SIZE..].copy_from_slice(&heap);
    page
}

/// A blank `export.pdb`.
pub fn build() -> Vec<u8> {
    let first_free = 1 + 2 * NUM_TABLES;
    let mut header = vec![0u8; PAGE_SIZE];
    put_u32(&mut header, 0x04, PAGE_SIZE as u32);
    put_u32(&mut header, 0x08, NUM_TABLES);
    put_u32(&mut header, 0x0C, first_free);
    put_u32(&mut header, 0x10, 4);
    put_u32(&mut header, 0x14, 1);
    let mut out = Vec::with_capacity(PAGE_SIZE * (first_free as usize));
    let mut pages = Vec::new();
    for t in 0..NUM_TABLES {
        let index = 1 + 2 * t;
        let candidate = index + 1;
        let at = 0x1C + (t as usize) * 16;
        for (i, v) in [t, candidate, index, index].into_iter().enumerate() {
            put_u32(&mut header, at + 4 * i, v);
        }
        pages.extend(index_page(index, t, candidate));
        pages.extend(std::iter::repeat_n(0u8, PAGE_SIZE));
    }
    out.extend(header);
    out.extend(pages);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdb::read::Database;

    #[test]
    fn the_blank_reads_back_with_no_rows() {
        let seed = build();
        assert_eq!(seed.len(), 41 * PAGE_SIZE);
        let db = Database::parse(&seed).expect("parses");
        assert_eq!(db.tables.len(), 20);
        assert!(db.tracks.is_empty() && db.tree.is_empty());
        assert_eq!(db.tables[3].first_page, 7);
        assert_eq!(db.tables[3].empty_candidate, 8);
    }
}
