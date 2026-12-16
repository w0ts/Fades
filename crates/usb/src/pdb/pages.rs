//! Page-header fix-ups: a data page's two counts at 0x20/0x22 and its
//! row groups' second flag word, the way rekordbox writes them.

use super::{put_u16, u32_at};

pub const PAGE_SIZE: usize = 4096;
/// COLORS, COLUMNS and the two fixed tables after them keep the writer's values.
const FIXED_TABLES: [u32; 4] = [6, 16, 17, 18];
const INDEX_PAGE: u8 = 0x40;
const GROUP_BYTES: usize = 36;

/// Rows on a data page: the low byte at 0x18, bits 8–12 at 0x19.
pub fn row_count(page: &[u8]) -> usize {
    usize::from(page[0x18]) | (usize::from(page[0x19] & 0x1F) << 8)
}

fn mark_last_row(buf: &mut [u8], start: usize, rows: usize) {
    let (last_group, last_slot) = ((rows - 1) / 16, (rows - 1) % 16);
    for g in 0..rows.div_ceil(16) {
        let marker = if g == last_group {
            1u16 << last_slot
        } else {
            0
        };
        put_u16(buf, start + PAGE_SIZE - g * GROUP_BYTES - 2, marker);
    }
}

/// `pdb` with every data page's header and row-group markers set as rekordbox sets them.
pub fn fix_row_counts(pdb: &[u8]) -> Vec<u8> {
    let mut buf = pdb.to_vec();
    let mut start = PAGE_SIZE;
    while start + PAGE_SIZE <= buf.len() {
        let flags = buf[start + 0x1B];
        if flags != 0 && flags & INDEX_PAGE == 0 {
            let table = u32_at(&buf, start + 8);
            let rows = row_count(&buf[start..start + PAGE_SIZE]);
            if !FIXED_TABLES.contains(&table) && rows != 0 {
                put_u16(&mut buf, start + 0x20, 1);
                put_u16(&mut buf, start + 0x22, (rows - 1) as u16);
                mark_last_row(&mut buf, start, rows);
            }
        }
        start += PAGE_SIZE;
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_data_page_gets_one_and_rows_minus_one() {
        let mut pdb = vec![0u8; 2 * PAGE_SIZE];
        let p = PAGE_SIZE;
        pdb[p + 0x1B] = 0x24;
        pdb[p + 0x18] = 18;
        let out = fix_row_counts(&pdb);
        assert_eq!(&out[p + 0x20..p + 0x24], &[1, 0, 17, 0]);
        // 18 rows: group 1 holds the last row, slot 1.
        assert_eq!(out[p + PAGE_SIZE - 36 - 2], 0b10);
        assert_eq!(out[p + PAGE_SIZE - 2], 0);
    }

    #[test]
    fn index_and_fixed_pages_are_left_alone() {
        let mut pdb = vec![0u8; 3 * PAGE_SIZE];
        pdb[PAGE_SIZE + 0x1B] = 0x64;
        pdb[PAGE_SIZE + 0x18] = 3;
        let p = 2 * PAGE_SIZE;
        pdb[p + 0x1B] = 0x24;
        pdb[p + 0x18] = 3;
        pdb[p + 8] = 6;
        assert_eq!(fix_row_counts(&pdb), pdb);
    }
}
